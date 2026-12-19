//! Black-box regressions for grounded property support and temporal recall.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const AGENT: &str = "agt_evidence_time";
const NOW: &str = "2026-03-10T12:00:00.000Z";

struct Fx {
    engine: Engine,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let mut engine = Engine::open(
        EngineConfig::default(),
        inst.backend,
        Arc::new(VirtualClock::new(agent_memory_core::proto::time::parse_ms(NOW).unwrap())),
        Arc::new(SeqIds::new(81)),
    );
    if let Ok(Some(v)) = agent_memory_testkit::load_verifier() {
        engine = engine.with_verifier(v);
    }
    let f = Fx { engine, _dir: inst.dir };
    let created = f.admin(
        "AgentCreate",
        json!({}),
        json!({"agent_id": AGENT, "display_name": "Evidence time"}),
    );
    assert!(created["error"].is_null(), "{created}");
    f
}

fn both(f: impl Fn(BackendKind)) {
    f(BackendKind::Memory);
    f(BackendKind::Sqlite);
}

impl Fx {
    fn call(&self, caller: &Caller, method: &str, meta: Value, input: Value) -> Value {
        self.engine
            .handle_json(caller, method, &json!({"meta": meta, "input": input}).to_string())
            .to_amp_json()
            .to_value()
    }

    fn admin(&self, method: &str, mut meta: Value, input: Value) -> Value {
        if !meta.is_object() {
            meta = json!({});
        }
        if method != "AgentCreate" {
            meta["agent"] = json!(AGENT);
        }
        let out = self.call(&Caller::admin("adm_evidence_time"), method, meta, input);
        assert!(out["error"].is_null(), "{method}: {out}");
        out["data"].clone()
    }

    fn remember(&self, text: &str, valid_from: &str) -> String {
        self.admin("Remember", json!({}), json!({"text": text, "valid_from": valid_from}))["written"][0]["ref"]
            .as_str()
            .expect("memory ref")
            .to_owned()
    }

    fn event(&self, text: &str, valid_from: &str) -> String {
        self.admin("Remember", json!({}), json!({"kind":"event", "text":text, "valid_from":valid_from}))["written"][0]["ref"]
            .as_str()
            .expect("event ref")
            .to_owned()
    }

    fn home(&self, town: &str, valid_from: &str) {
        self.admin(
            "Remember",
            json!({}),
            json!({
                "text":format!("Nora is based in {town}."),
                "triple":{"subject":"Nora","predicate":"LIVES_IN","object":town},
                "valid_from":valid_from
            }),
        );
    }

    fn settle(&self) {
        self.engine
            .drain(Some(&AGENT.to_string()), Instant::now() + Duration::from_secs(30))
            .unwrap();
    }

    fn recall(&self, query: &str, extra: Value) -> Value {
        let mut input = json!({"query": query, "k": 20, "max_tokens": 2000});
        for (k, v) in extra.as_object().unwrap() {
            input[k] = v.clone();
        }
        let response = self.call(
            &Caller::agent(AGENT, "dev_evidence_time"),
            "Recall",
            json!({"agent": AGENT, "render": "text"}),
            input,
        );
        assert!(response["error"].is_null(), "{response}");
        response
    }

