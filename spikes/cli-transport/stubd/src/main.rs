//! Stub agent-memoryd for spike S-1. Canned `Remember` and `Recall` on:
//!   --uds PATH    AMP frame over a Unix socket (thread per connection, blocking)
//!   --tcp ADDR    AMP frame over plain TCP (lower bound only)
//!   --tls ADDR    AMP frame over TCP + TLS 1.3 (rustls + ring, thread per connection)
//!   --grpc ADDR   gRPC over TLS (tonic, tokio with 2 worker threads)
//! TLS resumption is stateful (single-use tickets in a server cache) and accepts 0-RTT for
//! idempotent reads only, answered as 0.5-RTT data; `--tickets N` per handshake (default 4);
//! `--stateless-tickets` switches to encrypted tickets (rustls then refuses 0-RTT).
//! `am-stubd gencert DIR` writes a self-signed ECDSA P-256 cert and agent-memory*.json pins.
//! Counters (connections, handshake kinds, CPU per connection) answer method `spike/Stats`.

mod canned;

use amc::frame::{self, PREFACE};
use amc::pb::{self, frame::Body};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::UnixListener;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::{env, fs, path::Path, thread};

#[derive(Default)]
struct Stats {
    conns_uds: AtomicU64,
    conns_tcp: AtomicU64,
    conns_tls: AtomicU64,
    tls_full: AtomicU64,
    tls_resumed: AtomicU64,
    tls_early_accepted: AtomicU64,
    early_writes_refused: AtomicU64,
    calls: AtomicU64,
    grpc_calls: AtomicU64,
    tls_handshake_cpu_ns: AtomicU64, // thread CPU from ServerConnection::new to handshake done
    tls_conn_cpu_ns: AtomicU64,      // thread CPU for the whole TLS connection
    plain_conn_cpu_ns: AtomicU64,    // thread CPU for a whole UDS or TCP connection
}

impl Stats {
    fn render(&self) -> String {
        let f = [
            ("conns_uds", &self.conns_uds),
            ("conns_tcp", &self.conns_tcp),
            ("conns_tls", &self.conns_tls),
            ("tls_full", &self.tls_full),
            ("tls_resumed", &self.tls_resumed),
            ("tls_early_accepted", &self.tls_early_accepted),
            ("early_writes_refused", &self.early_writes_refused),
            ("calls", &self.calls),
            ("grpc_calls", &self.grpc_calls),
            ("tls_handshake_cpu_ns", &self.tls_handshake_cpu_ns),
            ("tls_conn_cpu_ns", &self.tls_conn_cpu_ns),
            ("plain_conn_cpu_ns", &self.plain_conn_cpu_ns),
        ];
        f.iter().map(|(k, v)| format!("{k} {}\n", v.load(Relaxed))).collect()
    }
    fn reset(&self) {
        let all = [
            &self.conns_uds,
            &self.conns_tcp,
            &self.conns_tls,
            &self.tls_full,
            &self.tls_resumed,
            &self.tls_early_accepted,
            &self.early_writes_refused,
            &self.calls,
            &self.grpc_calls,
            &self.tls_handshake_cpu_ns,
            &self.tls_conn_cpu_ns,
            &self.plain_conn_cpu_ns,
        ];
        all.iter().for_each(|c| c.store(0, Relaxed));
    }
}

fn thread_cpu_ns() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: valid pointer to a timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

/// Server side of one AMP connection: buffers bytes, answers every complete frame.
struct Session<'a> {
    inbuf: Vec<u8>,
    preface: bool,
    stats: &'a Stats,
}

impl<'a> Session<'a> {
    fn new(stats: &'a Stats) -> Self {
        Session {
            inbuf: Vec::new(),
            preface: false,
            stats,
        }
    }

