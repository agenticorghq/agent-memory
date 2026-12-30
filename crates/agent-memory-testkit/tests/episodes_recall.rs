//! The episode generator `E` in `recall` (P1b B11, recall §3.1 and §10): a person's words are found
//! through their episode and packed as EVIDENCE within their own share of the budget, never fused
//! with the memories; a seed author's messages are boosted; nothing changes when `E` finds nothing.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::*;
use agent_memory_core::storage::*;
use agent_memory_core::text::estimate_tokens;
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
        let (_, excerpts) = text.split_once("EVIDENCE\n").unwrap();
        assert!(excerpts.starts_with("- e-"), "{kind:?}: {text}");
        assert!(excerpts.contains(" Mar 1"), "{kind:?}: the episode's date is on the line: {text}");
        // E is not fused: the memory list holds only memories.
        assert_eq!(r["data"]["memories"].as_array().unwrap().len(), 1, "{kind:?}");
        // include.episodes = false leaves it out.
        let r = f.recall(json!({"query": "canary billing Friday deploy", "include": {"episodes": false}}));
        assert!(r["data"]["evidence"].as_array().is_none_or(Vec::is_empty), "{kind:?}");
        assert!(!r["data"]["text"].as_str().unwrap().contains("EVIDENCE"), "{kind:?}");
    });
}

