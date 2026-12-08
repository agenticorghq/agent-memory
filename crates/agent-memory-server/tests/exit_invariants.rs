//! A1a-7 (P1a A13): the interface invariants I-7 to I-10 over the real wire, the SQLite backend,
//! the light CLI as an agent with an injected host token, and as the owner.
//!
//! * I-7 roles: an agent credential cannot call an admin operation, cannot name another agent,
//!   cannot raise its content's trust; an admin acting as the agent is held to the agent's role.
//! * I-8 version: an unsupported protocol major is `version_unsupported`; a store newer than the
//!   build is refused and the file is not written.
//! * I-9 `about`: personal memories are visible to their agent only; `as_of` returns the facts
//!   valid then.
//! * I-10 rendering: identical state gives a byte-identical `context` pinned text and etag in every
//!   session; the typed rules equal the RULES block of the text; `render: none` and `render: text`
//!   carry the same selection.
#![forbid(unsafe_code)]

mod support;

use std::time::Duration;

use agent_memory_cli::Env;
use agent_memory_server::BackendChoice;
use serde_json::Value;
use support::*;

fn world() -> World {
    World::start(Opts {
        backend: BackendChoice::Sqlite,
        ..Opts::default()
    })
}

fn json(out: &Out) -> Value {
    serde_json::from_str(out.out.trim()).unwrap_or_else(|e| panic!("{e}: {} / {}", out.out, out.err))
}

/// A sandbox environment: no identity, no key, only the server and a host token.
fn sandbox(w: &World, agent: &str, label: &str) -> Env {
    let issued = w.cli(&["token", "issue", agent, "--ttl-s", "600", "--label", label]);
    assert_eq!(issued.code, 0, "{}", issued.all());
    let token = issued.out.lines().find(|l| l.starts_with("amt_")).unwrap().to_string();
    let root = temp_root(label);
    let mut e = Env::isolated(&root, repo_dir(&root, "work"));
    e.set("AGENT_MEMORY_SERVER", &format!("unix:{}", w.sock.display()));
    e.set("AGENT_MEMORY_TOKEN", &token);
    e
}

fn create(w: &World, id: &str) {
    let out = w.cli(&[
        "agent",
        "create",
        id,
        "--agent-id",
        id,
        "--handle",
        &id.replace("agt_", "").replace('_', "-"),
    ]);
    assert_eq!(out.code, 0, "{}", out.all());
}

#[test]
fn i7_roles_over_the_wire() {
    let w = world();
    create(&w, "agt_a");
    create(&w, "agt_b");
    let a = sandbox(&w, "agt_a", "i7a");
    // An agent credential cannot call any admin operation.
    for args in [
        vec![
            "rule",
            "add",
            "Never deploy on fridays",
            "--rule.polarity",
            "forbid",
            "--rule.target",
            "Friday_Deploy",
        ],
        vec!["agent", "list"],
        vec!["token", "issue", "agt_a", "--ttl-s", "60"],
        vec!["admin", "key", "list"],
    ] {
        let out = run_cli(&a, &args);
        assert_eq!(out.code, 1, "{args:?}: {}", out.all());
        assert!(
            out.err.contains("forbidden") || out.err.contains("permission_denied") || out.err.contains("unauthenticated"),
            "{args:?}: {}",
            out.err
        );
    }
    // It cannot name another agent: not_found, never forbidden, from the server.
    let other = run_cli(&a, &["--agent", "agt_b", "recall", "anything"]);
    assert_eq!(other.code, 1);
    assert!(other.err.contains("not_found"), "{}", other.err);
    // It cannot raise its content's trust.
    let trust = run_cli(&a, &["remember", "raising my own trust", "--content-trust", "system"]);
    assert_eq!(trust.code, 1, "{}", trust.all());
    // An admin with act_as = agent is held to the agent's role: an admin operation is forbidden.
    let acting = w.cli(&["--agent", "agt_a", "--act-as", "agent", "agent", "list"]);
    assert_eq!(acting.code, 1, "{}", acting.all());
    assert!(acting.err.contains("forbidden"), "{}", acting.err);
}

