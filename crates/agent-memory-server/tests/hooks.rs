//! P1b B4 end to end: the light CLI forwards harness hook payloads to a live server (Unix socket
//! and TLS), the server's adapters turn them into captures, and what is stored has the trust and
//! source a hook is allowed (S10 hook capture trust, A1b-1's hook factor, I-15's standing half).
#![forbid(unsafe_code)]

mod support;

use agent_memory_core::model::enums::Trust;
use agent_memory_core::storage::*;
use support::*;

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/hooks");

fn golden(path: &str) -> String {
    std::fs::read_to_string(format!("{GOLDEN}/{path}")).unwrap()
}

fn agent_id(w: &World, handle: &str) -> String {
    let file = w.repo.join(format!(".agents/agent-memory/{handle}/agent-memory.json"));
    agent_memory_cli::identity::parse(&std::fs::read_to_string(file).unwrap(), handle)
        .unwrap()
        .agent_id
}

fn memories(w: &World, agent: &str) -> Vec<(Memory, Vec<SignalWrite>)> {
    let store = w.running().gateway.engine.store(agent).unwrap().expect("the agent's store");
    let mut filter = MemoryFilter::current(i64::MAX / 2);
    filter.at = TimeSel::Any;
    let mut q = MemoryQuery::new(filter);
    q.limit = 500;
    q.graph_min_stage = agent_memory_core::model::enums::Stage::Received;
    let read = store.read().unwrap();
    read.query(&q)
        .unwrap()
        .items
        .into_iter()
        .map(|m| {
            let s = read.signals_in(&[m.rid]).unwrap();
            (m, s)
        })
        .collect()
}

fn hook(_w: &World, env: &agent_memory_cli::Env, harness: &str, payload: &str) -> Out {
    run_cli_with_input(env, &["capture", "--hook", harness], payload)
}

#[test]
fn a_failing_test_command_becomes_a_hook_outcome_at_agent_trust() {
    let w = World::new();
    w.init_agent("billing");
    let id = agent_id(&w, "billing");
    let out = hook(&w, &w.env, "claude-code", &golden("claude-code-1/post_tool_use_failure_test.json"));
    assert_eq!(out.code, 0, "{}", out.all());
    assert!(out.out.starts_with("ok m-"), "{:?}", out.out);
    let all = memories(&w, &id);
    assert_eq!(all.len(), 1);
    let (m, s) = &all[0];
    assert_eq!(m.trust, Trust::Agent);
    assert_eq!(m.text, "`cargo test -p billing` failed with exit status 101");
    assert_eq!(m.session.as_deref(), Some("sess-41"), "the harness session carries over");
    // F1 (AM-ADR-95): a hook records the outcome as an event; how much it mattered is the agent's
    // call, so it writes no outcome signal.
    assert!(
        s.iter().all(|x| x.channel != "outcome" && x.channel != "stakes"),
        "a hook outcome carries no signal: {s:?}"
    );
    assert!(m.tags.iter().any(|t| t == "outcome:failure"), "{:?}", m.tags);
    // The same text over --format json is the envelope of interfaces §3.2.
    let json = run_cli_with_input(
        &w.env,
        &["capture", "--hook", "claude-code", "--format", "json"],
        &golden("claude-code-1/post_tool_use_test_pass.json"),
    );
    assert!(json.out.starts_with("{\"ok\":true,\"data\":"), "{}", json.all());
}

#[test]
fn commands_that_are_not_tests_and_other_tools_capture_nothing_and_succeed() {
    let w = World::new();
    w.init_agent("billing");
    let id = agent_id(&w, "billing");
    for f in ["post_tool_use_not_a_test", "post_tool_use_non_bash"] {
        let out = hook(&w, &w.env, "claude-code", &golden(&format!("claude-code-1/{f}.json")));
        assert_eq!(out.code, 0, "{}", out.all());
        assert!(out.out.contains("nothing to capture"), "{}", out.out);
    }
    assert!(memories(&w, &id).is_empty());
}

