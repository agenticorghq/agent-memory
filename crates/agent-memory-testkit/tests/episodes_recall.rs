//! The episode generator `E` in `recall` (P1b B11, recall §3.1 and §10): a person's words are found
//! through their episode and packed as EVIDENCE within their own share of the budget, never fused
//! with the memories; a seed author's messages are boosted; nothing changes when `E` finds nothing.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::PipelineControl;

use agent_memory_core::ports::*;
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const T0: i64 = 1_772_355_600_000;

struct Fx {
    engine: Arc<Engine>,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let engine = Engine::open(
        EngineConfig::default(),
        inst.backend,
        Arc::new(VirtualClock::new(T0)),
        Arc::new(SeqIds::new(5)),
    );
    let f = Fx {
        engine: Arc::new(engine),
        _dir: inst.dir,
    };
    let r = f.call(
        &Caller::admin("adm"),
        "AgentCreate",
        json!({"meta": {}, "input": {"agent_id": "agt", "display_name": "A"}}),
    );
    assert!(r["error"].is_null(), "{r}");
    f
}

impl Fx {
    fn call(&self, c: &Caller, method: &str, req: Value) -> Value {
        self.engine.handle_json(c, method, &req.to_string()).to_amp_json().to_value()
    }

    fn agent(&self, method: &str, input: Value) -> Value {
        self.call(
            &Caller::agent("agt", "dev_agt"),
            method,
            json!({"meta": {"agent": "agt", "render": "text"}, "input": input}),
        )
    }

    fn episode(&self, messages: Value) {
        let r = self.agent(
            "Capture",
            json!({"events": [{"at": "2026-03-01T10:00:00.000Z", "episode": {"messages": messages}}]}),
        );
        assert!(r["error"].is_null(), "{r}");
    }

    fn recall(&self, input: Value) -> Value {
        let r = self.agent("Recall", input);
        assert!(r["error"].is_null(), "{r}");
        r
    }
}

fn both(test: fn(BackendKind)) {
    test(BackendKind::Memory);
    test(BackendKind::SqliteNormal);
}

#[test]
fn a_persons_words_are_found_through_their_episode_and_packed_as_evidence() {
    both(|kind| {
        let f = fx(kind);
        f.episode(json!([
            {"role": "user", "text": "Never deploy the billing service on Fridays without the canary green first."},
            {"role": "assistant", "text": "Understood, I will wait for the canary before any Friday billing deploy."},
            {"role": "user", "text": "Also the cafeteria menu changes on Monday."}
        ]));
        f.agent(
            "Remember",
            json!({"text": "Billing deploys follow the release calendar", "kind": "fact"}),
        );
        let r = f.recall(json!({"query": "canary billing Friday deploy", "k": 10, "max_tokens": 1000}));
        let ev = r["data"]["evidence"].as_array().cloned().unwrap_or_default();
        assert!(!ev.is_empty() && ev.len() <= 3, "{kind:?}: {r}");
        assert!(ev[0]["text"].as_str().unwrap().contains("canary"), "{kind:?}: {ev:?}");
        assert!(
            ev.iter().all(|e| e["text"].as_str().unwrap().len() <= 306),
            "{kind:?}: at most 300 bytes around the match"
        );
        let text = r["data"]["text"].as_str().unwrap();
        assert!(text.contains("EVIDENCE\n- e-"), "{kind:?}: {text}");
        assert!(text.contains("2026-03-01"), "{kind:?}: the episode's date is on the line: {text}");
        // E is not fused: the memory list holds only memories.
        assert_eq!(r["data"]["memories"].as_array().unwrap().len(), 1, "{kind:?}");
        // include.episodes = false leaves it out.
        let r = f.recall(json!({"query": "canary billing Friday deploy", "include": {"episodes": false}}));
        assert!(r["data"]["evidence"].as_array().is_none_or(Vec::is_empty), "{kind:?}");
        assert!(!r["data"]["text"].as_str().unwrap().contains("EVIDENCE"), "{kind:?}");
    });
}

