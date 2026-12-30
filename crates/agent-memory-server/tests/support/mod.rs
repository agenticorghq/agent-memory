//! A test world: an initialized data root and a running server (Unix socket and TLS on loopback),
//! a repository directory and an isolated environment for the light CLI, run in process.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::SocketAddr;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_cli::{Env, Io};
use agent_memory_core::ports::{Clock, SystemClock, VirtualClock};
use agent_memory_proto::frame::{self, ReadError, Reader};
use agent_memory_proto::v1::frame::Body;
use agent_memory_proto::v1::{self, Frame};
use agent_memory_server::init::{self, InitOptions};
use agent_memory_server::{BackendChoice, Layout, Limits, Running, ServeConfig, Settings};
use prost::Message;

pub struct Out {
    pub code: i32,
    pub out: String,
    pub err: String,
}

impl Out {
    pub fn all(&self) -> String {
        format!("{}{}", self.out, self.err)
    }

    /// The ref after `ok ` in a write's output.
    pub fn written_ref(&self) -> String {
        self.out
            .split_whitespace()
            .find(|w| w.starts_with("m-"))
            .unwrap_or_else(|| panic!("no memory ref in {:?} / {:?}", self.out, self.err))
            .to_string()
    }
}

#[derive(Clone)]
pub struct Opts {
    pub backend: BackendChoice,
    pub limits: Limits,
    pub delay: Option<Duration>,
    pub virtual_clock: bool,
    pub admin: bool,
    pub tls: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            backend: BackendChoice::Memory,
            limits: Limits::default(),
            delay: None,
            virtual_clock: false,
            admin: true,
            tls: true,
        }
    }
}

pub struct World {
    pub root: PathBuf,
    pub layout: Layout,
    pub running: Option<Running>,
    pub repo: PathBuf,
    pub env: Env,
    pub sock: PathBuf,
    pub clock: Arc<dyn Clock>,
    pub virtual_clock: Option<Arc<VirtualClock>>,
    pub opts: Opts,
    pub server_id: String,
}

static N: AtomicU64 = AtomicU64::new(0);

fn temp_base() -> PathBuf {
    std::env::var_os("TMPDIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let d = std::env::temp_dir();
            if d.as_os_str().is_empty() {
                PathBuf::from("/tmp")
            } else {
                d
            }
        })
}