#[test]
fn unknown_payloads_are_refused_and_store_nothing() {
    let w = World::new();
    w.init_agent("billing");
    let id = agent_id(&w, "billing");
    let out = hook(&w, &w.env, "claude-code", &golden("claude-code-1/unknown_event.json"));
    assert_eq!(out.code, 1, "{}", out.all());
    assert!(out.err.contains("invalid_input") && out.err.contains("PreToolUse"), "{}", out.err);
    let out = hook(&w, &w.env, "claude-code", "this is not json");
    assert_eq!(out.code, 1);
    assert!(out.err.contains("not JSON"), "{}", out.err);
    let out = hook(&w, &w.env, "cursor", "{}");
    assert_eq!(out.code, 1);
    assert!(out.err.contains("no adapter for harness"), "{}", out.err);
    let out = hook(&w, &w.env, "claude-code", "   ");
    assert_eq!(
        out.code,
        1,
        "an empty payload never exits 2, which would block the harness: {}",
        out.all()
    );
    assert!(memories(&w, &id).is_empty());
}

fn stop_payload(w: &World) -> String {
    let t = w.root.join("sess-41.jsonl");
    std::fs::copy(format!("{GOLDEN}/claude-code-1/transcript.jsonl"), &t).unwrap();
    golden("claude-code-1/stop.json").replace("{{TRANSCRIPT}}", &t.to_string_lossy())
}

/// The messages of the agent's first episode as `role source: text` lines (`get` serves no episodes yet).
fn episode_text(w: &World, agent: &str) -> String {
    let store = w.running().gateway.engine.store(agent).unwrap().expect("the agent's store");
    let read = store.read().unwrap();
    let (ep, messages) = read.episode(EpisodeRid(1)).unwrap().expect("an episode");
    assert_eq!(
        ep.min_trust,
        Trust::External,
        "the tool result keeps the episode at the lowest trust"
    );
    messages
        .iter()
        .map(|m| format!("{} {:?}: {}\n", m.role, m.source, m.text))
        .collect()
}

#[test]
fn a_stop_hook_over_the_unix_socket_is_read_by_the_server_itself() {
    let w = World::new();
    w.init_agent("billing");
    let out = hook(&w, &w.env, "claude-code", &stop_payload(&w));
    assert_eq!(out.code, 0, "{}", out.all());
    let r = out.out.split_whitespace().nth(1).unwrap_or_default().to_string();
    assert!(r.starts_with("e-"), "an episode ref: {:?}", out.out);
    let text = episode_text(&w, &agent_id(&w, "billing"));
    assert!(text.contains("assistant Agent: I will run"), "{text}");
    assert!(text.contains("tool External: test billing"), "{text}");
    assert!(text.contains("Run the billing tests and tell me what fails."), "{text}");
    assert!(text.contains("One test fails: billing::rounding::half_even."), "{text}");
    assert!(!text.contains("a sub-agent aside") && !text.contains("system-reminder"), "{text}");
}

#[test]
fn a_stop_hook_over_tls_sends_the_file_on_request() {
    let w = World::new();
    w.init_agent("billing");
    let env = w.tls_env(&w.repo);
    let out = hook(&w, &env, "claude-code", &stop_payload(&w));
    assert_eq!(out.code, 0, "{}", out.all());
    let r = out.out.split_whitespace().nth(1).unwrap_or_default().to_string();
    assert!(r.starts_with("e-"), "{:?}", out.out);
    assert!(episode_text(&w, &agent_id(&w, "billing")).contains("One test fails"));
}

#[test]
fn a_transcript_the_client_will_not_send_is_a_clear_failure() {
    let w = World::new();
    w.init_agent("billing");
    let env = w.tls_env(&w.repo);
    let payload = golden("claude-code-1/stop.json").replace("{{TRANSCRIPT}}", "/etc/passwd");
    let out = hook(&w, &env, "claude-code", &payload);
    assert_eq!(out.code, 1, "{}", out.all());
    assert!(out.err.contains(".jsonl"), "{}", out.err);
}

#[test]
fn a_codex_turn_is_captured_from_the_argument() {
    let w = World::new();
    w.init_agent("billing");
    let payload = golden("codex-1/agent_turn_complete.json");
    let out = run_cli(&w.env, &["capture", "--hook", "codex", &payload]);
    assert_eq!(out.code, 0, "{}", out.all());
    assert!(out.out.contains("ok e-"), "{}", out.out);
    let bad = run_cli(&w.env, &["capture", "--hook", "codex", &golden("codex-1/unknown_type.json")]);
    assert_eq!(bad.code, 1);
    assert!(bad.err.contains("approval-requested"), "{}", bad.err);
}