    /// Append `bytes` and answer the complete frames into `out`. `early`: the bytes came as TLS
    /// 0-RTT data, so a write found there is refused (reads only, see RESULTS.md).
    fn feed(&mut self, bytes: &[u8], early: bool, out: &mut Vec<u8>) -> io::Result<()> {
        self.inbuf.extend_from_slice(bytes);
        let mut pos = 0;
        if !self.preface && self.inbuf.len() >= 4 {
            if self.inbuf[..4] != PREFACE {
                return Err(frame::invalid("preface"));
            }
            (self.preface, pos) = (true, 4);
        }
        while let Some((f, used)) = if self.preface { frame::take(&self.inbuf[pos..])? } else { None } {
            pos += used;
            match f.body {
                Some(Body::Hello(_)) => frame::put(out, 0, Body::HelloOk(canned::hello_ok())),
                Some(Body::Call(c)) => {
                    let stats = self.stats;
                    stats.calls.fetch_add(1, Relaxed);
                    let r = match c.method.as_str() {
                        "spike/Stats" => pb::Result {
                            rendered: stats.render().into_bytes(),
                            exit: pb::ExitClass::Ok as i32,
                            ..Default::default()
                        },
                        "spike/Reset" => {
                            stats.reset();
                            pb::Result {
                                exit: pb::ExitClass::Ok as i32,
                                ..Default::default()
                            }
                        }
                        m if early && m != canned::RECALL => {
                            stats.early_writes_refused.fetch_add(1, Relaxed);
                            canned::error(
                                pb::ErrorCode::Unavailable,
                                "error: unavailable: writes are not accepted in TLS early data; retry\n",
                            )
                        }
                        _ => canned::dispatch(&c),
                    };
                    frame::put(out, f.id, Body::Result(r));
                }
                _ => {}
            }
        }
        self.inbuf.drain(..pos);
        Ok(())
    }
}

/// Serve frames until EOF. Frames that arrive together are answered with one write.
fn serve_stream<S: Read + Write>(s: &mut S, mut sess: Session) -> io::Result<()> {
    let (mut out, mut chunk) = (Vec::new(), vec![0u8; 16 * 1024]);
    loop {
        match s.read(&mut chunk) {
            Ok(0) => return Ok(()),
            Ok(n) => sess.feed(&chunk[..n], false, &mut out)?,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()), // no close_notify
            Err(e) => return Err(e),
        }
        if !out.is_empty() {
            s.write_all(&out)?;
            s.flush()?;
            out.clear();
        }
    }
}

/// TLS 1.3 server connection. 0-RTT reads are answered as soon as they are decrypted, as
/// 0.5-RTT data right behind the server's Finished (`send_half_rtt_data`), so a resumed 0-RTT
/// read costs one round trip after TCP connect instead of two.
fn serve_tls(mut tcp: TcpStream, cfg: Arc<rustls::ServerConfig>, stats: &Stats) -> io::Result<()> {
    tcp.set_nodelay(true)?;
    let cpu0 = thread_cpu_ns();
    let mut conn = rustls::ServerConnection::new(cfg).map_err(io::Error::other)?;
    let mut sess = Session::new(stats);
    let (mut early, mut out, mut early_seen) = (Vec::new(), Vec::new(), false);
    while conn.is_handshaking() {
        while conn.wants_write() {
            conn.write_tls(&mut tcp)?;
        }
        if conn.read_tls(&mut tcp)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        conn.process_new_packets().map_err(io::Error::other)?;
        if let Some(mut ed) = conn.early_data() {
            early.clear();
            ed.read_to_end(&mut early)?;
            if !early.is_empty() {
                early_seen = true;
                sess.feed(&early, true, &mut out)?;
                conn.writer().write_all(&out)?; // 0.5-RTT data
                out.clear();
            }
        }
    }
    stats.tls_handshake_cpu_ns.fetch_add(thread_cpu_ns() - cpu0, Relaxed);
    match conn.handshake_kind() {
        Some(rustls::HandshakeKind::Resumed) => stats.tls_resumed.fetch_add(1, Relaxed),
        _ => stats.tls_full.fetch_add(1, Relaxed),
    };
    if early_seen {
        stats.tls_early_accepted.fetch_add(1, Relaxed);
    }
    let r = serve_stream(&mut rustls::Stream::new(&mut conn, &mut tcp), sess);
    stats.tls_conn_cpu_ns.fetch_add(thread_cpu_ns() - cpu0, Relaxed);
    r
}

/// Single-use TLS ticket store with O(1) `take`. rustls' `ServerSessionMemoryCache` scans its
/// eviction queue on every `take` (`LimitedCache::remove`, O(n) in the cache size), which made a
/// resumed handshake cost more server CPU than a full one once the cache filled (RESULTS.md).
#[derive(Debug, Default)]
struct TicketStore(std::sync::Mutex<TicketsInner>);

#[derive(Debug, Default)]
struct TicketsInner {
    map: std::collections::HashMap<Vec<u8>, (Vec<u8>, u64)>,
    order: std::collections::VecDeque<(u64, Vec<u8>)>, // insertion order; stale entries skipped
    seq: u64,
}

