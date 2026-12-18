//! Bounded temporal corrections restore the prior eligible text on both stores.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const AGENT: &str = "agt_temporal_overlay";
const NOW: &str = "2026-03-10T12:00:00.000Z";
const DAY_1: &str = "2026-03-01T00:00:00.000Z";
const DAY_2: &str = "2026-03-02T00:00:00.000Z";
const DAY_3: &str = "2026-03-03T00:00:00.000Z";
const DAY_5: &str = "2026-03-05T00:00:00.000Z";
const DAY_6: &str = "2026-03-06T00:00:00.000Z";
const DAY_7: &str = "2026-03-07T00:00:00.000Z";

struct Fx {
    engine: Engine,
    _clock: Arc<VirtualClock>,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let clock = Arc::new(VirtualClock::new(agent_memory_core::proto::time::parse_ms(NOW).unwrap()));
    let engine = Engine::open(EngineConfig::default(), inst.backend, clock.clone(), Arc::new(SeqIds::new(31)));
    let f = Fx {
        engine,
        _clock: clock,
        _dir: inst.dir,
    };
    let created = f.admin(
        "AgentCreate",
        json!({}),
        json!({"agent_id": AGENT, "display_name": "Temporal Overlay"}),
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
        let out = self.call(&Caller::admin("adm_temporal_overlay"), method, meta, input);
        assert!(out["error"].is_null(), "{method}: {out}");
        out["data"].clone()
    }

    fn remember(&self, input: Value) -> String {
        let out = self.admin("Remember", json!({}), input);
        out["written"][0]["ref"].as_str().expect("written ref").to_owned()
    }

    fn recall_texts(&self, query: &str, as_of: &str) -> Vec<String> {
        self.recall_texts_at(query, as_of, None)
    }

    fn recall_texts_at(&self, query: &str, as_of: &str, revision: Option<u64>) -> Vec<String> {
        let mut input = json!({"query": query, "as_of": as_of, "k": 50, "max_tokens": 8000});
        if let Some(revision) = revision {
            input["known_at_revision"] = json!(revision);
        }
        let out = self.call(
            &Caller::agent(AGENT, "dev_temporal_overlay"),
            "Recall",
            json!({"agent": AGENT}),
            input,
        );
        assert!(out["error"].is_null(), "Recall at {as_of}: {out}");
        out["data"]["memories"]
            .as_array()
            .expect("recall memories")
            .iter()
            .filter_map(|m| m["text"].as_str().map(str::to_owned))
            .collect()
    }

    fn settle(&self) {
        self.engine
            .drain(Some(&AGENT.to_string()), Instant::now() + Duration::from_secs(30))
            .unwrap();
    }

    fn purge_ref(&self, r: &str) {
        self.admin(
            "Forget",
            json!({}),
            json!({"purge": true, "reason": "temporal overlay purge", "refs": {"refs": [r]}}),
        );
    }
}

fn assert_overlay(f: &Fx, query: &str, old: &str, replacement: &str) {
    let day2 = f.recall_texts(query, DAY_2);
    assert!(
        day2.iter().any(|text| text.contains(old)),
        "day 2 should include prior value: {day2:?}"
    );
    assert!(
        !day2.iter().any(|text| text.contains(replacement)),
        "day 2 should exclude correction: {day2:?}"
    );

    let day3 = f.recall_texts(query, DAY_3);
    assert!(
        day3.iter().any(|text| text.contains(replacement)),
        "day 3 should include correction: {day3:?}"
    );
    assert!(
        !day3.iter().any(|text| text.contains(old)),
        "day 3 should exclude prior value: {day3:?}"
    );

    let day5 = f.recall_texts(query, DAY_5);
    assert!(
        day5.iter().any(|text| text.contains(old)),
        "day 5 should restore prior value: {day5:?}"
    );
    assert!(
        !day5.iter().any(|text| text.contains(replacement)),
        "day 5 should exclude expired correction: {day5:?}"
    );
}

#[test]
fn an_explicit_bounded_replacement_restores_the_original_value_and_purge_removes_it() {
    both(|kind| {
        let f = fx(kind);
        let old = "The Widget deployment code is Cedar Quay.";
        let replacement = "The Widget deployment code is temporarily Quartz Quay.";
        let original_ref = f.remember(json!({"text": old, "valid_from": DAY_1}));
        f.remember(json!({
            "text": replacement,
            "replaces": original_ref,
            "valid_from": DAY_3,
            "valid_to": DAY_5
        }));
        f.settle();

        assert_overlay(&f, "Widget deployment code", "Cedar Quay", "Quartz Quay");

        f.purge_ref(&original_ref);
        let after_purge = f.recall_texts("Widget deployment code", DAY_5);
        assert!(
            !after_purge.iter().any(|text| text.contains("Cedar Quay")),
            "purged source must not restore: {after_purge:?}"
        );
    });
}

