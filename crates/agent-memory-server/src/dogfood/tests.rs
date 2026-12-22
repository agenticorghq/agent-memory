use std::sync::Arc;

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_proto::v1::{
    AgentCreateInput, AgentCreateRequest, FeedbackInput, FeedbackRequest, RecallInput, RecallRequest, RememberInput, RememberRequest,
    RequestMeta, Session, UseVerdict,
};
use prost::Message;
use serde_json::{json, Value};

use super::report::{score, Options};
use super::*;
use crate::gateway::{ConnInfo, Credential, Gateway, Payload, ServerInfo};

fn lines(v: &[Value]) -> String {
    v.iter().map(|l| format!("{l}\n")).collect()
}

const MIN: i64 = 60_000;

#[test]
fn terms_drop_stop_words_short_words_and_numbers() {
    let t = terms("How do we rotate the TLS key? It's 2026, rotate it again!");
    let want: BTreeSet<String> = ["rotate", "tls", "key"].iter().map(|s| s.to_string()).collect();
    assert_eq!(t, want);
}

#[test]
fn the_board_counts_hits_misses_marks_and_learned_after() {
    let log = lines(&[
        // 1: a hit, later marked helpful.
        json!({"at": 0, "op": "recall", "agent": "a", "ok": true, "ms": 10.0, "query": "deploy staging cluster", "refs": ["m-1", "m-2"]}),
        json!({"at": MIN, "op": "feedback", "agent": "a", "ok": true, "verdict": "helpful", "refs": ["m-1"]}),
        // 2: marked not relevant.
        json!({"at": 2 * MIN, "op": "recall", "agent": "a", "ok": true, "ms": 20.0, "query": "rounding mode invoices", "refs": ["m-3"]}),
        json!({"at": 3 * MIN, "op": "feedback", "agent": "a", "ok": true, "verdict": "irrelevant", "refs": ["m-3"], "query": "rounding mode invoices"}),
        // 3: empty.
        json!({"at": 4 * MIN, "op": "recall", "agent": "a", "ok": true, "ms": 30.0, "query": "postgres vacuum schedule", "refs": []}),
        // 4: returned something, then the agent learned the answer elsewhere.
        json!({"at": 5 * MIN, "op": "recall", "agent": "a", "ok": true, "ms": 40.0, "query": "release branch naming convention", "refs": ["m-4"]}),
        json!({"at": 9 * MIN, "op": "remember", "agent": "a", "ok": true, "text": "Release branch naming convention is release/YYYY.MM", "refs": ["m-5"]}),
        // A mark an hour and more later counts for nothing.
        json!({"at": 200 * MIN, "op": "feedback", "agent": "a", "ok": true, "verdict": "irrelevant", "refs": ["m-2"]}),
        // Another agent's feedback on the same ref does not touch agent a's recall.
        json!({"at": 201 * MIN, "op": "feedback", "agent": "b", "ok": true, "verdict": "irrelevant", "refs": ["m-4"]}),
        // A failed call.
        json!({"at": 202 * MIN, "op": "recall", "agent": "a", "ok": false, "ms": 1.0, "query": "x"}),
        Value::String("garbage".into()),
    ]) + "not json\n";
    let b = score(&log, &Options::default()).json();
    assert_eq!(b["recalls"], 4);
    assert_eq!(b["hits"], 1);
    assert_eq!(b["helpful"], 1);
    assert_eq!(b["not_relevant"], 1);
    assert_eq!(b["empty"], 1);
    assert_eq!(b["learned_after"], 1);
    assert_eq!(b["misses"], 2);
    assert_eq!(b["errors"], 1);
    assert_eq!(b["skipped_lines"], 2);
    assert_eq!(b["latency_ms"]["p50"], 20.0);
    // `--agent` and `--days` filter before scoring.
    let only_b = score(
        &log,
        &Options {
            agent: Some("b".into()),
            ..Default::default()
        },
    )
    .json();
    assert_eq!(only_b["recalls"], 0);
    let late = score(
        &log,
        &Options {
            since: Some(4 * MIN),
            ..Default::default()
        },
    )
    .json();
    assert_eq!(late["recalls"], 2);
}