const TICKETS_MAX: usize = 100_000;

impl rustls::server::StoresServerSessions for TicketStore {
    fn put(&self, key: Vec<u8>, value: Vec<u8>) -> bool {
        let mut t = self.0.lock().unwrap();
        t.seq += 1;
        let seq = t.seq;
        t.order.push_back((seq, key.clone()));
        t.map.insert(key, (value, seq));
        while t.map.len() > TICKETS_MAX || t.order.len() > 2 * TICKETS_MAX {
            let Some((s, k)) = t.order.pop_front() else { break };
            if t.map.get(&k).is_some_and(|(_, s2)| *s2 == s) {
                t.map.remove(&k);
            }
        }
        true
    }
    fn get(&self, key: &[u8]) -> Option<Vec<u8>> {
        self.0.lock().unwrap().map.get(key).map(|(v, _)| v.clone())
    }
    fn take(&self, key: &[u8]) -> Option<Vec<u8>> {
        self.0.lock().unwrap().map.remove(key).map(|(v, _)| v)
    }
    fn can_cache(&self) -> bool {
        true
    }
}

fn tls_config(dir: &Path, stateless: bool, tickets: usize) -> rustls::ServerConfig {
    use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
    let certs = vec![CertificateDer::from_pem_file(dir.join("cert.pem")).expect("cert.pem")];
    let key = PrivateKeyDer::from_pem_file(dir.join("key.pem")).expect("key.pem");
    let mut c = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("TLS 1.3")
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .expect("cert and key");
    if stateless {
        c.ticketer = rustls::crypto::ring::Ticketer::new().expect("ticketer");
    } else {
        c.session_storage = Arc::new(TicketStore::default());
        c.max_early_data_size = 16 * 1024; // rustls accepts 0-RTT only with this stateful cache
        c.send_half_rtt_data = true; // answer 0-RTT reads before the client Finished
    }
    c.send_tls13_tickets = tickets; // a client ticket pool needs several (see amc/src/tls_ossl.rs)
    c
}

fn spawn_tcp(addr: String, stats: Arc<Stats>, tls: Option<Arc<rustls::ServerConfig>>) {
    let l = TcpListener::bind(&addr).unwrap_or_else(|e| panic!("bind {addr}: {e}"));
    thread::spawn(move || {
        for tcp in l.incoming().flatten() {
            let (stats, tls) = (stats.clone(), tls.clone());
            thread::spawn(move || match tls {
                Some(cfg) => {
                    stats.conns_tls.fetch_add(1, Relaxed);
                    let _ = serve_tls(tcp, cfg, &stats);
                }
                None => {
                    stats.conns_tcp.fetch_add(1, Relaxed);
                    let cpu0 = thread_cpu_ns();
                    let mut tcp = tcp;
                    let _ = tcp.set_nodelay(true);
                    let _ = serve_stream(&mut tcp, Session::new(&stats));
                    stats.plain_conn_cpu_ns.fetch_add(thread_cpu_ns() - cpu0, Relaxed);
                }
            });
        }
    });
}

fn spawn_uds(path: String, stats: Arc<Stats>) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::remove_file(&path);
    let l = UnixListener::bind(&path).unwrap_or_else(|e| panic!("bind {path}: {e}"));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("chmod socket");
    thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let stats = stats.clone();
            thread::spawn(move || {
                stats.conns_uds.fetch_add(1, Relaxed);
                let cpu0 = thread_cpu_ns();
                // Local mode: the peer uid must be the server's (server and CLI §5.1).
                if peer_uid(&s) == Some(unsafe { libc::getuid() }) {
                    let _ = serve_stream(&mut s, Session::new(&stats));
                }
                stats.plain_conn_cpu_ns.fetch_add(thread_cpu_ns() - cpu0, Relaxed);
            });
        }
    });
}

fn peer_uid(s: &std::os::unix::net::UnixStream) -> Option<u32> {
    use std::os::fd::AsRawFd;
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: getsockopt writes at most `len` bytes into `cred`.
    let rc = unsafe {
        libc::getsockopt(
            s.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut cred as *mut _ as *mut libc::c_void,
            &mut len,
        )
    };
    (rc == 0).then_some(cred.uid)
}

mod grpc {
    use super::{canned, Stats};
    use amc::pb;
    use amc_grpc::pb::agent_memory_server::{AgentMemory, AgentMemoryServer};
    use std::sync::{atomic::Ordering::Relaxed, Arc};
    use tonic::{Request, Response, Status};