#[test]
fn evidence_takes_at_most_a_fifth_of_the_budget_and_nothing_changes_when_it_finds_nothing() {
    both(|kind| {
        let f = fx(kind);
        let long = "canary ".repeat(40);
        f.episode(json!([
            {"role": "user", "text": format!("{long} first")},
            {"role": "user", "text": format!("{long} second")},
            {"role": "user", "text": format!("{long} third")},
            {"role": "user", "text": format!("{long} fourth")}
        ]));
        for i in 0..8 {
            f.agent(
                "Remember",
                json!({"text": format!("Canary rollout step {i} for the billing service"), "kind": "fact"}),
            );
        }
        let tight = f.recall(json!({"query": "canary rollout", "max_tokens": 120}));
        let tokens = tight["meta"]["tokens"].as_u64().unwrap();
        assert!(tokens <= 120, "{kind:?}: {tokens}");
        let ev = tight["data"]["evidence"].as_array().cloned().unwrap_or_default();
        assert!(ev.len() <= 1, "{kind:?}: a 120-token budget leaves 20 % for evidence: {}", ev.len());
        let roomy = f.recall(json!({"query": "canary rollout", "max_tokens": 2000}));
        assert_eq!(
            roomy["data"]["evidence"].as_array().unwrap().len(),
            3,
            "{kind:?}: at most 3 snippets"
        );
        // A query the episodes do not match: the answer is exactly the one without episodes.
        let a = f.recall(json!({"query": "rollout step billing", "max_tokens": 300, "include": {"episodes": false}}));
        let b = f.recall(json!({"query": "rollout step billing", "max_tokens": 300}));
        assert_eq!(a["data"]["text"], b["data"]["text"], "{kind:?}");
        assert_eq!(a["meta"]["tokens"], b["meta"]["tokens"], "{kind:?}");
    });
}

#[test]
fn messages_authored_by_a_seed_are_boosted() {
    both(|kind| {
        let f = fx(kind);
        f.agent(
            "Remember",
            json!({"text": "Ana leads the platform team", "about": ["Ana"], "entity_kinds": {"Ana": "person"}}),
        );
        f.engine
            .drain(Some(&"agt".to_string()), Instant::now() + Duration::from_secs(30))
            .unwrap();
        f.episode(json!([
            {"role": "user", "text": "The canary gate blocked the deploy again today."},
            {"role": "user", "text": "The canary gate blocked the deploy again this week."}
        ]));
        let store = f.engine.store("agt").unwrap().unwrap();
        let ana = {
            let r = store.read().unwrap();
            r.nodes_by_key(&["ana".to_string()]).unwrap().remove(0)
        };
        let mut w = store.write(WriteOpts::default()).unwrap();
        w.set_message_authors(EpisodeRid(1), &[(1, ana.rid)]).unwrap();
        w.commit().unwrap();
        let order = |input: Value| -> Vec<u64> {
            let r = f.recall(input);
            r["data"]["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| e["seq"].as_u64().unwrap())
                .collect()
        };
        assert_eq!(
            order(json!({"query": "canary gate deploy"})),
            vec![0, 1],
            "{kind:?}: by BM25 alone the shorter message leads"
        );
        let r = f.recall(json!({"query": "canary gate deploy", "about": ["Ana"]}));
        let ev = r["data"]["evidence"].as_array().unwrap();
        assert_eq!(ev[0]["seq"], 1, "{kind:?}: the seed's own message is boosted ahead: {ev:?}");
        assert_eq!(ev[0]["author"], ana.r#ref.as_str(), "{kind:?}");
    });
}

#[test]
fn a_spotted_persons_relationship_memory_leads_the_text_within_two_lines() {
    both(|kind| {
        let f = fx(kind);
        f.agent(
            "Remember",
            json!({"text": "Ana reviews every billing change", "about": ["Ana"], "entity_kinds": {"Ana": "person"}}),
        );
        f.engine
            .drain(Some(&"agt".to_string()), Instant::now() + Duration::from_secs(30))
            .unwrap();
        let r = f.call(
            &Caller::admin("adm"),
            "IdentityEdit",
            json!({"meta": {"agent": "agt"}, "input": {"facet": "relationship", "counterpart": "Ana", "text": "Ana trusts test evidence over explanations: lead with the test output", "reason": "fixture"}}),
        );
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        let r = f.recall(json!({"query": "what did Ana say about billing", "max_tokens": 1000}));
        let text = r["data"]["text"].as_str().unwrap();
        assert!(text.contains("RELATIONSHIP\n- c-"), "{kind:?}: {text}");
        assert!(text.contains("trusts test evidence"), "{kind:?}");
        assert!(
            text.find("RELATIONSHIP").unwrap() < text.find("billing change").unwrap(),
            "{kind:?}: before the memories"
        );
        // Only in the text: the typed memories hold memories only.
        assert!(
            r["data"]["memories"]
                .as_array()
                .unwrap()
                .iter()
                .all(|m| m["ref"].as_str().unwrap().starts_with("m-")),
            "{kind:?}"
        );
    });
}