#[test]
fn reasks_are_repeats_across_sessions_and_replay_checks_them() {
    let log = lines(&[
        json!({"at": 0, "op": "prompt", "agent": "a", "session": "s1", "text": "how do we rotate the server TLS certificate pins", "turn": 0, "ref": "m-1"}),
        // The same session repeating itself is not a re-ask.
        json!({"at": MIN, "op": "prompt", "agent": "a", "session": "s1", "text": "rotate the server TLS certificate pins please", "turn": 1, "ref": "m-2"}),
        json!({"at": 2 * MIN, "op": "prompt", "agent": "a", "session": "s2", "text": "write a haiku about autumn leaves", "turn": 2, "ref": "m-3"}),
        // A re-ask whose recall found the earlier prompt...
        json!({"at": 3 * MIN, "op": "recall", "agent": "a", "ok": true, "ms": 5.0, "query": "q", "refs": ["m-9", "m-1"], "turn": 3}),
        json!({"at": 3 * MIN, "op": "prompt", "agent": "a", "session": "s3", "text": "remind me how to rotate server TLS certificate pins", "turn": 3, "ref": "m-4"}),
        // ...and one whose recall did not.
        json!({"at": 4 * MIN, "op": "recall", "agent": "a", "ok": true, "ms": 5.0, "query": "q", "refs": ["m-9"], "turn": 4}),
        json!({"at": 4 * MIN, "op": "prompt", "agent": "a", "session": "s4", "text": "haiku about autumn leaves falling", "turn": 4, "ref": "m-5"}),
    ]);
    let board = score(&log, &Options::default());
    let b = board.json();
    assert_eq!(b["prompts"], 5);
    assert_eq!(b["reasks"], 2);
    assert_eq!(b["reask_checked"], 2);
    assert_eq!(b["reask_found"], 1);
    let md = board.markdown(5);
    assert!(md.contains("Re-ask recall@k (replay) | 50.0 % (1 of 2)"), "{md}");
    assert!(
        md.contains("\"write a haiku about autumn leaves\" then \"haiku about autumn leaves falling\""),
        "{md}"
    );
}

