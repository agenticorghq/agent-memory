//! Start-up log warnings when the embedding or verifier model is missing.
#![forbid(unsafe_code)]
#![cfg(feature = "embed")]

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn embed_daemon_binary() -> PathBuf {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.args(["build", "-p", "agent-memoryd", "--features", "embed"])
        .current_dir(workspace_root());
    if !cfg!(debug_assertions) {
        cmd.arg("--release");
    }
    let status = cmd.status().expect("cargo build agent-memoryd --features embed");
    assert!(status.success(), "building agent-memoryd --features embed failed");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_root().join("target"));
    let profile = if cfg!(debug_assertions) { "debug" } else { "release" };
    target.join(profile).join("agent-memoryd")
}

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

fn daemon_cmd(bin: &Path, root: &Path) -> Command {
    let mut c = Command::new(bin);
    c.env_clear()
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_RUNTIME_DIR", root.join("run"))
        .env("AGENT_MEMORY_DATA_ROOT", root.join("data"));
    c
}

#[test]
fn startup_log_warns_when_embedder_and_verifier_are_missing() {
    let bin = embed_daemon_binary();
    let root = temp_root("manual");

    let init = daemon_cmd(&bin, &root)
        .args(["init", "--listen", "127.0.0.1:0"])
        .output()
        .expect("run init");
    assert!(init.status.success(), "init failed: {}", String::from_utf8_lossy(&init.stderr));

    let mut child = daemon_cmd(&bin, &root)
        .args(["serve", "--download", "manual"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn serve");

    let mut reader = BufReader::new(child.stderr.take().unwrap());
    let mut log = String::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "timed out waiting for serving banner:\n{log}");
        let mut line = String::new();
        let n = reader.read_line(&mut line).expect("read stderr");
        assert!(n > 0, "daemon exited before serving:\n{log}");
        log.push_str(&line);
        if line.starts_with("agent-memoryd serving:") {
            break;
        }
    }

    let _ = Command::new("kill").args(["-TERM", &child.id().to_string()]).status();
    let stop_deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        assert!(Instant::now() < stop_deadline, "daemon did not stop on SIGTERM");
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_dir_all(&root);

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
