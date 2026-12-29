//! End-to-end integration tests for the v2.1 3-layer integration stack:
//! - Layer 1/3: `agent-memory mcp` zero-dep stdio JSON-RPC 2.0 server against a live daemon
//!   (verifying tool schemas, fenced `<<<MEMORY ... MEMORY>>>` output, and error handling).
//! - Layer 1/2: `agent-memory reconcile` RPC + subconscious background episode distillation
//!   (`Capture` episode -> `curator-worker` -> searchable memories with `0 ms` live write ML).
#![forbid(unsafe_code)]

mod support;

use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use agent_memory_cli::Io;
use agent_memory_server::config_file::FileConfig;
use agent_memory_server::init::{self, InitOptions};
use agent_memory_server::{BackendChoice, Layout, ServeConfig, Settings};
use support::*;

fn run_mcp(env: &agent_memory_cli::Env, lines: &[&str]) -> Vec<String> {
    let joined = format!("{}\n", lines.join("\n"));
    let mut out = Vec::new();
    let mut err = Vec::new();
    let mut inp = joined.as_bytes();
    let code = {
        let mut io = Io {
            out: &mut out,
            err: &mut err,
            input: &mut inp,
        };
        agent_memory_cli::run(env, vec!["mcp".into()], &mut io)
    };
    assert_eq!(code, 0, "mcp stderr: {}", String::from_utf8_lossy(&err));
    String::from_utf8(out).unwrap().lines().map(str::to_string).collect()
}