    struct Svc(Arc<Stats>);

    #[tonic::async_trait]
    impl AgentMemory for Svc {
        async fn remember(&self, _: Request<pb::RememberRequest>) -> Result<Response<pb::RememberResponse>, Status> {
            self.0.grpc_calls.fetch_add(1, Relaxed);
            Ok(Response::new(canned::remember_response()))
        }
        async fn recall(&self, _: Request<pb::RecallRequest>) -> Result<Response<pb::RecallResponse>, Status> {
            self.0.grpc_calls.fetch_add(1, Relaxed);
            Ok(Response::new(canned::recall_response()))
        }
        async fn hello(&self, _: Request<pb::HelloRequest>) -> Result<Response<pb::HelloResponse>, Status> {
            let data = canned::hello_ok().output;
            Ok(Response::new(pb::HelloResponse {
                data,
                ..Default::default()
            }))
        }
    }

    /// tonic over TLS on a small tokio runtime (2 workers, as the gRPC edge in server and CLI §3).
    pub fn spawn(addr: String, dir: std::path::PathBuf, stats: Arc<Stats>) {
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("tokio");
            rt.block_on(async move {
                let id = tonic::transport::Identity::from_pem(
                    std::fs::read(dir.join("cert.pem")).unwrap(),
                    std::fs::read(dir.join("key.pem")).unwrap(),
                );
                tonic::transport::Server::builder()
                    .tls_config(tonic::transport::ServerTlsConfig::new().identity(id))
                    .expect("tls")
                    .add_service(AgentMemoryServer::new(Svc(stats)))
                    .serve(addr.parse().expect("grpc addr"))
                    .await
                    .expect("grpc serve");
            });
        });
    }
}

fn gencert(dir: &Path) {
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).expect("key");
    let params = rcgen::CertificateParams::new(vec!["agent-memoryd".into(), "localhost".into()]).expect("params");
    let cert = params.self_signed(&key).expect("self-signed");
    fs::create_dir_all(dir).expect("mkdir");
    fs::write(dir.join("cert.pem"), cert.pem()).expect("cert.pem");
    fs::write(dir.join("key.pem"), key.serialize_pem()).expect("key.pem");
    let pin: String = amc::tls_rustls::sha256(cert.der()).iter().map(|b| format!("{b:02x}")).collect();
    for (file, server) in [
        ("agent-memory.json", "tls://127.0.0.1:7443"),
        ("agent-memory.grpc.json", "grpcs://127.0.0.1:7444"),
        ("agent-memory.tcp.json", "tcp://127.0.0.1:7400"),
    ] {
        let json = format!("{{\n  \"server\": \"{server}\",\n  \"server_name\": \"agent-memoryd\",\n  \"cert_sha256\": \"{pin}\"\n}}\n");
        fs::write(dir.join(file), json).expect("config");
    }
    println!("wrote {}/{{cert.pem,key.pem,agent-memory*.json}}; cert_sha256 {pin}", dir.display());
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    match args.first().map(String::as_str) {
        Some("gencert") => gencert(Path::new(args.get(1).map_or("certs", |s| s.as_str()))),
        Some("serve") => {
            let stats = Arc::new(Stats::default());
            let dir = std::path::PathBuf::from(arg("--certs").unwrap_or("certs".into()));
            if let Some(p) = arg("--uds") {
                spawn_uds(p, stats.clone());
            }
            if let Some(a) = arg("--tcp") {
                spawn_tcp(a, stats.clone(), None);
            }
            if let Some(a) = arg("--tls") {
                let stateless = args.iter().any(|a| a == "--stateless-tickets");
                let tickets = arg("--tickets").map_or(4, |t| t.parse().expect("--tickets N"));
                spawn_tcp(a, stats.clone(), Some(Arc::new(tls_config(&dir, stateless, tickets))));
            }
            if let Some(a) = arg("--grpc") {
                grpc::spawn(a, dir, stats.clone());
            }
            eprintln!("am-stubd: serving (pid {})", std::process::id());
            loop {
                thread::park();
            }
        }
        _ => {
            eprintln!("usage: am-stubd gencert DIR | serve [--uds PATH] [--tcp ADDR] [--tls ADDR] [--grpc ADDR] [--certs DIR] [--tickets N] [--stateless-tickets]");
            std::process::exit(2)
        }
    }
}