    fn add_rule(&self, text: &str) {
        self.admin(
            "RuleAdd",
            json!({}),
            json!({"rule": {
                "text": text, "target": "All_Requests", "polarity": "require", "scope": "always"
            }}),
        );
    }
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn absent_property_does_not_borrow_a_near_match_but_supported_followup_does() {
    both(|kind| {
        let f = fx(kind);
        f.remember(
            "Mira's bicycle is a blue touring bike. Her camera costs 240 dollars.",
            "2026-03-01T00:00:00Z",
        );
        f.settle();
        let absent = f.recall("What does Mira's bicycle cost?", json!({}));
        assert_eq!(absent["data"]["answer_status"], "abstain", "{kind:?}: {absent}");
        assert!(!absent["data"]["text"].as_str().unwrap_or("").contains("240"), "{kind:?}: {absent}");
        assert!(!absent["data"]["memories"].to_string().contains("240"), "{kind:?}: {absent}");

        f.remember("Mira's bicycle costs 880 dollars.", "2026-03-02T00:00:00Z");
        f.settle();
        let present = f.recall("How much does Mira's bicycle cost?", json!({}));
        assert!(
            present["data"]["text"].as_str().unwrap_or("").contains("880"),
            "{kind:?}: {present}"
        );
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn a_shared_service_requires_the_same_subject_at_both_dates() {
    both(|kind| {
        let f = fx(kind);
        let first = f.event("The Cedar station began service.", "2026-03-01T00:00:00Z");
        f.event("The Elm station ended service.", "2026-03-02T00:00:00Z");
        let q = "How many days between the Cedar station beginning and ending service?";
        f.settle();
        let absent = f.recall(q, json!({}));
        assert_eq!(absent["data"]["answer_status"], "abstain", "{kind:?}: {absent}");
        assert!(absent["data"]["event_span"].is_null());

        let last = f.event("The Cedar station ended service.", "2026-03-05T00:00:00Z");
        f.settle();
        let out = f.recall(q, json!({}));
        let span = &out["data"]["event_span"];
        assert_eq!(span["first_ref"], first, "{kind:?}: {out}");
        assert_eq!(span["last_ref"], last, "{kind:?}: {out}");
        assert_eq!(span["calendar_days"], 4, "{kind:?}: {out}");
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn ordered_events_return_references_and_calendar_day_difference() {
    both(|kind| {
        let f = fx(kind);
        let first = f.event("The Alder bridge opened to traffic.", "2026-03-02T23:59:00Z");
        let last = f.event("The Alder bridge closed for repairs.", "2026-03-06T00:01:00Z");
        f.settle();
        let out = f.recall(
            "How many days passed between the Alder bridge opening and closing?",
            json!({"as_of": NOW}),
        );
        assert!(out["error"].is_null(), "{kind:?}: {out}");
        let span = &out["data"]["event_span"];
        assert_eq!(span["calendar_days"], 4, "{kind:?}: {out}");
        assert_eq!(span["first_ref"], first, "{kind:?}: {out}");
        assert_eq!(span["last_ref"], last, "{kind:?}: {out}");
        assert_ne!(span["first_ref"], span["last_ref"], "{kind:?}: {out}");
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn relative_day_uses_request_as_of_and_unavailable_endpoint_abstains() {
    both(|kind| {
        let f = fx(kind);
        f.event("The North lot gate was locked.", "2026-03-09T08:00:00Z");
        f.event("The North lot gate was unlocked.", "2026-03-10T08:00:00Z");
        f.settle();
        let yesterday = f.recall(
            "What happened to the North lot gate yesterday?",
            json!({"as_of": "2026-03-10T00:00:00Z"}),
        );
        assert!(
            yesterday["data"]["text"].as_str().unwrap_or("").contains("locked"),
            "{kind:?}: {yesterday}"
        );
        assert!(
            yesterday["data"]["text"].as_str().unwrap_or("").contains("unlocked") == false,
            "{kind:?}: {yesterday}"
        );

        assert!(
            !yesterday["data"]["text"].as_str().unwrap_or("").contains("unlocked"),
            "{yesterday}"
        );
        let span = f.recall(
            "How many days between the North lot gate being locked and the observatory reopening?",
            json!({"as_of": NOW}),
        );
        assert!(span["data"]["event_span"].is_null(), "{kind:?}: {span}");
        assert_eq!(span["data"]["answer_status"], "abstain", "{kind:?}: {span}");
        assert!(
            !span["data"]["text"].as_str().unwrap_or("").contains("North lot"),
            "{kind:?}: {span}"
        );
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn incomplete_pair_never_leaks_one_endpoint_at_small_k_or_token_budget() {
    both(|kind| {
        let f = fx(kind);
        let first = f.event("The Cedar station began service.", "2026-03-01T00:00:00Z");
        let last = f.event("The Cedar station ended service.", "2026-03-05T00:00:00Z");
        f.settle();
        for limits in [json!({"k": 1}), json!({"max_tokens": 1})] {
            let out = f.recall("How many days between the Cedar station beginning and ending service?", limits);
            assert!(out["data"]["event_span"].is_null(), "{kind:?}: {out}");
            assert_eq!(out["data"]["answer_status"], "abstain", "{kind:?}: {out}");
            assert!(
                !out["data"]["text"].as_str().unwrap_or("").contains("Cedar station"),
                "{kind:?}: {out}"
            );
            let included = out["data"]["memories"].to_string();
            assert!(!included.contains(&first) && !included.contains(&last), "{kind:?}: {out}");
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn abstention_has_no_rendered_or_typed_fact_and_mandatory_rules_survive() {
    both(|kind| {
        let f = fx(kind);
        let rule = "Always verify the emergency contact before changing an account.";
        f.add_rule(rule);
        f.remember("Ravi's passport is stored in the blue cabinet.", "2026-03-01T00:00:00Z");
        f.settle();
        let out = f.recall("What is Ravi's passport expiration date?", json!({"k": 1, "max_tokens": 1}));
        assert!(out["error"].is_null(), "{kind:?}: {out}");
        assert!(
            !out["data"]["text"].as_str().unwrap_or("").contains("blue cabinet"),
            "{kind:?}: {out}"
        );
        assert!(!out["data"]["memories"].to_string().contains("blue cabinet"), "{kind:?}: {out}");
        assert!(out["data"]["rules"].to_string().contains(rule), "{kind:?}: {out}");
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn effective_residence_and_known_revision_are_independent_clocks() {
    both(|kind| {
        let f = fx(kind);
        f.home("Pine Harbor", "2026-03-01T00:00:00Z");
        f.settle();
        let store = f.engine.store(AGENT).unwrap().unwrap();
        let earlier_revision = store.read().unwrap().knowledge_revision().unwrap().0;
        f.home("Maple Ridge", "2026-03-05T00:00:00Z");
        f.settle();
        let as_of = "2026-03-07T00:00:00Z";
        let current = f.recall("Where does Nora live?", json!({"as_of": as_of,"about":["Nora"]}));
        assert!(!current.to_string().contains("Pine Harbor"), "{current}");
        let earlier = f.recall("Where did Nora live?", json!({"as_of":"2026-03-04T00:00:00Z","about":["Nora"]}));
        assert!(earlier["data"]["text"].as_str().unwrap_or("").contains("Pine Harbor"), "{earlier}");
        assert!(!earlier.to_string().contains("Maple Ridge"), "{earlier}");
        assert!(
            current["data"]["text"].as_str().unwrap_or("").contains("Maple Ridge"),
            "{kind:?}: {current}"
        );
        let historical = f.recall(
            "Where did Nora live?",
            json!({"as_of": as_of, "known_at_revision": earlier_revision, "about":["Nora"]}),
        );
        assert!(
            historical["data"]["text"].as_str().unwrap_or("").contains("Pine Harbor"),
            "{kind:?}: {historical}"
        );
        assert!(!historical.to_string().contains("Maple Ridge"), "{kind:?}: {historical}");
    });
}
#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn an_observation_about_another_owner_cannot_supply_a_missing_price() {
    both(|kind| {
        let f = fx(kind);
        f.admin(
            "Remember",
            json!({}),
            json!({"about":["Nora"],"text":"Nora repaired the desk lamp. Mara’s desk lamp price is $24."}),
        );
        f.settle();
        let out = f.recall("What is the price of Nora’s desk lamp?", json!({"about":["Nora"]}));
        assert_eq!(out["data"]["answer_status"], "abstain", "{kind:?}: {out}");
        assert!(!out["data"]["text"].as_str().unwrap().contains("$24"));
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn incompatible_prices_survive_a_single_result_limit_as_uncertainty() {
    both(|kind| {
        let f = fx(kind);
        for amount in [24, 36] {
            f.admin(
                "Remember",
                json!({}),
                json!({"about":["Nora"],"text":format!("Nora’s desk lamp price is ${amount}.")}),
            );
        }
        f.settle();
        for k in [1, 2] {
            let out = f.recall("What is the price of Nora’s desk lamp?", json!({"about":["Nora"],"k":k}));
            assert_eq!(out["data"]["answer_status"], "conflict", "{kind:?}: {out}");
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn detail_proof_has_to_reach_the_caller_and_fit_the_budget() {
    both(|kind| {
        let f = fx(kind);
        f.admin(
            "Remember",
            json!({}),
            json!({"about":["Nora"],"text":"Nora cataloged the desk lamp.","detail":"Nora’s desk lamp price is $24."}),
        );
        f.settle();
        let q = "What is the price of Nora’s desk lamp?";
        let out = f.recall(q, json!({"about":["Nora"]}));
        assert_eq!(out["data"]["answer_status"], "answerable", "{kind:?}: {out}");
        assert!(out["data"]["memories"][0]["detail"].as_str().unwrap().contains("$24"));
        assert!(out["data"]["text"].as_str().unwrap().contains("$24"));
        let cut = f.recall(q, json!({"about":["Nora"],"max_tokens":5}));
        assert_eq!(cut["data"]["answer_status"], "abstain", "{kind:?}: {cut}");
        assert!(!cut["data"].to_string().contains("$24"));
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn interval_requires_at_least_one_visible_channel() {
    both(|kind| {
        let f = fx(kind);
        let first = f.event("The Alder bridge opened to traffic.", "2026-03-02T23:59:00Z");
        let last = f.event("The Alder bridge closed for repairs.", "2026-03-06T00:01:00Z");
        f.settle();
        let q = "How many days passed between the Alder bridge opening and closing?";
        let text_only = f.recall(q, json!({"include":{"memories":false}}));
        let rendered = text_only["data"]["text"].as_str().unwrap();
        assert!(rendered.contains(&first) && rendered.contains(&last) && rendered.contains("4 UTC calendar days"));
        assert!(text_only["data"]["event_span"].is_null());
        let none = f.call(
            &Caller::agent(AGENT, "dev_evidence_time"),
            "Recall",
            json!({"agent":AGENT,"render":"none"}),
            json!({"query":q,"include":{"memories":false}}),
        );
        assert_eq!(none["data"]["answer_status"], "abstain", "{kind:?}: {none}");
        assert!(!none["data"].to_string().contains(&first));
        assert!(!none["data"].to_string().contains(&last));
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn an_alias_acquired_later_cannot_change_a_pinned_residence() {
    both(|kind| {
        let f = fx(kind);
        f.home("Oakview", "2026-03-01T00:00:00Z");
        f.settle();
        let q = "Where does Nora live?";
        let revision = f.recall(q, json!({}))["data"]["knowledge_revision"].clone();
        let before = f.recall(q, json!({"about":["Nora"],"known_at_revision":revision}));
        assert_eq!(before["data"]["answer_status"], "answerable", "{kind:?}: {before}");
        f.admin(
            "EntityLink",
            json!({}),
            json!({"name":"A different person", "kind":"person","identity":"example:staff/763","aliases":["Nora"]}),
        );
        f.settle();
        let after = f.recall(q, json!({"about":["Nora"],"known_at_revision":revision}));
        assert_eq!(before["data"]["memories"], after["data"]["memories"], "{kind:?}: {after}");
        assert_eq!(after["data"]["answer_status"], "answerable");
        let now = f.recall(q, json!({"about":["Nora"]}));
        assert_eq!(now["data"]["answer_status"], "ambiguous", "{kind:?}: {now}");
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn the_object_of_a_directed_claim_does_not_inherit_the_subjects_state() {
    both(|kind| {
        let f = fx(kind);
        f.home("Oakview", "2026-03-01T00:00:00Z");
        f.settle();
        let backwards = f.recall("Where does Oakview live?", json!({"about":["Oakview"]}));
        assert_eq!(backwards["data"]["answer_status"], "abstain", "{kind:?}: {backwards}");
        let wrong = f.recall("Where does Nora work?", json!({"about":["Nora"]}));
        assert_eq!(wrong["data"]["answer_status"], "abstain", "{kind:?}: {wrong}");
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn an_unlinked_revision_can_use_its_own_name_but_no_future_alias_or_value() {
    both(|kind| {
        let f = fx(kind);
        f.home("Oakview", "2026-03-01T00:00:00Z");
        let question = "Which town should we use as Nora's home address?";
        let revision = f.recall(question, json!({"about":["Nora"]}))["data"]["knowledge_revision"].clone();
        assert!(!revision.is_null());
        let pinned = |name| f.recall(question, json!({"about":[name],"known_at_revision":revision}));
        let check = || {
            let old = pinned("Nora");
            assert_eq!(old["data"]["answer_status"], "answerable", "{kind:?}: {old}");
            assert!(old["data"]["text"].as_str().unwrap().contains("Oakview"));
            assert!(!old["data"].to_string().contains("Newhaven"));
            assert_eq!(pinned("Nori")["data"]["answer_status"], "abstain");
        };
        check();
        f.home("Newhaven", "2026-03-02T00:00:00Z");
        f.settle();
        f.admin(
            "EntityLink",
            json!({}),
            json!({"name":"Nora","kind":"person","identity":"example:staff/244","aliases":["Nori"]}),
        );
        check();
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn an_incoming_relation_can_be_asked_by_its_predicate_when_the_gist_is_inflected() {
    both(|kind| {
        let f = fx(kind);
        let source = f.admin(
            "Remember",
            json!({}),
            json!({"text":"Paula built the Cedar Pavilion.","triple":{"subject":"Paula","predicate":"BUILDS","object":"Cedar Pavilion"}}),
        );
        f.settle();
        let reply = f.recall("Who builds Cedar Pavilion?", json!({}));
        assert_eq!(reply["data"]["answer_status"], "answerable", "{kind:?}: {reply}");
        assert_eq!(reply["data"]["memories"][0]["ref"], source["written"][0]["ref"]);
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn raw_events_can_jointly_supply_an_aggregate_without_materializing_an_answer() {
    both(|kind| {
        let f = fx(kind);
        let a = f.event(
            "I visited the pottery workshop on Monday. Admission cost 18 euros.",
            "2026-03-02T18:00:00Z",
        );
        let b = f.event(
            "I visited the pottery workshop again on Friday. Clay cost 12 euros.",
            "2026-03-06T12:00:00Z",
        );
        f.settle();
        for q in [
            "How many times did I visit the pottery workshop?",
            "What was the total cost of admission and clay at the pottery workshop?",
        ] {
            let result = f.recall(q, json!({}));
            assert_eq!(result["data"]["answer_status"], "answerable", "{kind:?}: {result}");
            let ids = result["data"]["memories"].to_string();
            assert!(ids.contains(&a) && ids.contains(&b), "{kind:?}: {result}");
            assert!(result["data"]["event_span"].is_null());
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn a_date_in_a_later_observation_can_answer_a_question_about_an_earlier_month() {
    both(|kind| {
        let f = fx(kind);
        let source = f.event(
            "The first regatta event in February took place on February 9.",
            "2026-03-01T10:00:00Z",
        );
        f.settle();
        let reply = f.recall("What was the date of the first regatta event in February?", json!({}));
        assert_eq!(reply["data"]["memories"][0]["ref"], source, "{kind:?}: {reply}");
        assert!(reply["data"]["event_span"].is_null());
    });
}