#[test]
fn mcp_stdio_round_trips_remember_recall_context_about_and_fencing() {
    let w = World::new();
    let init_out = w.init_agent("copilot");
    assert_eq!(init_out.code, 0, "{}", init_out.all());

    let responses = run_mcp(
        &w.env,
        &[
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"e2e","version":"1"}}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"memory_remember","arguments":{"text":"payroll-engine runs on port 9443","kind":"fact","about":["payroll-engine"]}}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"memory_context","arguments":{"brief":true,"max_tokens":512}}}"#,
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"memory_reconcile","arguments":{"text":"note without curator"}}}"#,
        ],
    );
    assert_eq!(responses.len(), 5, "responses: {responses:#?}");
    assert!(responses[0].contains("agent-memory") && responses[0].contains("YOUR MEMORY"));
    assert!(responses[1].contains("memory_recall") && responses[1].contains("memory_reconcile"));
    assert!(
        responses[2].contains(r#""isError":false"#) && responses[2].contains("m-"),
        "{}",
        responses[2]
    );
    assert!(responses[3].contains(r#""isError":false"#), "{}", responses[3]);
    assert!(
        responses[4].contains(r#""isError":true"#) && responses[4].contains("no memory curator"),
        "expected clear unsupported message when curator off: {}",
        responses[4]
    );

    // Wait briefly for lexical indexing then recall & about through MCP.
    let mut recalled = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let r = run_mcp(
            &w.env,
            &[
                r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"memory_recall","arguments":{"query":"What port does payroll-engine run on?"}}}"#,
                r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"memory_about","arguments":{"entity":"payroll-engine"}}}"#,
            ],
        );
        if r[0].contains("9443") {
            assert!(r[0].contains(r#""isError":false"#), "{}", r[0]);
            assert!(
                r[0].contains("<<<MEMORY") && r[0].contains("MEMORY>>>"),
                "missing fence I-13: {}",
                r[0]
            );
            assert!(r[1].contains(r#""isError":false"#), "{}", r[1]);
            recalled = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(recalled, "MCP memory_recall did not return stored memory within 5s");
}

#[test]
fn mcp_stdio_deletes_for_good_in_two_calls() {
    let w = World::new();
    assert_eq!(w.init_agent("copilot").code, 0);
    let saved = w.cli(&["remember", "Livia goes to Hill School."]).written_ref();
    for args in [&["mcp"][..], &["mcp", "--format", "json"]] {
        let forget = |more: &str| {
            let call = format!(r#""name":"memory_forget","arguments":{{"refs":["{saved}"],"purge":true{more}}}"#);
            let line = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{{call}}}}}"#);
            let out = run_cli_with_input(&w.env, args, &format!("{line}\n")).out;
            let v: serde_json::Value = serde_json::from_str(&out).unwrap();
            let text = v["result"]["content"][0]["text"].as_str().unwrap().to_string();
            (text, v["result"]["isError"].as_bool().unwrap())
        };
        let (shown, is_err) = forget("");
        assert!(!is_err && shown.starts_with("NOTHING IS DELETED YET"), "{shown}");
        assert!(shown.contains(&format!("- {saved}: Livia goes to Hill School.\n")), "{shown}");
        let (text, is_err) = forget(r#","confirm":"yes""#);
        assert!(is_err && text.starts_with("NOTHING WAS DELETED"), "{text}");
        if args.len() > 1 {
            // Another process, as after a restart, takes the code too.
            let code = shown.trim_end().rsplit('"').nth(1).unwrap();
            let (text, is_err) = forget(&format!(r#","confirm":"{code}""#));
            assert!(!is_err && text.starts_with("ok retracted 0 purged 1"), "{text}");
            assert_ne!(w.cli(&["get", &saved]).code, 0);
        }
    }
}

#[test]
fn reconcile_rpc_and_subconscious_episode_distillation_work_through_live_server() {
    let root = temp_root("reconcile-distill");
    let data = root.join("data");
    let sock = root.join("s.sock");
    let layout = Layout::new(&data);

    // Write a tiny deterministic command-curator mock script (no external LLM required).
    let script = root.join("mock_curator.sh");
    std::fs::write(
        &script,
        r#"#!/bin/sh
payload=$(cat)
case "$payload" in
  *"Drain Backup Daemon"*)
    printf '%s\n' '{"actions":[{"action":"upsert_procedure","title":"Drain Backup Daemon","trigger":"Before resizing persistent volume","steps":["Pause scheduled snapshots","Flush open WAL segments"]}]}'
    ;;
  *"9443"*)
    printf '%s\n' '{"actions":[{"action":"add","kind":"fact","text":"billing-api deploy port is now 9443.","about":["billing-api"]}]}'
    ;;
  *)
    printf '%s\n' '{"actions":[]}'
    ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();

    let settings = Settings {
        tls_listen: "127.0.0.1:0".into(),
        socket: Some(sock.to_string_lossy().into_owned()),
    };
    let mut init_opts = InitOptions::new(layout.clone(), settings);
    init_opts.owner_admin_key = true;
    init_opts.config_dir = Some(root.join("config"));
    init::run(init_opts).unwrap();

    let cfg_path = root.join("config.toml");
    std::fs::write(
        &cfg_path,
        format!(
            "[curator]\nmode = \"command\"\ncommand = [\"{}\"]\nauto_curate_writes = false\n",
            script.display()
        ),
    )
    .unwrap();
    let file = FileConfig::load(&cfg_path, true).unwrap();

    let mut scfg = ServeConfig::new(layout.clone());
    scfg.backend = BackendChoice::Memory;
    scfg.unix_socket = Some(Some(sock.clone()));
    scfg.tls_listen = Some(None);
    scfg.rate_limits = Some(None);
    scfg.file = file;
    let running = agent_memory_server::start(scfg).unwrap();

    let repo = root.join("repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let mut env = agent_memory_cli::Env::isolated(&root, repo);
    env.default_socket = sock.clone();
    env.config_dir = root.join("config");

    let run_cli = |args: &[&str]| -> Out {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut stdin: &[u8] = b"";
        let code = {
            let mut io = Io {
                out: &mut out,
                err: &mut err,
                input: &mut stdin,
            };
            agent_memory_cli::run(&env, args.iter().map(|s| s.to_string()).collect(), &mut io)
        };
        Out {
            code,
            out: String::from_utf8_lossy(&out).into_owned(),
            err: String::from_utf8_lossy(&err).into_owned(),
        }
    };

    let init_res = run_cli(&["init", "copilot", "--no-wait"]);
    assert_eq!(init_res.code, 0, "{}", init_res.all());

    // 1. Conscious `agent-memory reconcile` CLI verb -> stores procedural playbook!
    let rec_cli = run_cli(&["reconcile", "Runbook for Drain Backup Daemon: pause snapshots then flush WAL."]);
    assert_eq!(rec_cli.code, 0, "{}", rec_cli.all());
    assert!(rec_cli.out.contains("procedures=1"), "{}", rec_cli.all());

    // 2. Subconscious `Capture` episode -> `curator-worker` automatically distills into memory!
    let cap = run_cli(&[
        "capture",
        "--input-json",
        r#"{"events":[{"episode":{"messages":[{"role":"user","text":"Switch billing-api port to 9443."},{"role":"assistant","text":"Done, billing-api now listens on 9443."}]}}]}"#,
    ]);
    assert_eq!(cap.code, 0, "{}", cap.all());

    let mut found_proc = false;
    let mut found_distilled = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && (!found_proc || !found_distilled) {
        if !found_proc {
            let r = run_cli(&["recall", "Drain Backup Daemon"]);
            if r.code == 0 && r.out.contains("Flush open WAL segments") {
                found_proc = true;
            }
        }
        if !found_distilled {
            let r = run_cli(&["recall", "billing-api deploy port"]);
            if r.code == 0 && r.out.contains("9443") {
                found_distilled = true;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(found_proc, "reconcile procedural playbook not recalled");
    assert!(
        found_distilled,
        "captured episode was not subconsciously distilled by curator-worker"
    );

    running.shutdown();
    let _ = std::fs::remove_dir_all(&root);
}
