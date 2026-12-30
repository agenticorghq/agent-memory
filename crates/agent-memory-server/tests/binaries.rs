//! The two real binaries, end to end: `agent-memoryd init` and `serve` as a process (single
//! instance, graceful shutdown on SIGTERM), `agent-memory` as a process against it, the primer of
//! the CLI and the engine being one text, and SC-2: one application write per call, on the wire.
#![forbid(unsafe_code)]

mod support;

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use support::*;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn binaries() -> (PathBuf, PathBuf) {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let status = Command::new(cargo)
        .args(["build", "-p", "agent-memory", "-p", "agent-memoryd"])
        .current_dir(workspace_root())
        .status()
        .expect("cargo build");
    assert!(status.success());
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_root().join("target"));
    (target.join("debug/agent-memory"), target.join("debug/agent-memoryd"))
}

struct Machine {
    root: PathBuf,
    cli: PathBuf,
    daemon: PathBuf,
    repo: PathBuf,
}

impl Machine {
    fn new() -> Machine {
        let (cli, daemon) = binaries();
        let root = temp_root("bin");
        let repo = repo_dir(&root, "repo");
        for d in ["config", "state", "run"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::set_permissions(root.join("run"), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        Machine { root, cli, daemon, repo }
    }

    fn command(&self, bin: &Path) -> Command {
        let mut c = Command::new(bin);
        c.current_dir(&self.repo)
            .env_clear()
            .env("HOME", &self.root)
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_STATE_HOME", self.root.join("state"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .env("AGENT_MEMORY_DATA_ROOT", self.root.join("data"));
        c
    }

    fn cli(&self, args: &[&str]) -> (i32, String, String) {
        let out = self.command(&self.cli).args(args).output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn daemon(&self, args: &[&str]) -> (i32, String, String) {
        let out = self.command(&self.daemon).args(args).output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    /// Starts `serve` and waits for it to say where it listens.
    fn serve(&self) -> (Child, String) {
        let mut child = self
            .command(&self.daemon)
            .args(["serve"])
            .stderr(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap());
        let mut line = String::new();
        lines.read_line(&mut line).unwrap();
        assert!(line.starts_with("agent-memoryd serving:"), "{line}");
        // Keep draining stderr so the child never blocks on a full pipe.
        std::thread::spawn(move || {
            let mut sink = String::new();
            let _ = lines.read_to_string(&mut sink);
        });
        (child, line)
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn init_serve_remember_recall_and_a_graceful_sigterm() {
    let m = Machine::new();
    let (code, out, err) = m.daemon(&["init", "--listen", "127.0.0.1:0"]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("server  srv_") && out.contains("pin     sha256:") && out.contains("admin   adm_"),
        "{out}"
    );
    assert!(out.contains("audited with its id"), "{out}");
    // A second init refuses: nothing is replaced.
    let (code, _, err) = m.daemon(&["init"]);
    assert_eq!(code, 1);
    assert!(err.contains("already exists") || err.contains("initialized"), "{err}");
    // Serve before init on another root refuses and says what to run.
    let (code, _, err) = m.daemon(&["serve", "--data-root", m.root.join("nothing").to_str().unwrap()]);
    assert_eq!(code, 1);
    assert!(err.contains("not initialized") && err.contains("agent-memoryd init"), "{err}");

    let (mut server, banner) = m.serve();
    assert!(banner.contains("unix:") && banner.contains("tls://127.0.0.1:"), "{banner}");
    // SC-5: a second server on the same data root exits naming the listeners.
    let (code, _, err) = m.daemon(&["serve"]);
    assert_eq!(code, 1);
    assert!(err.contains("already serving at unix:"), "{err}");

    // The light CLI as a process: init, remember, recall, get, forget, whoami, help, primer.
    let (code, out, err) = m.cli(&["init", "backend", "--name", "Backend agent"]);
    assert_eq!(code, 0, "{out}{err}");
    let (code, out, err) = m.cli(&[
        "remember",
        "Billing tests fail on macOS because the rounding mode differs from Linux",
    ]);
    assert_eq!(code, 0, "{out}{err}");
    let r = out.split_whitespace().find(|w| w.starts_with("m-")).unwrap().to_string();
    let (code, out, _) = m.cli(&["recall", "why do billing tests fail on macOS"]);
    assert_eq!(code, 0);
    assert!(out.contains("rounding mode") && out.contains("<<<MEMORY"), "{out}");
    assert_eq!(m.cli(&["get", &r]).0, 0);
    let (code, out, _) = m.cli(&["whoami"]);
    assert_eq!(code, 0);
    assert!(out.contains("backend (agt_") && out.contains("role    agent"), "{out}");
    let (code, out, _) = m.cli(&["--help"]);
    assert_eq!((code, out.as_str()), (0, agent_memory_cli::help::HELP));
    let (code, out, _) = m.cli(&["primer"]);
    assert_eq!((code, out.as_str()), (0, agent_memory_cli::help::PRIMER));
    let (code, out, _) = m.cli(&["help", "remember"]);
    assert_eq!(code, 0);
    assert!(out.contains("Use when:") && out.contains("Examples:"), "{out}");
    // The admin key of the opt-in works from the binary too.
    let (code, out, err) = m.cli(&["agent", "list"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("agt_"), "{out}");
    // Exit codes: 2 for an unusable command line, 1 for a refusal.
    assert_eq!(m.cli(&["remember", "x", "--bogus"]).0, 2);
    assert_eq!(m.cli(&["frobnicate"]).0, 2);
    assert_eq!(m.cli(&["get", "m-doesnotexist"]).0, 1);

    // SIGTERM: a graceful shutdown, exit 0, the socket gone, the lock released.
    let status = Command::new("kill").args(["-TERM", &server.id().to_string()]).status().unwrap();
    assert!(status.success());
    let t = Instant::now();
    let exit = loop {
        if let Some(s) = server.try_wait().unwrap() {
            break s;
        }
        assert!(t.elapsed() < Duration::from_secs(8), "the server did not stop");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(exit.success(), "{exit:?}");
    let sock = m.root.join("run/agent-memory/agent-memoryd.sock");
    assert!(!sock.exists(), "the socket is removed on shutdown");
    // The data survived: serve again and read the memory back.
    let (mut server, _) = m.serve();
    let (code, out, err) = m.cli(&["get", &r]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("rounding mode"), "{out}");
    let _ = Command::new("kill").args(["-TERM", &server.id().to_string()]).status();
    let _ = server.wait();
}

#[test]
fn the_cli_and_the_engine_print_one_primer() {
    assert_eq!(agent_memory_cli::help::PRIMER, agent_memory_core::read::context::PRIMER);
}

/// SC-2: with a cached token the CLI writes once and reads `HelloOk` and `Result`, over the Unix
/// socket and over TLS after the handshake. A recording proxy sits between the CLI and the server.
#[test]
fn one_call_is_one_application_write_sc_2() {
    let w = World::new();
    w.init_agent("backend");
    // Prime the token cache.
    assert_eq!(w.cli(&["remember", "priming the cache"]).code, 0);
    let record = |path: &Path, target: String| -> Arc<Mutex<Vec<(char, usize)>>> {
        let log: Arc<Mutex<Vec<(char, usize)>>> = Arc::new(Mutex::new(Vec::new()));
        let listener = UnixListener::bind(path).unwrap();
        let l2 = log.clone();
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let server = if let Some(p) = target.strip_prefix("unix:") {
                    UnixStreamOrTcp::Unix(UnixStream::connect(p).unwrap())
                } else {
                    UnixStreamOrTcp::Tcp(std::net::TcpStream::connect(target.strip_prefix("tcp:").unwrap()).unwrap())
                };
                let (mut c_r, mut c_w) = (client.try_clone().unwrap(), client);
                let (mut s_r, mut s_w) = server.split();
                let log_up = l2.clone();
                let up = std::thread::spawn(move || {
                    let mut b = [0u8; 65536];
                    while let Ok(n) = c_r.read(&mut b) {
                        if n == 0 {
                            break;
                        }
                        log_up.lock().unwrap().push(('>', n));
                        if s_w.write_all(&b[..n]).is_err() {
                            break;
                        }
                    }
                });
                let log_down = l2.clone();
                let down = std::thread::spawn(move || {
                    let mut b = [0u8; 65536];
                    while let Ok(n) = s_r.read(&mut b) {
                        if n == 0 {
                            break;
                        }
                        log_down.lock().unwrap().push(('<', n));
                        if c_w.write_all(&b[..n]).is_err() {
                            break;
                        }
                    }
                    let _ = c_w.shutdown(std::net::Shutdown::Both);
                });
                let _ = up.join();
                let _ = down.join();
            }
        });
        log
    };
    // Over the Unix socket: exactly one write from the client (the preface, Hello and Call), and
    // the server's HelloOk and Result.
    let proxy = w.root.join("proxy.sock");
    let log = record(&proxy, format!("unix:{}", w.sock.display()));
    let mut env = w.env.clone();
    env.set("AGENT_MEMORY_SERVER", &format!("unix:{}", proxy.display()));
    let out = run_cli(&env, &["recall", "priming"]);
    assert_eq!(out.code, 0, "{}", out.all());
    std::thread::sleep(Duration::from_millis(100));
    let seen = log.lock().unwrap().clone();
    let writes: Vec<_> = seen.iter().filter(|(d, _)| *d == '>').collect();
    assert_eq!(writes.len(), 1, "one application write from the client: {seen:?}");
    assert!(
        writes[0].1 > frame_len_floor(),
        "the preface, the Hello and the Call in that write: {seen:?}"
    );
    assert!(seen.iter().any(|(d, _)| *d == '<'), "{seen:?}");

    // Over TLS: the request leaves in the same flight as the client's `Finished`, so the client
    // writes twice in all (its `ClientHello`, then `Finished` with the request), never once more
    // for the call.
    let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy_addr = tcp.local_addr().unwrap();
    let real = w.tls_addr();
    let tls_log: Arc<Mutex<Vec<(char, usize)>>> = Arc::new(Mutex::new(Vec::new()));
    let l2 = tls_log.clone();
    std::thread::spawn(move || {
        for client in tcp.incoming().flatten() {
            let server = std::net::TcpStream::connect(real).unwrap();
            let (mut c_r, mut c_w) = (client.try_clone().unwrap(), client);
            let (mut s_r, mut s_w) = (server.try_clone().unwrap(), server);
            let up_log = l2.clone();
            let up = std::thread::spawn(move || {
                let mut b = [0u8; 65536];
                while let Ok(n) = c_r.read(&mut b) {
                    if n == 0 || s_w.write_all(&b[..n]).is_err() {
                        break;
                    }
                    up_log.lock().unwrap().push(('>', n));
                }
            });
            let down_log = l2.clone();
            let down = std::thread::spawn(move || {
                let mut b = [0u8; 65536];
                while let Ok(n) = s_r.read(&mut b) {
                    if n == 0 || c_w.write_all(&b[..n]).is_err() {
                        break;
                    }
                    down_log.lock().unwrap().push(('<', n));
                }
                let _ = c_w.shutdown(std::net::Shutdown::Both);
            });
            let _ = up.join();
            let _ = down.join();
        }
    });
    let mut tls_env = w.tls_env(&w.repo);
    tls_env.set("AGENT_MEMORY_SERVER", &format!("tls://{proxy_addr}"));
    let out = run_cli(&tls_env, &["recall", "priming"]);
    assert_eq!(out.code, 0, "{}", out.all());
    std::thread::sleep(Duration::from_millis(150));
    let seen = tls_log.lock().unwrap().clone();
    let up: Vec<_> = seen.iter().filter(|(d, _)| *d == '>').collect();
    assert!(
        up.len() <= 3,
        "ClientHello, then Finished with the call (and at most a close_notify): {seen:?}"
    );
}

fn frame_len_floor() -> usize {
    4 + 4 + 40
}

enum UnixStreamOrTcp {
    Unix(UnixStream),
    Tcp(std::net::TcpStream),
}

impl UnixStreamOrTcp {
    fn split(self) -> (Box<dyn Read + Send>, Box<dyn Write + Send>) {
        match self {
            UnixStreamOrTcp::Unix(s) => (Box::new(s.try_clone().unwrap()), Box::new(s)),
            UnixStreamOrTcp::Tcp(s) => (Box::new(s.try_clone().unwrap()), Box::new(s)),
        }
    }
}