#[test]
fn a_log_without_text_keeps_term_hashes_that_score_the_same() {
    let dir = std::env::temp_dir().join(format!("am-dogfood-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("redacted.jsonl");
    let _ = std::fs::remove_file(&path);
    let log = Log::open(&path, false).unwrap();
    log.prompts("a", Some("s1"), &["rotate the server TLS certificate pins".into()], 0);
    log.prompts("a", Some("s2"), &["rotate server TLS certificate pins again".into()], 2 * MIN);
    drop(log);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("certificate"), "{text}");
    assert!(text.contains("text_terms"), "{text}");
    assert_eq!(score(&text, &Options::default()).json()["reasks"], 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

fn gateway(path: &std::path::Path) -> Gateway {
    let clock = Arc::new(VirtualClock::new(1_765_000_000_000));
    let engine = Arc::new(Engine::open(
        EngineConfig::default(),
        Arc::new(agent_memory_store_memory::MemoryBackend::new()),
        clock.clone(),
        Arc::new(SeqIds::new(7)),
    ));
    let auth = Arc::new(crate::auth::Auth::ephemeral(clock, "srv_t".to_string()));
    let info = ServerInfo {
        server_id: "srv_t".into(),
        urls: vec![],
        pins: vec![],
        name: "t".into(),
    };
    let gw = Gateway::new(engine, auth, info).with_dogfood(Arc::new(Log::open(path, true).unwrap()));
    let create = AgentCreateRequest {
        meta: Some(RequestMeta::default()),
        input: Some(AgentCreateInput {
            agent_id: Some("agt_t".into()),
            display_name: "t".into(),
            ..Default::default()
        }),
    };
    let admin = Credential::Trusted(Caller::admin("adm_t"));
    assert!(gw
        .call(
            &ConnInfo::in_process(),
            &admin,
            "AgentCreate",
            Payload::Binary(&create.encode_to_vec())
        )
        .ok());
    gw
}

#[test]
fn the_gateway_logs_an_agents_memory_use() {
    let dir = std::env::temp_dir().join(format!("am-dogfood-gw-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(FILE);
    let _ = std::fs::remove_file(&path);
    let gw = gateway(&path);
    let conn = ConnInfo::in_process();
    let me = Credential::Trusted(Caller::agent("agt_t", "dev_t"));
    let meta = || RequestMeta {
        agent: "agt_t".into(),
        session: Some(Session {
            id: "sess-1".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let remember = RememberRequest {
        meta: Some(meta()),
        input: Some(RememberInput {
            text: "Invoices round half-even to the cent".into(),
            ..Default::default()
        }),
    };
    assert!(gw.call(&conn, &me, "Remember", Payload::Binary(&remember.encode_to_vec())).ok());
    let recall = RecallRequest {
        meta: Some(meta()),
        input: Some(RecallInput {
            query: Some("invoice rounding".into()),
            ..Default::default()
        }),
    };
    assert!(gw.call(&conn, &me, "Recall", Payload::Binary(&recall.encode_to_vec())).ok());
    let text = std::fs::read_to_string(&path).unwrap();
    let got: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    // The admin's agent create is not memory use.
    assert_eq!(got.len(), 2, "{text}");
    assert_eq!(got[0]["op"], "remember");
    assert_eq!(got[0]["agent"], "agt_t");
    assert_eq!(got[0]["session"], "sess-1");
    let r = got[0]["refs"][0].as_str().unwrap().to_string();
    assert_eq!(got[1]["op"], "recall");
    assert_eq!(got[1]["query"], "invoice rounding");
    assert!(got[1]["ms"].as_f64().is_some());
    let fb = FeedbackRequest {
        meta: Some(meta()),
        input: Some(FeedbackInput {
            refs: vec![r.clone()],
            verdict: UseVerdict::Irrelevant as i32,
            query: Some("invoice rounding".into()),
            ..Default::default()
        }),
    };
    assert!(gw.call(&conn, &me, "Feedback", Payload::Binary(&fb.encode_to_vec())).ok());
    let text = std::fs::read_to_string(&path).unwrap();
    let last: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    assert_eq!(last["op"], "feedback");
    assert_eq!(last["verdict"], "irrelevant");
    assert_eq!(last["refs"], json!([r]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replay_scores_real_shaped_transcripts() {
    let dir = std::env::temp_dir().join(format!("am-dogfood-replay-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("proj")).unwrap();
    let line = |s: &str, at: &str, text: &str| {
        json!({"type": "user", "sessionId": s, "timestamp": at, "message": {"role": "user", "content": text}}).to_string()
    };
    std::fs::write(
        dir.join("proj/s1.jsonl"),
        [
            line(
                "s1",
                "2026-12-01T10:00:00Z",
                "the staging database password rotates every Monday via vault",
            ),
            line("s1", "2026-12-01T10:05:00Z", "add retries to the invoice exporter"),
        ]
        .join("\n"),
    )
    .unwrap();
    std::fs::write(
        dir.join("proj/s2.jsonl"),
        line(
            "s2",
            "2026-12-03T09:00:00Z",
            "does the staging database password rotate every monday via vault?",
        ),
    )
    .unwrap();
    let mut prompts = Vec::new();
    for f in replay::transcripts(&dir).unwrap() {
        prompts.extend(replay::prompts_of(&std::fs::read_to_string(&f).unwrap(), "x"));
    }
    assert_eq!(prompts.len(), 3);
    let out = dir.join("replay.jsonl");
    let log = Log::open(&out, true).unwrap();
    let s = replay::run(&mut prompts, &log, &replay::Options { k: 5, embedder: None }).unwrap();
    drop(log);
    assert_eq!((s.sessions, s.remembered, s.refused), (2, 3, 0));
    let b = score(&std::fs::read_to_string(&out).unwrap(), &Options::default()).json();
    assert_eq!(b["recalls"], 3);
    assert_eq!(b["reasks"], 1);
    assert_eq!(b["reask_checked"], 1);
    // Lexical recall alone finds the Monday rotation prompt.
    assert_eq!(b["reask_found"], 1, "{b}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_captured_turn_logs_what_the_person_typed() {
    let dir = std::env::temp_dir().join(format!("am-dogfood-hook-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(FILE);
    let _ = std::fs::remove_file(&path);
    let gw = gateway(&path);
    let transcript = [
        json!({"type": "user", "sessionId": "cc-1", "isCompactSummary": true, "message": {"role": "user", "content": "summary of earlier work"}}),
        json!({"type": "user", "sessionId": "cc-1", "message": {"role": "user", "content": "why does the exporter retry twice?"}}),
        json!({"type": "assistant", "sessionId": "cc-1", "message": {"role": "assistant", "content": [{"type": "text", "text": "Because of the backoff."}]}}),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    let payload = json!({"hook_event_name": "Stop", "session_id": "cc-1", "transcript_path": "/nowhere/t.jsonl"}).to_string();
    let req = agent_memory_proto::v1::CaptureRequest {
        meta: Some(RequestMeta {
            agent: "agt_t".into(),
            ..Default::default()
        }),
        input: Some(agent_memory_proto::v1::CaptureInput {
            events: vec![],
            hook: Some(agent_memory_proto::v1::HookPayload {
                harness: "claude-code".into(),
                payload,
                file: Some(transcript.into_bytes()),
                ..Default::default()
            }),
        }),
    };
    let me = Credential::Trusted(Caller::agent("agt_t", "dev_t"));
    let r = gw.call(&ConnInfo::in_process(), &me, "Capture", Payload::Binary(&req.encode_to_vec()));
    assert!(r.ok(), "{:?}", r.raw().error);
    let text = std::fs::read_to_string(&path).unwrap();
    let got: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(got.len(), 1, "{text}");
    assert_eq!(got[0]["op"], "prompt");
    assert_eq!(got[0]["session"], "cc-1");
    assert_eq!(got[0]["text"], "why does the exporter retry twice?");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn abstain_reasons_are_logged_and_counted() {
    let dir = std::env::temp_dir().join(format!("am-dogfood-abstain-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(super::FILE);
    let gw = gateway(&path);
    let recall = RecallRequest {
        meta: Some(RequestMeta {
            agent: "agt_t".into(),
            ..Default::default()
        }),
        input: Some(RecallInput {
            query: Some("Where are the spare keys?".into()),
            ..Default::default()
        }),
    };
    let agent = Credential::Trusted(Caller::agent("agt_t", "dev"));
    let reply = gw.call(&ConnInfo::in_process(), &agent, "Recall", Payload::Binary(&recall.encode_to_vec()));
    assert!(reply.ok());
    let board = score(&std::fs::read_to_string(&path).unwrap(), &Options::default());
    assert_eq!(board.json()["abstain_reasons"], json!({"no_candidates": 1}));
    assert!(board.markdown(5).contains("Abstain reasons | no_candidates=1"));
    // A log from before the reasons were recorded.
    let old = lines(&[json!({"at": 0, "op": "recall", "agent": "a", "ok": true, "ms": 9.0, "answer_status": "abstain", "refs": []})]);
    assert_eq!(score(&old, &Options::default()).json()["abstain_reasons"], json!({}));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_slo_exits_1_only_over_a_limit() {
    let dir = std::env::temp_dir().join(format!("am-dogfood-slo-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let log = |n: usize| {
        let rows: Vec<Value> = (0..n)
            .map(|i| json!({"at": i, "op": "recall", "agent": "a", "ok": true, "ms": if i < 18 { 10.0 } else { 90.0 }, "refs": ["m-1"], "degraded": if i == 0 { vec!["vector_late"] } else { vec![] }}))
            .collect();
        let path = dir.join(format!("{n}.jsonl"));
        std::fs::write(&path, lines(&rows)).unwrap();
        path
    };
    let run = |path: &std::path::Path, args: &[&str]| {
        let mut all = vec!["report", "--json", "--log", path.to_str().unwrap()];
        all.extend(args);
        super::cli::run(lexopt::Parser::from_args(all))
    };
    // 20 recalls: p50 10 ms, p95 90 ms, 5 % late.
    let full = log(20);
    let ok = [
        "--check-slo",
        "--max-p50-ms",
        "10",
        "--max-p95-ms",
        "90",
        "--max-vector-late-pct",
        "5",
    ];
    assert_eq!(run(&full, &ok), 0);
    for over in [["--max-p50-ms", "9.9"], ["--max-p95-ms", "89"], ["--max-vector-late-pct", "4"]] {
        assert_eq!(run(&full, &["--check-slo", over[0], over[1]]), 1, "{over:?}");
    }
    // Too few recalls to judge.
    assert_eq!(run(&log(19), &["--check-slo", "--max-p50-ms", "1"]), 0);
    // A check without a limit, and a limit without the check, are mistakes.
    assert_eq!(run(&full, &["--check-slo"]), 2);
    assert_eq!(run(&full, &["--max-p95-ms", "1"]), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn report_summarizes_v21_pilot_events_and_remains_backward_compatible() {
    let log = lines(&[
        json!({"at": 0, "op": "context", "agent": "a", "ok": true, "ms": 4.2, "pinned_present": true, "brief_present": true, "reminders_present": false}),
        json!({"at": MIN, "op": "recall", "agent": "a", "ok": true, "ms": 11.5, "query": "billing port", "refs": ["m-1"], "answer_status": "grounded", "truncated": true, "degraded": ["vector_unavailable"]}),
        json!({"at": 2 * MIN, "op": "recall", "agent": "a", "ok": true, "ms": 14.0, "query": "invoice amount", "refs": ["m-2", "m-3"], "answer_status": "conflict", "degraded": []}),
        json!({"at": 3 * MIN, "op": "reflect", "agent": "a", "ok": true, "helped": ["m-1"], "misled": ["m-2"], "irrelevant": []}),
        json!({"at": 4 * MIN, "op": "remember", "agent": "a", "ok": true, "ms": 1.8, "text": "New port is 9443", "refs": ["m-4"]}),
        json!({"at": 5 * MIN, "op": "capture", "agent": "a", "ok": true, "ms": 6.0, "accepted": 3, "need_file": false}),
        json!({"at": 6 * MIN, "op": "reconcile", "agent": "a", "ok": true, "ms": 640.0, "text": "Port moved", "added": 1, "superseded": 2, "conflicts_flagged": 1, "procedures_upserted": 1, "rejected": 0}),
        json!({"at": 7 * MIN, "op": "recall", "agent": "a", "ok": false, "ms": 0.4, "error_code": "unauthenticated"}),
        json!({"at": 8 * MIN, "op": "capture", "agent": "a", "ok": false, "ms": 0.9, "error_code": "busy"}),
    ]);
    let board = score(&log, &Options::default());
    let j = board.json();
    assert_eq!(j["recalls"], 2);
    assert_eq!(j["helpful"], 1);
    assert_eq!(j["not_relevant"], 1);
    assert_eq!(j["truncated_recalls"], 1);
    assert_eq!(j["degraded"], 1);
    assert_eq!(j["degraded_reasons"]["vector_unavailable"], 1);
    assert_eq!(j["answer_status"]["grounded"], 1);
    assert_eq!(j["answer_status"]["conflict"], 1);
    assert_eq!(j["contexts"], 1);
    assert_eq!(j["context_brief_present"], 1);
    assert_eq!(j["context_pinned_present"], 1);
    assert_eq!(j["context_reminders_present"], 0);
    assert_eq!(j["context_latency_ms"]["p50"], 4.2);
    assert_eq!(j["captures"], 1);
    assert_eq!(j["capture_events_accepted"], 3);
    assert_eq!(j["capture_latency_ms"]["p50"], 6.0);
    assert_eq!(j["reconciles"], 1);
    assert_eq!(j["reconcile_actions"]["added"], 1);
    assert_eq!(j["reconcile_actions"]["superseded"], 2);
    assert_eq!(j["reconcile_actions"]["conflicts_flagged"], 1);
    assert_eq!(j["reconcile_actions"]["procedures_upserted"], 1);
    assert_eq!(j["reconcile_actions"]["rejected"], 0);
    assert_eq!(j["reconcile_latency_ms"]["p50"], 640.0);
    assert_eq!(j["remember_latency_ms"]["p50"], 1.8);
    assert_eq!(j["errors"], 2);
    assert_eq!(j["error_codes"]["unauthenticated"], 1);
    assert_eq!(j["error_codes"]["busy"], 1);

    let md = board.markdown(5);
    assert!(md.contains("Degraded recalls | 1"), "{md}");
    assert!(md.contains("Degraded reasons | vector_unavailable=1"), "{md}");
    assert!(md.contains("Recall answer status | conflict=1, grounded=1"), "{md}");
    assert!(md.contains("Truncated recalls | 1"), "{md}");
    assert!(
        md.contains("Contexts (brief / pinned / reminders; p50 / p95) | 1 (1 / 1 / 0; 4.2 ms / 4.2 ms)"),
        "{md}"
    );
    assert!(
        md.contains("Captures / accepted events (p50 / p95) | 1 / 3 (6.0 ms / 6.0 ms)"),
        "{md}"
    );
    assert!(
        md.contains("Curator actions (add / sup / conflict / proc / rej) | 1 / 2 / 1 / 1 / 0"),
        "{md}"
    );
    assert!(md.contains("Error codes | busy=1, unauthenticated=1"), "{md}");

    // Pre-v2.1 legacy log without new fields scores cleanly without v2.1 clutter.
    let legacy = lines(&[json!({"at": 0, "op": "recall", "agent": "a", "ok": true, "ms": 9.0, "query": "legacy", "refs": ["m-1"]})]);
    let lb = score(&legacy, &Options::default());
    assert_eq!(lb.json()["contexts"], 0);
    assert_eq!(lb.json()["answer_status"], json!({}));
    assert!(!lb.markdown(5).contains("Curator actions"));
}