#[test]
fn the_hook_path_cannot_raise_trust_or_forge_a_host_source() {
    let w = World::new();
    w.init_agent("billing");
    let id = agent_id(&w, "billing");
    // The agent's own capture of an outcome event names `ci`: the event is stored at agent trust
    // and, as every outcome on an agent connection (F1, AM-ADR-95), it writes no signal at all, so
    // no `ci` signal can be forged.
    let event = r#"{"events":[{"outcome":{"source_kind":"ci","outcome":"failure","summary":"CI failed on the main branch today"}}]}"#;
    let out = run_cli(&w.env, &["capture", "--input-json", event]);
    assert_eq!(out.code, 0, "{}", out.all());
    let all = memories(&w, &id);
    assert_eq!(all[0].0.trust, Trust::Agent);
    assert!(all[0].1.iter().all(|s| s.channel != "outcome"), "{:?}", all[0].1);
    // Claiming a higher trust is refused outright, hook or not.
    let out = run_cli(&w.env, &["capture", "--content-trust", "system", "--input-json", event]);
    assert_eq!(out.code, 1, "{}", out.all());
    assert!(out.err.contains("forbidden"), "{}", out.err);
    assert_eq!(memories(&w, &id).len(), 1);
}

#[test]
fn an_offline_server_fails_the_hook_without_blocking_the_harness() {
    let mut w = World::new();
    w.init_agent("billing");
    w.stop();
    let out = hook(&w, &w.env, "claude-code", &golden("claude-code-1/post_tool_use_failure_test.json"));
    assert_eq!(out.code, 1, "{}", out.all());
    assert!(out.err.contains("offline"), "{}", out.err);
}

/// I-15's standing half at the server: reading changes no stored write operation.
#[test]
fn recall_after_a_hook_capture_finds_it_and_adds_no_writes() {
    let w = World::new();
    w.init_agent("billing");
    let id = agent_id(&w, "billing");
    assert_eq!(
        hook(&w, &w.env, "claude-code", &golden("claude-code-1/post_tool_use_failure_test.json")).code,
        0
    );
    let before = memories(&w, &id).len();
    let found = w.cli(&["recall", "cargo test billing failed"]);
    assert_eq!(found.code, 0, "{}", found.all());
    assert!(found.out.contains("exit status 101"), "{}", found.out);
    assert_eq!(memories(&w, &id).len(), before);
}

/// F14: a hook capture answered through the server's layer keeps the engine's response metadata
/// (the `revision` of its write, a dry run's status), which the layer used to drop.
#[test]
fn a_hook_reply_keeps_the_engines_meta() {
    use agent_memory_core::Caller;
    use agent_memory_proto::v1::{CaptureInput, HookPayload, RequestMeta, ResponseStatus};
    use agent_memory_server::gateway::{ConnInfo, Credential, Payload};
    let w = World::new();
    w.init_agent("billing");
    let id = agent_id(&w, "billing");
    let payload = golden("claude-code-1/post_tool_use_failure_test.json");
    let call = |dry_run: bool| {
        let meta = RequestMeta {
            agent: id.clone(),
            dry_run,
            ..Default::default()
        };
        let input = CaptureInput {
            events: vec![],
            hook: Some(HookPayload {
                harness: "claude-code".into(),
                format: String::new(),
                payload: payload.clone(),
                file_path: None,
                file: None,
            }),
        };
        let req = request(meta, &input);
        let cred = Credential::Trusted(Caller::agent(&id, "dev_hook"));
        let reply = w
            .running()
            .gateway
            .call(&ConnInfo::in_process(), &cred, &method("Capture"), Payload::Binary(&req));
        assert!(reply.ok(), "{:?}", reply.raw().error);
        reply.raw().meta.expect("meta")
    };
    let dry = call(true);
    assert_eq!(dry.status, ResponseStatus::DryRun as i32, "a dry run's status survives");
    assert!(memories(&w, &id).is_empty(), "a dry run stores nothing");
    let real = call(false);
    assert!(real.revision > 0, "the write's revision survives: {real:?}");
    assert_eq!(memories(&w, &id).len(), 1);
}
