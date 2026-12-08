//! The two listeners (server and CLI §4.1): the Unix socket (directory `0700`, socket `0600`, the
//! peer's uid checked against the server's) and TLS over TCP (TLS 1.3, ALPN `amp/1`, no
//! resumption). One thread per connection, blocking I/O. There is no plaintext TCP listener.

use std::io;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use agent_memory_platform::fs as pfs;
use agent_memory_platform::{effective_uid, peer_credentials, set_tcp_keepalive};
use agent_memory_proto::frame::KEEPALIVE_IDLE_S;

use crate::conn::{self, Binding, Shared, StreamControl};
use crate::gateway::{ConnInfo, Transport};
use crate::tls_io;

/// A running listener: stop it, or read where it listens.
pub struct Listener {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    wake: Box<dyn Fn() + Send + Sync>,
    cleanup: Option<PathBuf>,
}

impl Listener {
    /// Stops accepting and joins the accept thread (connections already accepted stay up).
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        (self.wake)();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        if let Some(p) = self.cleanup.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Binds the Unix socket: its directory `0700` (created if need be), a stale socket file removed
/// (the single-instance lock is held, so nobody serves it), the socket itself `0600`.
pub fn unix(shared: Arc<Shared>, path: &Path) -> io::Result<Listener> {
    if let Some(dir) = path.parent() {
        pfs::ensure_private_dir(dir).map_err(|e| io::Error::other(format!("{}: {e}", dir.display())))?;
    }
    match std::fs::symlink_metadata(path) {
        Ok(md) if md.file_type().is_socket() => std::fs::remove_file(path)?,
        Ok(_) => return Err(io::Error::other(format!("{} exists and is not a socket", path.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(path)?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let server_uid = effective_uid();
    let thread = std::thread::Builder::new().name("accept-unix".into()).spawn(move || {
        for stream in listener.incoming() {
            if stop2.load(Ordering::SeqCst) {
                break;
            }
            let Ok(stream) = stream else { continue };
            // Over the cap: closed here, before a thread is spawned.
            let Some(permit) = shared.admission.admit(None) else { continue };
            let shared = shared.clone();
            let _ = std::thread::Builder::new().name("conn-unix".into()).spawn(move || {
                let _permit = permit;
                serve_unix(shared, stream, server_uid);
            });
        }
    })?;
    let wake_path = path.to_path_buf();
    Ok(Listener {
        stop,
        thread: Some(thread),
        wake: Box::new(move || {
            let _ = UnixStream::connect(&wake_path);
        }),
        cleanup: Some(path.to_path_buf()),
    })
}

fn serve_unix(shared: Arc<Shared>, stream: UnixStream, server_uid: u32) {
    // SC-4: a connection from another OS user is refused before a byte is read.
    let Ok(cred) = peer_credentials(&stream) else { return };
    if cred.uid != server_uid {
        return;
    }
    let (Ok(reader), Ok(writer), Ok(ctl)) = (stream.try_clone(), stream.try_clone(), stream.try_clone()) else {
        return;
    };
    drop(stream);
    let info = ConnInfo {
        transport: Transport::Unix { peer_uid: cred.uid },
        source: "unix".into(),
        server_uid,
        conn_id: 0,
    };
    conn::serve(
        shared,
        info,
        Binding::Challenge,
        reader,
        writer,
        Box::new(StreamControl { stream: ctl }),
    );
}

/// Binds the TLS port (port 0 picks a free one); the listener starts with [`tls`], once the
/// server knows the address it will tell clients about.
pub fn bind_tls(addr: SocketAddr) -> io::Result<(TcpListener, SocketAddr)> {
    let listener = TcpListener::bind(addr)?;
    let local = listener.local_addr()?;
    Ok((listener, local))
}

/// Starts accepting on a bound TLS port.
pub fn tls(shared: Arc<Shared>, listener: TcpListener, config: Arc<rustls::ServerConfig>) -> io::Result<Listener> {
    let local = listener.local_addr()?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let server_uid = effective_uid();
    let thread = std::thread::Builder::new().name("accept-tls".into()).spawn(move || {
        for stream in listener.incoming() {
            if stop2.load(Ordering::SeqCst) {
                break;
            }
            let Ok(stream) = stream else { continue };
            let accepted_at = Instant::now();
            let peer = stream.peer_addr().map(|a| a.ip()).ok();
            // Over the global or the per-IP cap: closed here, before a thread is spawned.
            let Some(permit) = shared.admission.admit(Some(peer.unwrap_or(std::net::Ipv4Addr::UNSPECIFIED.into()))) else {
                continue;
            };
            let (shared, config) = (shared.clone(), config.clone());
            let _ = std::thread::Builder::new().name("conn-tls".into()).spawn(move || {
                let _permit = permit;
                serve_tls(shared, stream, config, server_uid, accepted_at);
            });
        }
    })?;
    let wake_addr = if local.ip().is_unspecified() {
        SocketAddr::new(std::net::Ipv4Addr::LOCALHOST.into(), local.port())
    } else {
        local
    };
    Ok(Listener {
        stop,
        thread: Some(thread),
        wake: Box::new(move || {
            let _ = TcpStream::connect_timeout(&wake_addr, Duration::from_millis(500));
        }),
        cleanup: None,
    })
}

fn serve_tls(shared: Arc<Shared>, tcp: TcpStream, config: Arc<rustls::ServerConfig>, server_uid: u32, accepted_at: Instant) {
    let source = tcp.peer_addr().map(|a| a.ip().to_string()).unwrap_or_else(|_| "tcp".into());
    let _ = set_tcp_keepalive(&tcp, KEEPALIVE_IDLE_S);
    let Ok(ctl) = tcp.try_clone() else { return };
    // The handshake and the first `Hello` share one deadline from accept; a peer that does not
    // finish the handshake in time is dropped silently.
    let hello_by = accepted_at + shared.limits.hello_deadline;
    let Ok(accepted) = tls_io::accept_by(tcp, config, hello_by) else {
        return;
    };
    let info = ConnInfo {
        transport: Transport::Tls,
        source,
        server_uid,
        conn_id: 0,
    };
    conn::serve_by(
        shared,
        info,
        Binding::Exporter(accepted.exporter),
        accepted.read,
        accepted.write,
        Box::new(StreamControl { stream: ctl }),
        hello_by,
    );
}
