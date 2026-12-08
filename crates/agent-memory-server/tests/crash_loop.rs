//! A1a-6, the crash part (P1a A13): kill -9 during a multi-agent write loop, many times, through
//! the real `agent-memoryd` binary, and every acknowledged write is there exactly once afterwards.
//!
//! Several writers (one per agent, and a few instances of one shared agent) write memories over the
//! Unix socket with host tokens, each with an idempotency key. A write the server did not answer
//! (the process was killed, the socket is gone) is retried with the same key until it is answered,
//! which is what the CLI's spool replay does. Between kills the supervisor restarts the server on
//! the same data root and checks, from the new process, that the memories acknowledged before the
//! kill are all present. At the end every writer has every write acknowledged, and each agent's
//! store holds exactly as many memories as the writers were acknowledged for: none lost, none
//! doubled (a replayed retry of a committed-but-unacknowledged write answers from the idempotency
//! record).
//!
//! `crash_loop_short` runs 4 cycles with every `cargo test`; the 50-cycle run of the acceptance
//! criterion is `AM_CRASH_CYCLES=50 cargo test -p agent-memory-server --test crash_loop -- --ignored
//! --nocapture crash_loop_fifty`.
#![forbid(unsafe_code)]

mod support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_memory_cli::client::{self, CallError, Route, Who};
use agent_memory_cli::transport::Target;
use agent_memory_cli::Env;
use serde_json::{json, Value};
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
    sock: PathBuf,
}

