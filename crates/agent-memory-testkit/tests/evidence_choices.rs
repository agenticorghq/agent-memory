//! Public API checks for contextual choices, disagreements, and uncertain intervals.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const AGENT: &str = "agt_evidence_choices";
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
        Arc::new(SeqIds::new(91)),
    );
    if let Ok(Some(v)) = agent_memory_testkit::load_verifier() {
        engine = engine.with_verifier(v);
    }
    let f = Fx { engine, _dir: inst.dir };
    f.admin(
        "AgentCreate",
        json!({}),
        json!({"agent_id":AGENT,"display_name":"Evidence choices"}),
    );
    f
}
fn both(f: impl Fn(BackendKind)) {
    f(BackendKind::Memory);
    f(BackendKind::Sqlite);
}
impl Fx {
    fn call(&self, caller: &Caller, method: &str, meta: Value, input: Value) -> Value {
        self.engine
            .handle_json(caller, method, &json!({"meta":meta,"input":input}).to_string())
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
        let out = self.call(&Caller::admin("adm_evidence_choices"), method, meta, input);
        assert!(out["error"].is_null(), "{method}: {out}");
        out["data"].clone()
    }
    fn remember(&self, text: &str, valid_from: &str) {
        self.admin("Remember", json!({}), json!({"text":text,"valid_from":valid_from,"about":["Jo"]}));
    }
    fn settle(&self) {
        self.engine
            .drain(Some(&AGENT.to_string()), Instant::now() + Duration::from_secs(30))
            .unwrap();
    }
    fn recall(&self, q: &str, extra: Value) -> Value {
        let mut input = json!({"query":q,"about":["Jo"],"k":20,"max_tokens":2000});
        for (k, v) in extra.as_object().unwrap() {
            input[k] = v.clone();
        }
        let out = self.call(
            &Caller::agent(AGENT, "dev_evidence_choices"),
            "Recall",
            json!({"agent":AGENT,"render":"text"}),
            input,
        );
        assert!(out["error"].is_null(), "{out}");
        out
    }
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn alternatives_require_a_qualified_choice_and_same_owner_property_evidence() {
    both(|kind| {
        let f = fx(kind);
        f.remember(
            "For the spring retreat, Jo booked Cedar Hall for the studio.",
            "2026-03-01T00:00:00Z",
        );
        f.remember(
            "For the winter retreat, Jo booked Birch Loft for the studio.",
            "2026-03-02T00:00:00Z",
        );
        f.settle();
        let open = f.recall("Where did Jo book the studio retreat?", json!({}));
        assert_eq!(open["data"]["answer_status"], "ambiguous", "{kind:?}: {open}");
        let cut = f.recall("Where did Jo book the studio retreat?", json!({"k":1}));
        assert_eq!(cut["data"]["answer_status"], "ambiguous", "{kind:?}: {cut}");
        assert!(!cut["data"].to_string().contains("Cedar Hall") && !cut["data"].to_string().contains("Birch Loft"));
        let rendered = open["data"]["text"].as_str().unwrap();
        assert!(
            rendered.contains("Cedar Hall") && rendered.contains("Birch Loft"),
            "{kind:?}: {open}"
        );
        let chosen = f.recall("Where did Jo book the winter studio retreat?", json!({}));
        assert_eq!(chosen["data"]["answer_status"], "answerable", "{kind:?}: {chosen}");
        assert!(
            chosen["data"]["text"].as_str().unwrap().contains("Birch Loft"),
            "{kind:?}: {chosen}"
        );
        f.remember(
            "Lee's studio retreat budget is 900 dollars; Jo's venue choice is not recorded.",
            "2026-03-03T00:00:00Z",
        );
        f.settle();
        let absent = f.recall("What was Jo's studio retreat budget?", json!({}));
        assert_eq!(absent["data"]["answer_status"], "abstain", "{kind:?}: {absent}");
        assert!(!absent["data"].to_string().contains("900"), "{kind:?}: {absent}");
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn aligned_competing_reports_conflict_while_compatible_controls_do_not() {
    both(|kind| {
        let f = fx(kind);
        f.remember(
            "Signed report: Jo's studio retreat budget was twenty four hundred dollars.",
            "2026-03-01T00:00:00Z",
        );
        f.remember(
            "Signed report: Jo's studio retreat budget was thirty six hundred dollars.",
            "2026-03-02T00:00:00Z",
        );
        f.settle();
        let out = f.recall("What was Jo's studio retreat budget?", json!({}));
        assert_eq!(out["data"]["answer_status"], "conflict", "{kind:?}: {out}");
        let cut = f.recall("What was Jo's studio retreat budget?", json!({"k":1}));
        assert_eq!(cut["data"]["answer_status"], "conflict", "{kind:?}: {cut}");
        assert!(!cut["data"].to_string().contains("hundred"));
        assert!(
            out["data"].to_string().contains("twenty four hundred") && out["data"].to_string().contains("thirty six hundred"),
            "{kind:?}: {out}"
        );
        let g = fx(kind);
        g.remember(
            "Signed report: Jo's studio retreat began at 9:00 and cost twenty four hundred dollars.",
            "2026-03-01T00:00:00Z",
        );
        g.remember(
            "Signed report: Jo's studio retreat ended at 11:00; its budget was twenty four hundred dollars.",
            "2026-03-02T00:00:00Z",
        );
        g.settle();
        let compatible = g.recall("What was Jo's studio retreat budget?", json!({}));
        assert_ne!(compatible["data"]["answer_status"], "conflict", "{kind:?}: {compatible}");
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn uncertain_interval_keeps_both_observations_and_no_arithmetic_or_partial_pack() {
    both(|kind| {
        let f = fx(kind);
        for (text, date) in [
            ("Jo repaired the telescope.", "2026-03-02T00:00:00Z"),
            ("Jo dispatched the lens.", "2026-03-06T00:00:00Z"),
        ] {
            f.admin(
                "Remember",
                json!({}),
                json!({"kind":"event","about":["Jo"],"text":text,"valid_from":date}),
            );
        }
        f.settle();
        let q = "How many days passed between mending the telescope and sending the lens?";
        let out = f.recall(q, json!({"kinds":["event"]}));
        assert!(out["data"]["event_span"].is_null(), "{kind:?}: {out}");
        assert!(
            out["meta"]["warnings"].to_string().contains("event_span_unverified"),
            "{kind:?}: {out}"
        );
        let text = out["data"]["text"].as_str().unwrap();
        assert!(
            text.contains("unverified") && text.contains("telescope") && text.contains("lens"),
            "{kind:?}: {out}"
        );
        assert!(!text.contains("UTC calendar"), "{kind:?}: {out}");
        assert_eq!(out["data"]["memories"].as_array().unwrap().len(), 2);
        for limits in [json!({"k":1}), json!({"max_tokens":1})] {
            let cut = f.recall(q, limits);
            assert_eq!(cut["data"]["answer_status"], "abstain", "{kind:?}: {cut}");
            assert!(cut["data"]["event_span"].is_null(), "{kind:?}: {cut}");
            assert!(!cut["meta"]["warnings"].to_string().contains("event_span_unverified"));
            assert!(
                !cut["data"].to_string().contains("telescope") && !cut["data"].to_string().contains("dispatched"),
                "{kind:?}: {cut}"
            );
        }
    });
}