fn triple(text: &str, object: &str, from: &str, to: Option<&str>) -> Value {
    let mut v = json!({
        "text": text,
        "triple": {"subject": "Iris", "predicate": "LIVES_IN", "object": object},
        "valid_from": from
    });
    if let Some(to) = to {
        v["valid_to"] = json!(to);
    }
    v
}

fn lives_in_correction(kind: BackendKind, reverse: bool) {
    let f = fx(kind);
    let old_text = "Iris lives in Cedar Quay.";
    let replacement_text = "Iris lives in Quartz Quay.";
    let old = triple(old_text, "Cedar Quay", DAY_1, None);
    let corrected = triple(replacement_text, "Quartz Quay", DAY_3, Some(DAY_5));
    if reverse {
        f.remember(corrected);
        f.remember(old);
    } else {
        f.remember(old);
        f.remember(corrected);
    }
    f.settle();
    assert_overlay(&f, "Iris lives in", "Cedar Quay", "Quartz Quay");
}

#[test]
fn bounded_lives_in_correction_restores_prior_value_in_either_submission_order() {
    both(|kind| {
        lives_in_correction(kind, false);
        lives_in_correction(kind, true);
    });
}

#[test]
fn overlapping_corrections_keep_the_same_timeline_in_every_submission_order() {
    both(|kind| {
        let originals = [
            ("Iris lives in Cedar Quay.", "Cedar Quay", DAY_1, None),
            ("Iris lives in Quartz Quay.", "Quartz Quay", DAY_3, Some(DAY_7)),
            ("Iris lives in Amber Quay.", "Amber Quay", DAY_5, Some(DAY_6)),
        ];
        let orders = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
        for order in orders {
            let f = fx(kind);
            let mut refs = [String::new(), String::new(), String::new()];
            for idx in order {
                let (text, object, start, end) = originals[idx];
                refs[idx] = f.remember(triple(text, object, start, end));
                f.settle();
            }
            for (at, idx) in [(DAY_1, 0), (DAY_3, 1), (DAY_5, 2), (DAY_6, 1), (DAY_7, 0)] {
                assert_eq!(
                    f.recall_texts("Iris lives in", at),
                    vec![originals[idx].0.to_owned()],
                    "incorrect timeline for order {order:?} at {at}"
                );
            }
            f.purge_ref(&refs[1]);
            for at in [DAY_3, DAY_6] {
                assert!(
                    !f.recall_texts("Iris lives in", at).iter().any(|text| text == originals[1].0),
                    "purged assertion survived for order {order:?} at {at}"
                );
            }
        }
    });
}

#[test]
fn older_knowledge_keeps_the_previous_interval_until_the_assertion_is_purged() {
    both(|kind| {
        let f = fx(kind);
        let original = "Iris lives in Cedar Quay.";
        let backfill = "Iris lives in Quartz Quay.";
        let original_ref = f.remember(triple(original, "Cedar Quay", DAY_1, None));
        f.settle();
        f.remember(triple("Iris lives in Amber Quay.", "Amber Quay", DAY_5, Some(DAY_6)));
        f.settle();
        let store = f.engine.store(AGENT).unwrap().unwrap();
        let before_backfill = store.read().unwrap().knowledge_revision().unwrap().0;
        let explicit = f.call(
            &Caller::agent(AGENT, "dev_temporal_overlay"),
            "Recall",
            json!({"agent": AGENT}),
            json!({"query": "Iris lives in", "as_of": DAY_6, "known_at_revision": before_backfill}),
        );
        assert_eq!(explicit["data"]["memories"][0]["text"], original);
        assert!(explicit["meta"]["degraded"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d == "historical_assertions"));

        f.remember(triple(backfill, "Quartz Quay", DAY_3, Some(DAY_7)));
        f.settle();
        assert_eq!(f.recall_texts("Iris lives in", DAY_6), vec![backfill.to_owned()]);
        assert_eq!(
            f.recall_texts_at("Iris lives in", DAY_6, Some(before_backfill)),
            vec![original.to_owned()]
        );

        f.purge_ref(&original_ref);
        assert!(f.recall_texts_at("Iris lives in", DAY_6, Some(before_backfill)).is_empty());
        assert!(f.recall_texts("Iris lives in", DAY_7).is_empty());
    });
}
