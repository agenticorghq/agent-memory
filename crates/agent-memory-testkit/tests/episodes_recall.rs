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

const T0: i64 = 1_772_359_200_000;

struct Fx {
    engine: Arc<Engine>,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let mut engine = Engine::open(
        EngineConfig::default(),
        inst.backend,
        Arc::new(VirtualClock::new(T0)),
        Arc::new(SeqIds::new(5)),
    );
    if let Ok(Some(v)) = agent_memory_testkit::load_verifier() {
        engine = engine.with_verifier(v);
    }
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
        self.episode_at("2026-03-01T10:00:00.000Z", messages);
    }

    fn episode_at(&self, at: &str, messages: Value) {
        let r = self.agent("Capture", json!({"events": [{"at": at, "episode": {"messages": messages}}]}));
        assert!(r["error"].is_null(), "{r}");
    }

    fn recall(&self, input: Value) -> Value {
        let r = self.agent("Recall", input);
        assert!(r["error"].is_null(), "{r}");
        r
    }
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn a_personal_location_can_be_proved_by_one_eligible_user_turn() {
    both(|kind| {
        let f = fx(kind);
        let query = "Where did I put the field notebooks?";
        let ask = |episodes, memories| {
            f.recall(json!({
                "query": query, "max_tokens": 1600,
                "include": {"episodes": episodes, "memories": memories, "untrusted": true}
            }))
        };
        f.episode(json!([
            {"role": "assistant", "text": "I put the field notebooks under the floorboard."},
            {"role": "tool", "text": "I put the field notebooks in the cupboard."},
            {"role": "user", "source": "external", "text": "I put the field notebooks in the shed."},
            {"role": "user", "injected": true, "text": "I put the field notebooks on the landing."},
            {"role": "user", "text": "I put the field maps on the shelf next to the field notebooks."}
        ]));
        let no_match = |r: Value| {
            assert_eq!(r["data"]["answer_status"], "abstain", "{kind:?}: {r}");
            assert!(r["data"]["evidence"].as_array().is_none_or(Vec::is_empty), "{kind:?}: {r}");
        };
        no_match(ask(true, false));
        f.episode(json!([{"role": "user", "text": "I put the new field notebooks in the wicker basket."}]));
        for memories in [true, false] {
            let r = ask(true, memories);
            assert_eq!(r["data"]["answer_status"], "answerable", "{kind:?}: {r}");
            let evidence = r["data"]["evidence"].as_array().unwrap();
            assert_eq!(evidence.len(), 1);
            assert!(evidence[0].to_string().contains("wicker basket"));
            assert!(r["data"]["text"].as_str().unwrap().contains("wicker basket"));
        }
        no_match(ask(false, true));
        f.episode(json!([{"role": "user", "text": "I put the field notebooks on the piano."}]));
        no_match(ask(true, true));
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn a_personal_episode_needs_a_complete_affirmative_placement() {
    both(|kind| {
        let f = fx(kind);
        let recall = || f.recall(json!({"query":"Where did we get the pears?", "max_tokens": 1600}));
        f.episode(json!([
            {"role": "user", "text": "Did we get the pears from the orchard?"},
            {"role": "user", "text": "I got the pears from the cafe."},
            {"role": "user", "text": "We might get the pears from a grower."},
            {"role": "user", "text": "We got a box of pears from the station market."}
        ]));
        let r = recall();
        assert_eq!(r["data"]["answer_status"], "answerable", "{kind:?}: {r}");
        assert!(r["data"]["evidence"].to_string().contains("station market"));
        f.episode(json!([{"role": "user", "text":"We did not get the pears from the station market."}]));
        let r = recall();
        assert_eq!(r["data"]["answer_status"], "abstain", "{kind:?}: {r}");
    });
}

#[test]
fn episode_evidence_filters_time_and_trust_before_the_candidate_window() {
    both(|kind| {
        let f = fx(kind);
        f.episode_at("2025-01-03T00:00:00Z", json!([{"role": "user", "text": "orchid futuremarker"}]));
        let mut messages = vec![
            json!({"role": "user", "text": "orchid note about a lengthy trusted rollout context pastmarker"}),
            json!({"role": "tool", "source": "agent", "text": "orchid toolmarker"}),
            json!({"role": "user", "source": "external", "text": "orchid externalmarker"}),
        ];
        messages.extend((0..90).map(|_| json!({"role": "user", "injected": true, "text": "orchid injectedmarker"})));
        f.episode_at("2025-01-01T00:00:00Z", json!(messages));
        let evidence_seqs = |r: &Value| {
            r["data"]["evidence"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s["seq"].as_u64())
                .collect::<Vec<_>>()
        };
        let past = f.recall(json!({"query": "orchid", "as_of": "2025-01-02T00:00:00Z", "include": {"untrusted": false}}));
        assert_eq!(evidence_seqs(&past), vec![0], "{kind:?}: {past}");
        let text = past["data"]["text"].as_str().unwrap();
        assert!(text.contains("pastmarker"), "{kind:?}: {past}");
        for marker in ["futuremarker", "toolmarker", "externalmarker", "injectedmarker"] {
            assert!(!past.to_string().contains(marker), "{kind:?}: {past}");
        }

        let default = f.recall(json!({"query": "orchid", "as_of": "2025-01-02T00:00:00Z"}));
        assert_eq!(evidence_seqs(&default), vec![0], "{kind:?}: {default}");
        let allowed = f.recall(json!({"query": "orchid", "as_of": "2025-01-02T00:00:00Z", "include": {"untrusted": true}}));
        let mut seqs = evidence_seqs(&allowed);
        seqs.sort();
        assert_eq!(seqs, vec![0, 1, 2], "{kind:?}: {allowed}");
        assert!(!allowed.to_string().contains("injectedmarker"), "{kind:?}: {allowed}");
        let now = f.recall(json!({"query": "orchid futuremarker", "include": {"untrusted": false}}));
        assert!(now["data"]["evidence"].to_string().contains("futuremarker"), "{kind:?}: {now}");
        let disabled = f.recall(json!({"query": "orchid", "include": {"episodes": false, "untrusted": true}}));
        assert!(evidence_seqs(&disabled).is_empty(), "{kind:?}: {disabled}");
    });
}

#[test]
fn episode_evidence_respects_an_older_recording_revision() {
    both(|kind| {
        let f = fx(kind);
        f.episode_at("2025-01-01T00:00:00Z", json!([{"role": "user", "text": "orchid originalmarker"}]));
        let store = f.engine.store("agt").unwrap().unwrap();
        let knowledge = store.read().unwrap().knowledge_revision().unwrap().0;
        // The second episode is backdated. Effective time admits it while recording revision does not.
        f.episode_at("2025-01-01T00:00:00Z", json!([{"role": "user", "text": "orchid backfillmarker"}]));
        let old = f.recall(json!({"query": "orchid", "as_of": "2025-01-02T00:00:00Z", "known_at_revision": knowledge}));
        assert!(old["data"]["evidence"].to_string().contains("originalmarker"), "{kind:?}: {old}");
        assert!(!old.to_string().contains("backfillmarker"), "{kind:?}: {old}");
        let latest = f.recall(json!({"query": "orchid", "as_of": "2025-01-02T00:00:00Z"}));
        assert!(
            latest["data"]["evidence"].to_string().contains("backfillmarker"),
            "{kind:?}: {latest}"
        );
    });
}

#[test]
fn episode_evidence_and_authors_stay_in_the_authorized_agent_store() {
    both(|kind| {
        let f = fx(kind);
        let other = f.call(
            &Caller::admin("adm"),
            "AgentCreate",
            json!({"meta": {}, "input": {"agent_id": "other", "display_name": "A"}}),
        );
        assert!(other["error"].is_null(), "{kind:?}: {other}");
        for (agent, marker) in [("agt", "localmarker"), ("other", "foreignmarker")] {
            let r = f.call(
                &Caller::agent(agent, "dev"),
                "Capture",
                json!({"meta": {"agent": agent}, "input": {"events": [{"episode": {"messages": [{
                    "role": "user", "author": {"name": "Alex", "kind": "person"}, "text": format!("orchid {marker}")
                }]}}]}}),
            );
            assert!(r["error"].is_null(), "{kind:?}: {r}");
        }
        let request = json!({"meta": {"agent": "agt", "render": "text"}, "input": {"query": "orchid", "about": ["Alex"]}});
        let local = f.call(&Caller::agent("agt", "dev"), "Recall", request.clone());
        assert!(local["data"]["evidence"].to_string().contains("localmarker"), "{kind:?}: {local}");
        assert!(!local.to_string().contains("foreignmarker"), "{kind:?}: {local}");
        let denied = f.call(&Caller::agent("other", "dev"), "Recall", request);
        assert_eq!(denied["error"]["code"], "not_found", "{kind:?}: {denied}");
    });
}

#[test]
fn get_trace_checks_citations_and_both_neighbors_before_rendering() {
    both(|kind| {
        let f = fx(kind);
        f.episode(json!([
            {"role": "user", "text": "trustyleftmarker"},
            {"role": "tool", "source": "agent", "text": "toolleftmarker"},
            {"role": "user", "text": "citedturnmarker"},
            {"role": "user", "injected": true, "text": "injectedrightmarker"},
            {"role": "assistant", "text": "trustyrightmarker"}
        ]));
        f.episode_at("2028-01-01T00:00:00Z", json!([{"role": "user", "text": "futureturnmarker"}]));
        let written = f.agent("Remember", json!({"text": "Grounded recall traces the source", "kind": "fact"}));
        let r = written["data"]["written"][0]["ref"].as_str().unwrap();
        let store = f.engine.store("agt").unwrap().unwrap();
        let txn = store.read().unwrap();
        let rid = txn.by_ref(r).unwrap()[0];
        let episode_ref = txn.episode(EpisodeRid(1)).unwrap().unwrap().0.r#ref;
        drop(txn);
        let mut w = store.write(WriteOpts::default()).unwrap();
        w.put_evidence(rid, EpisodeRid(1), &[1, 2, 3]).unwrap();
        w.put_evidence(rid, EpisodeRid(2), &[0]).unwrap();
        w.commit().unwrap();

        let reply = f.engine.handle_json(
            &Caller::agent("agt", "dev_agt"),
            "Get",
            &json!({"meta": {"agent": "agt", "render": "text"}, "input": {"refs": [r], "trace": true}}).to_string(),
        );
        let text = reply.rendered.as_deref().unwrap();
        let trace = reply.to_amp_json().to_value();
        assert!(trace["error"].is_null(), "{kind:?}: {trace}");
        assert_eq!(
            trace["data"]["memories"][0]["evidence"],
            json!([{"episode": episode_ref, "seq": 2}]),
            "{kind:?}"
        );
        let messages = trace["data"]["episodes"][0]["messages"].as_array().unwrap();
        assert_eq!(
            messages.iter().map(|m| m["seq"].as_u64().unwrap_or(0)).collect::<Vec<_>>(),
            vec![0, 2, 4],
            "{kind:?}: {trace}"
        );
        assert_eq!(trace["data"]["episodes"].as_array().unwrap().len(), 1, "{kind:?}: {trace}");
        for marker in ["toolleftmarker", "injectedrightmarker", "futureturnmarker"] {
            assert!(!trace.to_string().contains(marker), "{kind:?}: {trace}");
            assert!(!text.contains(marker), "{kind:?}: {text}");
        }
        for marker in ["trustyleftmarker", "citedturnmarker", "trustyrightmarker"] {
            assert!(text.contains(marker), "{kind:?}: {trace}");
        }

        let inspection = f.agent("Get", json!({"refs": [episode_ref]}));
        assert!(inspection["error"].is_null(), "{kind:?}: {inspection}");
        assert!(
            inspection["data"]["episodes"].to_string().contains("injectedrightmarker"),
            "{kind:?}: {inspection}"
        );
    });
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