#[test]
fn evidence_takes_at_most_thirty_percent_of_the_budget_and_nothing_changes_when_it_finds_nothing() {
    both(|kind| {
        let f = fx(kind);
        let long = "canary ".repeat(40);
        let message = |i: u32| json!({"role": "user", "text": format!("{long} number {i}")});
        f.episode(json!((0..12).map(message).collect::<Vec<_>>()));
        for i in 0..8 {
            let text = format!("Canary rollout step {i} for the billing service");
            f.agent("Remember", json!({"text": text, "kind": "fact"}));
        }
        let tight = f.recall(json!({"query": "canary rollout", "max_tokens": 120}));
        let tokens = tight["meta"]["tokens"].as_u64().unwrap();
        assert!(tokens <= 120, "{kind:?}: {tokens}");
        let ev = tight["data"]["evidence"].as_array().cloned().unwrap_or_default();
        assert!(ev.len() <= 1, "{kind:?}: a 120-token budget leaves 30 % for evidence: {}", ev.len());
        let evidence = |max_tokens: u32| {
            let r = f.recall(json!({"query": "canary rollout", "max_tokens": max_tokens}));
            let text = r["data"]["text"].as_str().unwrap();
            let (_, section) = text.split_once("EVIDENCE\n").unwrap();
            let lines = section.lines().take_while(|l| l.starts_with("- e-") || l.starts_with("  "));
            let tokens: u32 = lines.map(estimate_tokens).sum();
            (r["data"]["evidence"].as_array().unwrap().len(), tokens)
        };
        let (some, tokens) = evidence(1000);
        assert!((2..10).contains(&some), "{kind:?}: {some}");
        assert!((200..=300).contains(&tokens), "{kind:?}: as many as fit into 30 %: {tokens}");
        assert_eq!(evidence(8000).0, 10, "{kind:?}: at most the 10 best");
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

#[test]
fn capture_elides_inline_base64_data_uris_without_altering_non_uri_mentions() {
    both(|kind| {
        let f = fx(kind);
        let payload = "A".repeat(4096);
        let msg_uri = format!("Attached screenshot: data:image/png;base64,{payload} for review.");
        let msg_non_uri = "Note: metadata:image/png;base64,SGVsbG8= and MIME ;base64, header stay literal.";
        f.episode(json!([
            {"role": "user", "text": msg_uri},
            {"role": "assistant", "text": msg_non_uri}
        ]));
        let store = f.engine.store("agt").unwrap().unwrap();
        let txn = store.read().unwrap();
        let (ep, msgs) = txn.episode(EpisodeRid(1)).unwrap().unwrap();
        assert_eq!(
            msgs[0].text, "Attached screenshot: data:image/png;base64,[elided] for review.",
            "{kind:?}"
        );
        assert_eq!(msgs[1].text, msg_non_uri, "{kind:?}");
        assert!(
            ep.bytes < 256,
            "{kind:?}: stored bytes should drop dramatically after elision: {}",
            ep.bytes
        );
    });
}

#[test]
fn episode_search_balances_block_types_so_tool_results_do_not_drown_out_prose() {
    both(|kind| {
        let f = fx(kind);
        let mut msgs = Vec::new();
        for i in 0..12 {
            msgs.push(json!({
                "role": "tool",
                "text": format!("cargo test output #{i}: canary billing deploy canary billing deploy error")
            }));
        }
        msgs.push(json!({
            "role": "assistant",
            "text": "[tool_use Bash] {\"command\":\"cargo test canary billing\"}"
        }));
        msgs.push(json!({
            "role": "user",
            "text": "Decision: keep canary billing deploy blocked until Friday checklist passes."
        }));
        msgs.push(json!({
            "role": "assistant",
            "text": "Confirmed: canary billing deploy stays gated on the Friday checklist."
        }));
        f.episode(json!(msgs));

        let r = f.recall(json!({
            "query": "canary billing deploy",
            "max_tokens": 2000,
            "include": {"episodes": true, "untrusted": true}
        }));
        let ev = r["data"]["evidence"].as_array().unwrap();
        assert!(!ev.is_empty(), "{kind:?}: {r}");
        // User/assistant prose must not be drowned out by the 12 bulky tool_result logs.
        assert!(
            ev.iter().any(|e| e["text"].as_str().unwrap().contains("Decision:")),
            "{kind:?}: expected user prose in balanced evidence: {ev:?}"
        );
    });
}

#[test]
fn recall_oneline_exchange_framing_and_zero_llm_sketch_work_end_to_end() {
    both(|kind| {
        let f = fx(kind);
        let cap = f.call(
            &Caller::agent("agt", "dev_agt"),
            "Capture",
            json!({
                "meta": {"agent": "agt", "session": {"id": "sess-sketch-1"}},
                "input": {
                    "events": [{
                        "at": "2026-03-01T10:00:00.000Z",
                        "episode": {
                            "messages": [
                                {"role": "user", "text": "Why did the billing rounding test fail on Friday?"},
                                {"role": "assistant", "text": "[tool_use Bash] {\"command\":\"cargo test -p billing\"}"},
                                {"role": "tool", "text": "test billing::rounding::half_even ... FAILED expected 12.34 got 12.33"},
                                {"role": "assistant", "text": "The billing rounding bug was caused by floor truncation instead of half-even."},
                                {"role": "user", "text": "Great, patch it and verify the canary passes."}
                            ]
                        }
                    }]
                }
            }),
        );
        assert!(cap["error"].is_null(), "{kind:?}: {cap}");
        let ep_ref = cap["data"]["accepted"][0]["episode"].as_str().unwrap().to_string();

        for i in 0..8 {
            let r = f.call(
                &Caller::agent("agt", "dev_agt"),
                "Remember",
                json!({
                    "meta": {"agent": "agt", "session": {"id": "sess-sketch-1"}},
                    "input": {"text": format!("Billing rounding invariant #{i}: always apply banker half-even rounding in cents"), "kind": "fact"}
                }),
            );
            assert!(r["error"].is_null(), "{kind:?}: {r}");
        }

        // 1. Full recall names each message as `get <ref> --around <n>` takes it, with exchange framing inside the fence.
        let full = f.recall(json!({
            "query": "billing rounding half-even FAILED",
            "max_tokens": 2000,
            "include": {"episodes": true, "untrusted": true}
        }));
        let full_text = full["data"]["text"].as_str().unwrap();
        assert!(full_text.contains(&format!("- {ep_ref} #")), "{kind:?}: {full_text}");
        assert!(full_text.contains("<<<MEMORY"), "{kind:?}: {full_text}");
        assert!(full_text.contains("MEMORY>>>"), "{kind:?}: {full_text}");
        let ev = full["data"]["evidence"].as_array().unwrap();
        assert!(!ev.is_empty(), "{kind:?}: {full}");
        // Top-scoring ToolResult (`FAILED`) AND prose must both appear in the 3 best.
        assert!(
            ev.iter().any(|e| e["text"].as_str().unwrap().contains("FAILED")),
            "{kind:?}: top ToolResult hit must not be evicted: {ev:?}"
        );
        assert!(
            ev.iter()
                .any(|e| e["text"].as_str().unwrap().contains("floor truncation")
                    || e["text"].as_str().unwrap().contains("Why did the billing")),
            "{kind:?}: prose hit must also appear: {ev:?}"
        );
        // Zero duplicate (episode, seq) across hits and structured evidence[].framing.
        let mut seen_coords = std::collections::HashSet::new();
        for e in ev {
            let ep = e["episode"].as_str().unwrap().to_string();
            let seq = e["seq"].as_u64().unwrap();
            assert!(seen_coords.insert((ep, seq)), "{kind:?}: duplicate hit coord: {ev:?}");
        }
        let mut has_framing = false;
        for e in ev {
            let ep = e["episode"].as_str().unwrap().to_string();
            for fr in e["framing"].as_array().unwrap() {
                has_framing = true;
                let seq = fr["seq"].as_u64().unwrap();
                assert!(
                    seen_coords.insert((ep.clone(), seq)),
                    "{kind:?}: duplicate framing coord ({ep}, {seq}) across evidence: {ev:?}"
                );
            }
        }
        assert!(has_framing, "{kind:?}: expected exchange framing on full episode hit: {ev:?}");

        // 2. `--oneline` recall packs 8+ hits compactly with drill-down refs inside the fence,
        // and leaves structured `evidence[].framing` empty.
        let one = f.recall(json!({
            "query": "billing rounding half-even",
            "k": 10,
            "max_tokens": 800,
            "oneline": true,
            "include": {"episodes": true, "untrusted": true}
        }));
        let one_text = one["data"]["text"].as_str().unwrap();
        let mems = one["data"]["memories"].as_array().unwrap();
        let one_ev = one["data"]["evidence"].as_array().unwrap();
        assert!(mems.len() + one_ev.len() >= 8, "{kind:?}: expected >= 8 compact hits: {one}");
        assert!(
            one_ev.iter().all(|e| e["framing"].as_array().unwrap().is_empty()),
            "{kind:?}: oneline mode must omit structured evidence[].framing: {one_ev:?}"
        );
        assert!(one_text.contains("[get m-"), "{kind:?}: {one_text}");
        assert!(
            one_text.contains("<<<MEMORY") && one_text.contains("MEMORY>>>"),
            "{kind:?}: {one_text}"
        );

        // 3. Zero-LLM `get --sketch` works on episodes and sessions, stays within budget, and is deterministic.
        let sk1 = f.agent("Get", json!({"refs": [ep_ref], "sketch": true, "sketch_chars": 260}));
        assert!(sk1["error"].is_null(), "{kind:?}: {sk1}");
        let ep_sketch = sk1["data"]["episodes"][0]["sketch"].as_str().unwrap();
        assert!(ep_sketch.chars().count() <= 260, "{kind:?}: {ep_sketch}");
        assert!(
            ep_sketch.contains("#0") && ep_sketch.contains("#4"),
            "{kind:?}: opening & closing missing: {ep_sketch}"
        );
        // Cached second call returns identical deterministic sketch.
        let sk2 = f.agent("Get", json!({"refs": [ep_ref], "sketch": true, "sketch_chars": 260}));
        assert_eq!(
            sk1["data"]["episodes"][0]["sketch"], sk2["data"]["episodes"][0]["sketch"],
            "{kind:?}"
        );

        let sess_sk = f.agent("Get", json!({"sessions": ["sess-sketch-1"], "sketch": true, "sketch_chars": 320}));
        assert!(sess_sk["error"].is_null(), "{kind:?}: {sess_sk}");
        let s_sketch = sess_sk["data"]["sessions"][0]["sketch"].as_str().unwrap();
        assert!(!s_sketch.is_empty() && s_sketch.chars().count() <= 320, "{kind:?}: {s_sketch}");
    });
}

#[test]
fn session_sketch_handles_episode_only_sessions_and_invalidates_on_retraction() {
    both(|kind| {
        let f = fx(kind);
        // Episode-only session (no extracted memories): sketch falls back to session episodes.
        let cap = f.call(
            &Caller::agent("agt", "dev_agt"),
            "Capture",
            json!({
                "meta": {"agent": "agt", "session": {"id": "sess-ep-only"}},
                "input": {
                    "events": [{
                        "at": "2026-03-02T10:00:00.000Z",
                        "episode": {
                            "messages": [
                                {"role": "user", "text": "Investigate TLS cert rotation on EU Office 02."},
                                {"role": "assistant", "text": "Confirmed SIGHUP reloads rustls acceptor cleanly."}
                            ]
                        }
                    }]
                }
            }),
        );
        assert!(cap["error"].is_null(), "{kind:?}: {cap}");
        let ep_sess = f.agent("Get", json!({"sessions": ["sess-ep-only"], "sketch": true, "sketch_chars": 320}));
        assert!(ep_sess["error"].is_null(), "{kind:?}: {ep_sess}");
        let sk = ep_sess["data"]["sessions"][0]["sketch"].as_str().unwrap_or("");
        assert!(
            sk.contains("TLS cert rotation"),
            "{kind:?}: expected episode-only session sketch: {ep_sess}"
        );

        // Session with memories: retracting a memory invalidates cached sketch via knowledge_revision.
        let m1 = f.call(
            &Caller::agent("agt", "dev_agt"),
            "Remember",
            json!({
                "meta": {"agent": "agt", "session": {"id": "sess-retract"}},
                "input": {"text": "Temporary staging port is 8443", "kind": "fact"}
            }),
        );
        let m1_ref = m1["data"]["written"][0]["ref"].as_str().unwrap().to_string();
        let before = f.agent("Get", json!({"sessions": ["sess-retract"], "sketch": true, "sketch_chars": 320}));
        assert!(
            before["data"]["sessions"][0]["sketch"].as_str().unwrap_or("").contains("8443"),
            "{kind:?}: {before}"
        );
        let fgt = f.call(
            &Caller::agent("agt", "dev_agt"),
            "Forget",
            json!({
                "meta": {"agent": "agt"},
                "input": {"refs": {"refs": [m1_ref]}, "reason": "obsolete"}
            }),
        );
        assert!(fgt["error"].is_null(), "{kind:?}: {fgt}");
        let after = f.agent("Get", json!({"sessions": ["sess-retract"], "sketch": true, "sketch_chars": 320}));
        assert!(
            after["data"]["sessions"][0]["sketch"].is_null(),
            "{kind:?}: retracted memory must not remain in cached session sketch: {after}"
        );
    });
}

#[test]
fn get_sketch_withholds_episodes_hidden_by_forget_person() {
    both(|kind| {
        let f = fx(kind);
        let mem = f.call(
            &Caller::agent("agt", "dev_agt"),
            "Remember",
            json!({
                "meta": {"agent": "agt"},
                "input": {
                    "text": "Zara Vance leads EU-02 compliance audits",
                    "kind": "fact",
                    "about": ["Zara Vance"],
                    "entity_kinds": {"Zara Vance": "person"}
                }
            }),
        );
        assert!(mem["error"].is_null(), "{kind:?}: {mem}");
        f.engine
            .drain(Some(&"agt".to_string()), Instant::now() + Duration::from_secs(30))
            .unwrap();
        let cap = f.call(
            &Caller::agent("agt", "dev_agt"),
            "Capture",
            json!({
                "meta": {"agent": "agt"},
                "input": {
                    "events": [{
                        "at": "2026-03-03T10:00:00.000Z",
                        "episode": {
                            "messages": [
                                {"role": "user", "author": {"name": "Zara Vance", "kind": "person"}, "text": "Zara Vance requested the audit report."},
                                {"role": "assistant", "text": "Sent the audit report to Zara Vance."}
                            ]
                        }
                    }]
                }
            }),
        );
        assert!(cap["error"].is_null(), "{kind:?}: {cap}");
        let ep_ref = cap["data"]["accepted"][0]["episode"].as_str().unwrap().to_string();

        let fgt = f.call(
            &Caller::admin("adm"),
            "Forget",
            json!({
                "meta": {"agent": "agt"},
                "input": {"person": {"person": "Zara Vance"}, "reason": "erasure"}
            }),
        );
        assert!(fgt["error"].is_null(), "{kind:?}: {fgt}");

        // Every message in the episode mentions Zara Vance, so `get --sketch` must withhold the
        // episode completely (not leak its envelope or sketch).
        let r = f.agent("Get", json!({"refs": [ep_ref], "sketch": true}));
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        assert!(
            r["data"]["episodes"].as_array().unwrap().is_empty(),
            "{kind:?}: fully hidden episode must be withheld by get --sketch: {r}"
        );
        assert!(!r["data"]["text"].as_str().unwrap_or("").contains("Zara"), "{kind:?}: {r}");

        // Purged episode (messages removed while `bytes > 0`): `get --sketch` must report
        // `purged: true`, `sketch: None`, `total_messages: 0`, and emit no SKETCH lines.
        let store = f.engine.store("agt").unwrap().unwrap();
        let mut w = store.write(WriteOpts::default()).unwrap();
        let purged_id = Uuid::parse("01900000-0000-7000-8000-000000000999").unwrap();
        let purged_ref = "e-0190000000".to_string();
        w.put_episode(&NewEpisode {
            episode: Episode {
                rid: EpisodeRid(0),
                id: purged_id,
                r#ref: purged_ref.clone(),
                session: None,
                trajectory: None,
                created_by: "dev_agt".into(),
                min_trust: agent_memory_core::model::enums::Trust::Person,
                bytes: 256,
                occurred_at: T0,
                recorded_at: T0,
                state: EpisodeState::Done,
                extracted_at: Some(T0),
            },
            messages: vec![],
        })
        .unwrap();
        w.commit().unwrap();
        let pr = f.agent("Get", json!({"refs": [purged_ref], "sketch": true}));
        assert!(pr["error"].is_null(), "{kind:?}: {pr}");
        let ep_out = &pr["data"]["episodes"][0];
        assert_eq!(ep_out["purged"], true, "{kind:?}: {pr}");
        assert_eq!(ep_out["total_messages"], 0, "{kind:?}: {pr}");
        assert!(ep_out["sketch"].is_null(), "{kind:?}: purged episode must have sketch: None: {pr}");
        assert!(!pr["data"]["text"].as_str().unwrap_or("").contains("SKETCH"), "{kind:?}: {pr}");
    });
}
