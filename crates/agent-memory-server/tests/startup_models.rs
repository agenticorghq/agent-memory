//! Start-up log warnings when the embedding or verifier model is missing.
#![forbid(unsafe_code)]
#![cfg(feature = "embed")]

use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const CHILD_ARGS_ENV: &str = "AM_STARTUP_MODELS_CHILD_ARGS";

fn temp_root(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("am-startup-models-{tag}-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for d in ["config", "state", "run"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    std::fs::set_permissions(root.join("run"), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    root
}

/// Spawns this already-compiled `embed`-enabled test binary into `daemon_child_entry`, which
/// invokes `agent_memory_server::daemon::run` directly without a nested `cargo build` or touching
/// `<target>/<profile>/agent-memoryd`.
fn daemon_cmd(root: &Path, args: &[&str]) -> Command {
    let exe = std::env::current_exe().expect("current test executable");
    let mut c = Command::new(exe);
    c.args(["--exact", "daemon_child_entry", "--ignored", "--nocapture"])
        .env_clear()
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_RUNTIME_DIR", root.join("run"))
        .env("AGENT_MEMORY_DATA_ROOT", root.join("data"))
        .env(CHILD_ARGS_ENV, args.join("\n"));
    c
}

struct DaemonGuard {
    root: PathBuf,
    child: Option<Child>,
}

impl DaemonGuard {
    fn new(root: PathBuf) -> Self {
        Self { root, child: None }
    }

    fn stop_gracefully(&mut self, timeout: Duration) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let _ = Command::new("kill").args(["-TERM", &child.id().to_string()]).status();
        let deadline = Instant::now() + timeout;
        loop {
            if child.try_wait().unwrap().is_some() {
                return;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("daemon did not stop on SIGTERM");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for DaemonGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            if child.try_wait().ok().flatten().is_none() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
#[ignore = "helper entry point spawned by startup_log_warns_when_embedder_and_verifier_are_missing"]
fn daemon_child_entry() {
    let Some(raw) = std::env::var_os(CHILD_ARGS_ENV) else {
        return;
    };
    let args: Vec<OsString> = raw
        .to_string_lossy()
        .split('\n')
        .filter(|s| !s.is_empty())
        .map(OsString::from)
        .collect();
    std::process::exit(agent_memory_server::daemon::run(args));
}

#[test]
fn startup_log_warns_when_embedder_and_verifier_are_missing() {
    let mut guard = DaemonGuard::new(temp_root("manual"));

    let init = daemon_cmd(&guard.root, &["init", "--listen", "127.0.0.1:0"])
        .output()
        .expect("run init");
    assert!(init.status.success(), "init failed: {}", String::from_utf8_lossy(&init.stderr));

    let mut child = daemon_cmd(&guard.root, &["serve", "--download", "manual"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn serve");

    let stderr = child.stderr.take().unwrap();
    guard.child = Some(child);

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if tx.send(Ok(line)).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                    break;
                }
            }
        }
    });

    let mut log = String::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "timed out waiting for serving banner:\n{log}");
        match rx.recv_timeout(remaining) {
            Ok(Ok(line)) => {
                log.push_str(&line);
                if line.starts_with("agent-memoryd serving:") {
                    break;
                }
            }
            Ok(Err(e)) => panic!("read stderr failed: {e}\n{log}"),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                panic!("timed out waiting for serving banner:\n{log}");
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("daemon exited before serving:\n{log}");
            }
        }
    }

    guard.stop_gracefully(Duration::from_secs(8));

    assert!(
        log.contains("no embedding model is installed")
            && log.contains("words only")
            && log.contains(agent_memory_embed::GRANITE_R2.model)
            && log.contains("--model-dir"),
        "expected missing embedding model warning in start-up log:\n{log}"
    );
    assert!(
        log.contains("no verifier is installed")
            && log.contains("does not check its answers")
            && log.contains(agent_memory_embed::VERIFIER_V5_MULTILINGUAL.model),
        "expected missing verifier warning in start-up log:\n{log}"
    );
}
