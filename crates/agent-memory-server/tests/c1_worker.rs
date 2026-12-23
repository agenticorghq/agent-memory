//! P2 C1: `[worker] extractor = "command"` runs the built-in worker in the server: a captured
//! episode becomes an extraction job, the configured program answers it, and the validated
//! memories land in the agent's store (ingestion §7.1).
#![forbid(unsafe_code)]
#![cfg(unix)]

mod support;

use std::path::Path;
use std::time::{Duration, Instant};

use agent_memory_core::model::memory::{Memory, Origin};
use agent_memory_core::proto::v1::*;
use agent_memory_core::{Caller, Engine};
use agent_memory_server::config_file::FileConfig;
use agent_memory_server::init::{self, InitOptions};
use agent_memory_server::{BackendChoice, Layout, Running, ServeConfig, Settings};
use prost::Message;
use support::temp_root;

const PAYLOAD: &str = r#"{"entities": [{"name": "Auth_Service", "kind": "service", "match": null, "aliases": []}], "memories": [{"text": "Auth_Service signs JWTs with EdDSA.", "kind": "fact", "about": ["Auth_Service"], "subject": null, "predicate": null, "object": null, "confidence": 0.9, "valid_from": null, "valid_to": null, "time_bounded": false, "stack": null, "evidence": [0], "supersedes": []}], "rule_proposals": [], "feedback": [], "opinion_updates": [], "watchpoints": []}"#;

fn init_at(root: &Path) -> Layout {
    std::fs::create_dir_all(root).unwrap();
    let layout = Layout::new(root.join("data"));
    let settings = Settings {
        tls_listen: "127.0.0.1:0".into(),
        socket: Some(root.join("run/s.sock").to_string_lossy().into_owned()),
    };
    let mut o = InitOptions::new(layout.clone(), settings);
    o.owner_admin_key = true;
    o.config_dir = Some(root.join("config"));
    init::run(o).expect("init");
    layout
}

fn serve(layout: &Layout, backend: BackendChoice, config: &str) -> Running {
    let mut cfg = ServeConfig::new(layout.clone());
    cfg.backend = backend;
    cfg.file = FileConfig::from_text(config, "config.toml").expect("a valid file");
    agent_memory_server::start(cfg).expect("start")
}

/// Creates the agent and captures a conversation of its.
fn capture(engine: &Engine) {
    let admin = Caller::admin("adm");
    let create = AgentCreateRequest {
        meta: Some(RequestMeta::default()),
        input: Some(AgentCreateInput {
            agent_id: Some("agt".into()),
            display_name: "A".into(),
            ..Default::default()
        }),
    };
    assert!(engine.handle(&admin, "AgentCreate", &create.encode_to_vec()).ok());
    let capture = CaptureRequest {
        meta: Some(RequestMeta {
            agent: "agt".into(),
            session: Some(Session {
                id: "s1".into(),
                ..Default::default()
            }),
            content_trust: Some(Trust::Person as i32),
            ..Default::default()
        }),
        input: Some(CaptureInput {
            events: vec![CaptureEvent {
                at: None,
                event: Some(capture_event::Event::Episode(EpisodeEvent {
                    messages: vec![CapturedMessage {
                        role: "user".into(),
                        text: "We moved Auth_Service to EdDSA signatures today.".into(),
                        ..Default::default()
                    }],
                })),
            }],
            hook: None,
        }),
    };
    let reply = engine.handle(&admin, "Capture", &capture.encode_to_vec());
    assert!(reply.ok(), "{:?}", reply.raw().error);
}

/// What the agent's store holds besides what it was told itself, once there is something.
fn learned(engine: &Engine) -> Vec<Memory> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let store = engine.store("agt").unwrap().unwrap();
        let read = store.read().unwrap();
        let rids = read.export_rids(agent_memory_core::storage::ExportTable::Memory, 0, 100).unwrap();
        let rids: Vec<_> = rids.into_iter().map(agent_memory_core::storage::MemRid).collect();
        let found = read.memories(&rids).unwrap();
        if !found.is_empty() || Instant::now() > deadline {
            return found;
        }
        drop(read);
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn the_command_worker_extracts_captured_episodes() {
    let root = temp_root("c1w");
    let layout = init_at(&root);
    let payload = root.join("payload.json");
    std::fs::write(&payload, PAYLOAD).unwrap();
    let config = format!(
        "[worker]\nextractor = \"command\"\ncommand = [\"/bin/sh\", \"-c\", \"cat >/dev/null; cat {}\"]\ntimeout_s = 30\n",
        payload.display()
    );
    let r = serve(&layout, BackendChoice::Memory, &config);
    let engine = r.gateway.engine.clone();
    capture(&engine);
    let extracted = learned(&engine);
    assert_eq!(extracted.len(), 1, "the worker extracted the episode");
    assert_eq!(extracted[0].origin, Origin::Extracted);
    assert!(extracted[0].text.contains("EdDSA"));
    r.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_curator_that_is_thinking_does_not_hold_up_a_stop() {
    let root = temp_root("c1s");
    let layout = init_at(&root);
    let script = root.join("curator.sh");
    let answer = r#"{"actions": [{"action": "add", "kind": "fact", "text": "Auth_Service signs with EdDSA."}]}"#;
    // The first time it thinks for longer than anybody wants to wait.
    std::fs::write(
        &script,
        format!(
            "cat >/dev/null\ncd {}\nmkdir asked && exec sleep 30\necho '{answer}'\n",
            root.display()
        ),
    )
    .unwrap();
    let config = format!(
        "[curator]\nmode = \"command\"\ncommand = [\"/bin/sh\", \"{}\"]\n[worker]\nextractor = \"curator\"\n",
        script.display()
    );
    let r = serve(&layout, BackendChoice::Sqlite, &config);
    capture(&r.gateway.engine);
    let deadline = Instant::now() + Duration::from_secs(20);
    while !root.join("asked").exists() {
        assert!(Instant::now() < deadline, "nobody asked the curator");
        std::thread::sleep(Duration::from_millis(20));
    }
    let stop = Instant::now();
    r.shutdown();
    assert!(stop.elapsed() < Duration::from_secs(8), "{:?}", stop.elapsed());

    let r = serve(&layout, BackendChoice::Sqlite, &config);
    let found = learned(&r.gateway.engine);
    assert!(
        found.iter().any(|m| m.text.contains("EdDSA")),
        "the next start learns from it: {found:?}"
    );
    r.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_worker_this_build_cannot_run_is_refused() {
    let file = FileConfig::from_text("[worker]\nextractor = \"http\"\n", "config.toml").unwrap();
    let e = agent_memory_server::extract_worker::plan(&file).unwrap_err();
    assert!(e.contains("command"), "{e}");
    let none = FileConfig::from_text("[worker]\nextractor = \"command\"\n", "config.toml").unwrap();
    assert!(
        agent_memory_server::extract_worker::plan(&none).is_err(),
        "a command extractor needs a command"
    );
}