#[test]
fn i8_an_unsupported_major_and_a_newer_store_are_refused() {
    let mut w = world();
    create(&w, "agt_a");
    let a = sandbox(&w, "agt_a", "i8a");
    assert_eq!(run_cli(&a, &["remember", "a memory before the store is made newer"]).code, 0);
    // An unsupported protocol major: the hello is refused.
    let mut raw = Raw::connect(&w.sock);
    let mut bytes = preface();
    bytes.extend(frame_with_protocol(99));
    raw.send(&bytes);
    let f = raw.recv(Duration::from_secs(5)).expect("an answer");
    let text = format!("{f:?}");
    assert!(
        text.contains("VersionUnsupported") || text.contains("version_unsupported"),
        "{text}"
    );
    // A store newer than the build: stop the server, mark the file with a newer schema version.
    w.stop();
    let store = std::fs::read_dir(w.layout.root.join("agents"))
        .unwrap()
        .flatten()
        .flat_map(|d| std::fs::read_dir(d.path()).unwrap().flatten())
        .map(|f| f.path())
        .find(|p| p.extension().is_some_and(|e| e == "db"))
        .expect("the agent's store file");
    let status = std::process::Command::new("python3")
        .args([
            "-I",
            "-c",
            "import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); c.execute('PRAGMA user_version=9999'); c.commit()",
        ])
        .arg(&store)
        .status()
        .expect("python3");
    assert!(status.success());
    let before = std::fs::read(&store).unwrap();
    w.restart();
    let refused = run_cli(&a, &["recall", "anything"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(
        refused.err.contains("version_unsupported") || refused.err.contains("newer than"),
        "{}",
        refused.err
    );
    w.stop();
    assert_eq!(std::fs::read(&store).unwrap(), before, "a refused store is not written");
}

fn frame_with_protocol(major: u32) -> Vec<u8> {
    use agent_memory_proto::frame;
    use agent_memory_proto::v1;
    use agent_memory_proto::v1::frame::Body;
    frame::encode(
        0,
        Body::Hello(v1::Hello {
            input: Some(v1::HelloInput {
                client: "test".into(),
                protocol: vec![major],
            }),
            auth: None,
        }),
    )
}

#[test]
fn i9_personal_memories_and_as_of() {
    let w = world();
    create(&w, "agt_a");
    create(&w, "agt_b");
    let a = sandbox(&w, "agt_a", "i9a");
    let b = sandbox(&w, "agt_b", "i9b");
    assert_eq!(
        run_cli(
            &a,
            &[
                "remember",
                "Priya prefers pairing on Fridays for the importer",
                "--personal",
                "--about",
                "Priya"
            ]
        )
        .code,
        0
    );
    assert_eq!(
        run_cli(
            &a,
            &[
                "remember",
                "Ana owns the exporter",
                "--about",
                "Ana",
                "--valid-from",
                "2026-01-01T00:00:00Z",
                "--valid-to",
                "2026-02-01T00:00:00Z"
            ]
        )
        .code,
        0
    );
    // The agent sees its personal memory; another agent never does.
    // (Priya is an entity once the link stage ran: ask until the server's pipeline got there.)
    let mut mine = run_cli(&a, &["about", "Priya", "--format", "json"]);
    for _ in 0..100 {
        if mine.out.contains("pairing") {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        mine = run_cli(&a, &["about", "Priya", "--format", "json"]);
    }
    assert!(mine.out.contains("pairing"), "{}", mine.all());
    let theirs = run_cli(&b, &["about", "Priya", "--format", "json"]);
    assert!(!theirs.out.contains("pairing"), "{}", theirs.out);
    // as_of: valid in January, not after.
    let then = run_cli(&a, &["list", "--as-of", "2026-01-15T00:00:00Z", "--format", "json"]);
    assert!(then.out.contains("exporter"), "{}", then.all());
    let now = run_cli(&a, &["list", "--as-of", "2026-03-15T00:00:00Z", "--format", "json"]);
    assert!(!now.out.contains("exporter"), "{}", now.out);
}

#[test]
fn i10_context_is_byte_identical_and_the_typed_rules_match_the_text() {
    let w = world();
    create(&w, "agt_a");
    assert_eq!(
        w.cli(&[
            "rule",
            "add",
            "Never deploy on fridays",
            "--agent",
            "agt_a",
            "--rule.polarity",
            "forbid",
            "--rule.target",
            "Friday_Deploy",
            "--rule.scope",
            "always"
        ])
        .code,
        0
    );
    let a = sandbox(&w, "agt_a", "i10a");
    assert_eq!(run_cli(&a, &["remember", "Deploys on fridays caused the March outage"]).code, 0);
    let first = json(&run_cli(&a, &["context", "--session", "s-one", "--format", "json"]));
    let second = json(&run_cli(&a, &["context", "--session", "s-two", "--format", "json"]));
    let (p1, p2) = (&first["data"]["pinned"], &second["data"]["pinned"]);
    assert!(
        p1["etag"].is_string() && p1["text"].as_str().is_some_and(|t| t.contains("fridays")),
        "{first}"
    );
    assert_eq!(p1["etag"], p2["etag"], "the etag is the same from a session's first call");
    assert_eq!(p1["text"], p2["text"], "the pinned text is byte-identical");
    // The typed rules equal the RULES block: recall in text and as typed data.
    let typed = json(&run_cli(&a, &["recall", "Friday_Deploy outage", "--format", "json"]));
    let text = run_cli(&a, &["recall", "Friday_Deploy outage"]);
    let rules = typed["data"]["rules"].as_array().expect("typed rules");
    assert!(!rules.is_empty(), "{typed}");
    assert!(text.out.contains("RULES"), "{}", text.out);
    for r in rules {
        let rule_text = r["text"].as_str().unwrap_or_default();
        assert!(text.out.contains(rule_text), "the RULES block lacks {rule_text:?}: {}", text.out);
    }
    // The text and the typed data carry one selection: the same memories, in the same order.
    let refs: Vec<&str> = typed["data"]["memories"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["ref"].as_str())
        .collect();
    let mut at = 0;
    for r in refs {
        let pos = text.out[at..]
            .find(r)
            .unwrap_or_else(|| panic!("{r} missing or out of order in {}", text.out));
        at += pos;
    }
}