pub fn temp_root(_tag: &str) -> PathBuf {
    // Keep the leaf compact so `<TMPDIR>/<leaf>/run/agent-memory/agent-memoryd.sock`
    // stays within Unix domain socket SUN_LEN (103 B macOS / 107 B Linux).
    let p = temp_base().join(format!("a{:x}-{:x}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    // Private, as a real socket directory is: the CLI refuses any other (audit finding 1).
    std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    p
}

pub fn repo_dir(root: &std::path::Path, name: &str) -> PathBuf {
    let p = root.join(name);
    std::fs::create_dir_all(p.join(".git")).unwrap();
    p
}

impl World {
    pub fn start(opts: Opts) -> World {
        let root = temp_root("w");
        let layout = Layout::new(root.join("data"));
        let sock = root.join("run").join("s.sock");
        let repo = repo_dir(&root, "repo");
        let mut env = Env::isolated(&root.join("cli"), repo.clone());
        env.default_socket = sock.clone();
        let (clock, virtual_clock): (Arc<dyn Clock>, Option<Arc<VirtualClock>>) = if opts.virtual_clock {
            let v = Arc::new(VirtualClock::new(SystemClock.now_ms()));
            (v.clone(), Some(v))
        } else {
            (Arc::new(SystemClock), None)
        };
        if let Some(v) = &virtual_clock {
            let v = v.clone();
            env.clock = Some(Arc::new(move || v.now_ms()));
        }
        let settings = Settings {
            tls_listen: "127.0.0.1:0".into(),
            socket: Some(sock.to_string_lossy().into_owned()),
        };
        let mut init_opts = InitOptions::new(layout.clone(), settings);
        // Without `admin` the owner key still exists, in a directory the agents' CLI does not see.
        init_opts.owner_admin_key = true;
        init_opts.config_dir = Some(if opts.admin {
            env.config_dir.clone()
        } else {
            root.join("admin-config")
        });
        let report = init::run(init_opts).expect("init");
        let mut w = World {
            root,
            layout,
            running: None,
            repo,
            env,
            sock,
            clock,
            virtual_clock,
            opts,
            server_id: report.server_id,
        };
        w.restart();
        w
    }

    pub fn new() -> World {
        World::start(Opts::default())
    }

    fn serve_config(&self) -> ServeConfig {
        let mut cfg = ServeConfig::new(self.layout.clone());
        cfg.backend = self.opts.backend;
        cfg.limits = self.opts.limits.clone();
        cfg.clock = self.clock.clone();
        cfg.unix_socket = Some(Some(self.sock.clone()));
        cfg.tls_listen = Some(self.opts.tls.then(|| "127.0.0.1:0".parse().unwrap()));
        cfg.test_delay = self.opts.delay;
        cfg
    }

    /// (Re)starts the server on the same data root and socket.
    pub fn restart(&mut self) {
        if let Some(r) = self.running.take() {
            r.shutdown();
        }
        self.running = Some(agent_memory_server::start(self.serve_config()).expect("start"));
    }

    pub fn stop(&mut self) {
        if let Some(r) = self.running.take() {
            r.shutdown();
        }
    }

    /// The audit log as text: one line per `auth_log` row, `event credential kind agent detail`.
    pub fn audit(&self) -> String {
        let rows = self.running().gateway.auth.registry().auth_log(0, 100_000).expect("auth_log");
        rows.iter()
            .map(|r| {
                format!(
                    "{} {} {} {} {}\n",
                    r.event,
                    r.credential_id.as_deref().unwrap_or("-"),
                    r.kind.as_deref().unwrap_or("-"),
                    r.agent_id.as_deref().unwrap_or("-"),
                    r.detail
                )
            })
            .collect()
    }

    pub fn running(&self) -> &Running {
        self.running.as_ref().expect("the server is running")
    }

    pub fn tls_addr(&self) -> SocketAddr {
        self.running().tls_addr.expect("a TLS listener")
    }

    pub fn pins(&self) -> Vec<String> {
        self.running().identity.pins()
    }

    /// An environment of another working directory (another repository), same machine.
    pub fn env_in(&self, cwd: PathBuf) -> Env {
        let mut e = self.env.clone();
        e.cwd = cwd;
        e
    }

    pub fn cli(&self, args: &[&str]) -> Out {
        run_cli(&self.env, args)
    }

    /// `agent-memory init <handle>` in the world's repository; asserts it worked.
    pub fn init_agent(&self, handle: &str) -> Out {
        if self.opts.admin {
            let out = self.cli(&["init", handle, "--name", &format!("Agent {handle}")]);
            assert_eq!(out.code, 0, "init {handle}: {}", out.all());
            return out;
        }
        // The agents' machine holds no admin key: enroll with the owner's key from its own
        // directory, then move the device key over.
        let mut admin = self.env.clone();
        admin.config_dir = self.root.join("admin-config");
        let out = run_cli(&admin, &["init", handle, "--name", &format!("Agent {handle}")]);
        assert_eq!(out.code, 0, "init {handle}: {}", out.all());
        for srv in std::fs::read_dir(admin.config_dir.join("keys")).unwrap().flatten() {
            let name = srv.file_name();
            if !name.to_string_lossy().starts_with("srv_") {
                continue;
            }
            let dest = self.env.config_dir.join("keys").join(&name);
            agent_memory_platform::fs::ensure_private_dir(&dest).unwrap();
            for f in std::fs::read_dir(srv.path()).unwrap().flatten() {
                if !f.file_name().to_string_lossy().starts_with("adm_") {
                    std::fs::rename(f.path(), dest.join(f.file_name())).unwrap();
                }
            }
        }
        out
    }

    pub fn tls_env(&self, repo: &std::path::Path) -> Env {
        let mut e = self.env_in(repo.to_path_buf());
        e.set("AGENT_MEMORY_SERVER", &format!("tls://{}", self.tls_addr()));
        e.set("AGENT_MEMORY_SERVER_PIN", &self.pins().join(","));
        e
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.stop();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub fn run_cli(env: &Env, args: &[&str]) -> Out {
    run_cli_with_input(env, args, "")
}

pub fn run_cli_with_input(env: &Env, args: &[&str], input: &str) -> Out {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut stdin = input.as_bytes();
    let code = {
        let mut io = Io {
            out: &mut out,
            err: &mut err,
            input: &mut stdin,
        };
        agent_memory_cli::run(env, args.iter().map(|a| a.to_string()).collect(), &mut io)
    };
    Out {
        code,
        out: String::from_utf8_lossy(&out).into_owned(),
        err: String::from_utf8_lossy(&err).into_owned(),
    }
}

// ---- raw frames ---------------------------------------------------------------------------------

pub struct Raw {
    pub stream: UnixStream,
    reader: Reader<UnixStream>,
}

impl Raw {
    pub fn connect(sock: &std::path::Path) -> Raw {
        let stream = UnixStream::connect(sock).expect("connect");
        let reader = Reader::new(stream.try_clone().unwrap());
        Raw { stream, reader }
    }

    pub fn send(&mut self, bytes: &[u8]) {
        self.stream.write_all(bytes).unwrap();
    }

    pub fn recv(&mut self, wait: Duration) -> Option<Frame> {
        self.stream.set_read_timeout(Some(wait)).unwrap();
        match self.reader.next() {
            Ok(f) => f,
            Err(ReadError::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => None,
            Err(ReadError::Io(_)) => None,
            Err(e) => panic!("{e}"),
        }
    }

    /// Whether the server closes the connection within `wait` (reading nothing more).
    pub fn closed_within(&mut self, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        let mut b = [0u8; 1];
        while Instant::now() < deadline {
            self.stream.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
            match self.stream.read(&mut b) {
                Ok(0) => return true,
                Ok(_) => return false,
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => return true,
            }
        }
        false
    }
}

pub fn hello(auth: Option<v1::hello::Auth>) -> Vec<u8> {
    frame::encode(
        0,
        Body::Hello(v1::Hello {
            input: Some(v1::HelloInput {
                client: "test".into(),
                protocol: vec![1],
            }),
            auth,
        }),
    )
}

pub fn call_frame(id: u64, method: &str, request: Vec<u8>) -> Vec<u8> {
    frame::encode(
        id,
        Body::Call(v1::Call {
            method: method.into(),
            request,
            json_request: String::new(),
        }),
    )
}

/// An encoded `XRequest` of an anonymous call.
pub fn request<M: Message>(meta: v1::RequestMeta, input: &M) -> Vec<u8> {
    agent_memory_core::dispatch::reply::RawRequest {
        meta: Some(meta),
        input: Some(input.encode_to_vec()),
    }
    .encode_to_vec()
}

pub fn method(name: &str) -> String {
    format!("agentmemory.v1.AgentMemory/{name}")
}

pub fn preface() -> Vec<u8> {
    frame::PREFACE.to_vec()
}

pub fn result_of(f: &Frame) -> &v1::Result {
    match &f.body {
        Some(Body::Result(r)) => r,
        other => panic!("not a Result: {other:?}"),
    }
}

pub fn go_away_of(f: &Frame) -> &v1::GoAway {
    match &f.body {
        Some(Body::GoAway(g)) => g,
        other => panic!("not a GoAway: {other:?}"),
    }
}
