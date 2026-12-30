//! One-shot `agent-memoryd <op>` (SC-5, server and CLI §6.2): an operation forwarded to the running
//! server as the owner admin key, a clear error and a non-zero exit when no server runs, and a usage
//! error for a word that is no operation.
#![forbid(unsafe_code)]

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;

use agent_memory_cli::{Env, Io};
use support::*;

fn forward(env: &Env, args: &[&str]) -> Out {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut stdin: &[u8] = b"";
    let code = {
        let mut io = Io {
            out: &mut out,
            err: &mut err,
            input: &mut stdin,
        };
        agent_memory_server::oneshot::forward(env, args.iter().map(|a| a.to_string()).collect(), &mut io)
    };
    Out {
        code,
        out: String::from_utf8_lossy(&out).into_owned(),
        err: String::from_utf8_lossy(&err).into_owned(),
    }
}

#[test]
fn a_write_and_a_read_are_forwarded_as_the_owner_admin_key() {
    let w = World::new();
    let agent = w.init_agent("backend").out;
    let agent_id = agent
        .split_whitespace()
        .find(|t| t.starts_with("agt_"))
        .map(|t| t.trim_matches(|c| c == '(' || c == ')').to_string());
    let agent_id = agent_id.unwrap_or_else(|| "backend".into());

    // The write: the admin key acts for the agent it names.
    let out = forward(
        &w.env,
        &[
            "remember",
            "--agent",
            &agent_id,
            "Billing tests fail on macOS because of the rounding mode",
        ],
    );
    assert_eq!(out.code, 0, "{}", out.all());
    let r = out.written_ref();
    // The read, by the forwarded path and by the agent's own CLI: one store.
    let out = forward(&w.env, &["get", "--agent", &agent_id, &r]);
    assert_eq!(out.code, 0, "{}", out.all());
    assert!(out.out.contains("rounding mode"), "{}", out.all());
    assert!(w.cli(&["get", &r]).out.contains("rounding mode"));
    // An admin operation, and a two-word one.
    let out = forward(&w.env, &["agent", "list"]);
    assert_eq!(out.code, 0, "{}", out.all());
    assert!(out.out.contains("agt_"), "{}", out.all());
    // JSON output as the light CLI prints it.
    let out = forward(&w.env, &["agent", "list", "--json"]);
    assert_eq!(out.code, 0, "{}", out.all());
    assert!(out.out.starts_with("{\"ok\":true"), "{}", out.all());
    // `--help` is answered without a server.
    let out = forward(&w.env, &["remember", "--help"]);
    assert_eq!(out.code, 0);
    assert!(out.out.contains("Use when:"), "{}", out.out);
}

#[test]
fn a_command_of_the_light_cli_that_is_no_operation_is_a_usage_error() {
    let w = World::new();
    for args in [&["frobnicate"][..], &["whoami"], &["login"]] {
        let out = forward(&w.env, args);
        assert_eq!(out.code, 2, "{args:?}: {}", out.all());
        assert!(out.err.contains("unknown command"), "{}", out.all());
    }
}

// ---- the binary, with no server --------------------------------------------------------------

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn daemon_binary() -> PathBuf {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let status = Command::new(cargo)
        .args(["build", "-p", "agent-memoryd"])
        .current_dir(workspace_root())
        .status()
        .expect("cargo build");
    assert!(status.success());
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_root().join("target"));
    target.join("debug/agent-memoryd")
}

#[test]
fn with_no_server_running_the_binary_says_so_and_exits_non_zero() {
    let root = temp_root("oneshot");
    for d in ["config", "state", "run"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    std::fs::set_permissions(root.join("run"), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let bin = daemon_binary();
    let run = |args: &[&str]| {
        let out = Command::new(&bin)
            .args(args)
            .current_dir(&root)
            .env_clear()
            .env("HOME", &root)
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("XDG_STATE_HOME", root.join("state"))
            .env("XDG_RUNTIME_DIR", root.join("run"))
            .env("AGENT_MEMORY_DATA_ROOT", root.join("data"))
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let (code, _, err) = run(&["init", "--listen", "127.0.0.1:0"]);
    assert_eq!(code, 0, "{err}");
    // Reads and writes alike: an error naming the server, nothing started, nothing spooled.
    for args in [&["agent", "list"][..], &["remember", "--agent", "backend", "x"], &["status"]] {
        let (code, out, err) = run(args);
        assert_eq!(code, 1, "{args:?}: {out}{err}");
        assert!(err.contains("offline") && err.contains("agent-memoryd serve"), "{args:?}: {err}");
    }
    assert!(
        !root.join("state/agent-memory/spool").exists()
            || std::fs::read_dir(root.join("state/agent-memory/spool")).unwrap().next().is_none()
    );
    // An unknown operation: a usage error, before any connection.
    let (code, _, err) = run(&["frobnicate"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("unknown command") && err.contains("--help"), "{err}");
    // No server was started by any of it.
    assert!(!root.join("run/agent-memory/agent-memoryd.sock").exists());
    let _ = std::fs::remove_dir_all(&root);
}