impl Machine {
    fn new() -> Machine {
        let (cli, daemon) = binaries();
        let root = temp_root("crash");
        let repo = repo_dir(&root, "repo");
        for d in ["config", "state", "run"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::set_permissions(root.join("run"), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        let sock = root.join("run/agent-memory/agent-memoryd.sock");
        Machine {
            root,
            cli,
            daemon,
            repo,
            sock,
        }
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

    fn daemon_ok(&self, args: &[&str]) -> String {
        let out = self.command(&self.daemon).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn cli_ok(&self, args: &[&str]) -> String {
        let out = self.command(&self.cli).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Starts `serve` and waits until it accepts a connection on the socket (the caller kills and waits).
    #[allow(clippy::zombie_processes)]
    fn serve(&self) -> Child {
        let child = self
            .command(&self.daemon)
            .args(["serve", "--listen", "off"])
            .stderr(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let t = Instant::now();
        loop {
            if std::os::unix::net::UnixStream::connect(&self.sock).is_ok() {
                return child;
            }
            assert!(t.elapsed() < Duration::from_secs(30), "the server did not come up");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// One call over the Unix socket with a host token; `Err` when nobody answered.
fn call(env: &Env, sock: &Path, token: &str, method: &str, body: &Value) -> Result<Value, CallError> {
    let targets = [Target::Unix(sock.to_path_buf())];
    let route = Route {
        env,
        server_id: "",
        targets: &targets,
        timeout: Duration::from_secs(20),
    };
    let reply = client::call(&route, &Who::Host(token), &self::method(method), &[], Some(&body.to_string()))?;
    let text = String::from_utf8_lossy(&reply.result.rendered).into_owned();
    serde_json::from_str(&text).map_err(|e| CallError::Protocol(format!("{e}: {text:?}")))
}

fn ref_of(v: &Value) -> Option<String> {
    v.pointer("/data/written/0/ref")?.as_str().map(str::to_string)
}

/// A writer's record: the references the server acknowledged, with the number of the write.
type Acked = Arc<Mutex<Vec<(u64, String)>>>;

struct Writer {
    agent: String,
    acked: Acked,
}

fn run_writer(
    env: Env,
    sock: PathBuf,
    token: String,
    agent: String,
    instance: u32,
    stop: Arc<AtomicBool>,
    acked: Acked,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut n = 0u64;
        while !stop.load(Ordering::SeqCst) {
            n += 1;
            let key = format!("crash-{agent}-{instance}-{n}");
            let body = json!({
                "meta": {"agent": agent, "idempotency_key": key, "render": "json"},
                "input": {"text": format!("write {n} of instance {instance} of {agent}: the crash loop's own memory number {n}")}
            });
            // Retry the same write, with the same key, until the server answers it.
            loop {
                if let Ok(v) = call(&env, &sock, &token, "Remember", &body) {
                    {
                        if let Some(r) = ref_of(&v) {
                            acked.lock().unwrap().push((n, r));
                            break;
                        }
                        // An error answer: a busy or draining server is retried; anything else is a bug.
                        let code = v.pointer("/error/code").and_then(Value::as_str).unwrap_or("?").to_string();
                        assert!(
                            matches!(code.as_str(), "busy" | "unavailable" | "shutting_down" | "deadline_exceeded"),
                            "unexpected refusal of write {n}: {v}"
                        );
                    }
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        }
    })
}

/// How many of `refs` the server has (in batches of 50).
fn present(env: &Env, sock: &Path, token: &str, agent: &str, refs: &[String]) -> usize {
    let mut found = 0;
    for chunk in refs.chunks(50) {
        let body = json!({"meta": {"agent": agent, "render": "json"}, "input": {"refs": chunk}});
        loop {
            match call(env, sock, token, "Get", &body) {
                // An error answer (busy, draining) is not "absent": ask again.
                Ok(v) if v.pointer("/data/memories").is_some() => {
                    found += v.pointer("/data/memories").and_then(Value::as_array).map_or(0, Vec::len);
                    break;
                }
                _ => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }
    found
}

fn total(env: &Env, sock: &Path, token: &str, agent: &str) -> u64 {
    let body = json!({"meta": {"agent": agent, "render": "json"}, "input": {"limit": 1}});
    loop {
        match call(env, sock, token, "List", &body) {
            Ok(v) if v.pointer("/data/total").is_some() => return v.pointer("/data/total").and_then(Value::as_u64).unwrap(),
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

fn crash_loop(cycles: usize) {
    let m = Machine::new();
    m.daemon_ok(&["init", "--listen", "127.0.0.1:0"]);
    let mut server = m.serve();

    // Eight agents with one writer each, and one agent with four instances writing at once.
    let mut agents: Vec<(String, u32)> = (0..8).map(|i| (format!("agt_crash{i}"), 1)).collect();
    agents.push(("agt_crashshared".into(), 4));
    let mut tokens = BTreeMap::new();
    for (a, _) in &agents {
        m.cli_ok(&["agent", "create", a, "--agent-id", a]);
        let out = m.cli_ok(&["token", "issue", a, "--ttl-s", "86400", "--label", "crash-loop"]);
        let token = out.lines().find(|l| l.starts_with("amt_")).expect("a token").to_string();
        tokens.insert(a.clone(), token);
    }

    let env = Env::isolated(&m.root.join("client"), m.repo.clone());
    let stop = Arc::new(AtomicBool::new(false));
    let mut writers = Vec::new();
    let mut handles = Vec::new();
    for (a, instances) in &agents {
        for i in 0..*instances {
            let acked: Acked = Arc::new(Mutex::new(Vec::new()));
            handles.push(run_writer(
                env.clone(),
                m.sock.clone(),
                tokens[a].clone(),
                a.clone(),
                i,
                stop.clone(),
                acked.clone(),
            ));
            writers.push(Writer { agent: a.clone(), acked });
        }
    }

    let refs_of = |agent: &str| -> Vec<String> {
        writers
            .iter()
            .filter(|w| w.agent == agent)
            .flat_map(|w| w.acked.lock().unwrap().iter().map(|(_, r)| r.clone()).collect::<Vec<_>>())
            .collect()
    };

    // Between kills: every writer's newest 150 acknowledgements and every 25th older one (the whole
    // set is checked once at the end; a full check every cycle is quadratic).
    let sample_of = |agent: &str| -> Vec<String> {
        writers
            .iter()
            .filter(|w| w.agent == agent)
            .flat_map(|w| {
                let v = w.acked.lock().unwrap();
                let n = v.len();
                v.iter()
                    .enumerate()
                    .filter(|(i, _)| i + 150 >= n || i % 25 == 0)
                    .map(|(_, (_, r))| r.clone())
                    .collect::<Vec<_>>()
            })
            .collect()
    };

    let mut rng = 0x2545_f491_4f6c_dd1du64;
    let mut checked = 0usize;
    for cycle in 1..=cycles {
        // Let the writers run for a while (the batches in flight differ every cycle), then kill -9.
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        std::thread::sleep(Duration::from_millis(150 + rng % 450));
        let before: BTreeMap<String, Vec<String>> = agents.iter().map(|(a, _)| (a.clone(), sample_of(a))).collect();
        server.kill().expect("kill -9");
        let _ = server.wait();
        server = m.serve();
        // Everything acknowledged before the kill is there in the new process.
        for (a, refs) in &before {
            let found = present(&env, &m.sock, &tokens[a], a, refs);
            assert_eq!(
                found,
                refs.len(),
                "cycle {cycle}: {a} lost {} acknowledged writes",
                refs.len() - found
            );
            checked += refs.len();
        }
    }

    stop.store(true, Ordering::SeqCst);
    for h in handles {
        h.join().expect("a writer panicked");
    }
    // Every write was acknowledged in the end; each store holds exactly those: none lost, none doubled.
    let mut writes = 0usize;
    for (a, _) in &agents {
        let refs = refs_of(a);
        let mut unique = refs.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), refs.len(), "{a}: the same reference acknowledged twice");
        assert_eq!(
            present(&env, &m.sock, &tokens[a], a, &refs),
            refs.len(),
            "{a}: an acknowledged write is gone"
        );
        assert_eq!(
            total(&env, &m.sock, &tokens[a], a),
            refs.len() as u64,
            "{a}: the store holds other than what was acknowledged"
        );
        writes += refs.len();
    }
    println!("crash loop: {cycles} kill -9 cycles, {} agents, {writes} acknowledged writes, {checked} presence checks across restarts, none lost, none doubled", agents.len());
    let _ = server.kill();
    let _ = server.wait();
}

#[test]
fn crash_loop_short() {
    crash_loop(4);
}

#[test]
#[ignore = "the 50-cycle acceptance run: about a minute"]
fn crash_loop_fifty() {
    let cycles = std::env::var("AM_CRASH_CYCLES").ok().and_then(|v| v.parse().ok()).unwrap_or(50);
    crash_loop(cycles);
}
