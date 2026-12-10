//! Round 22 P1b closeout, item 4: `reflect` in record mode (interfaces §8.5): a lesson becomes a
//! `lesson` memory with its self-report, linked to its evidence (`DERIVED_FROM` and `EXEMPLIFIES`),
//! `helped` refs get a use event, `misled` and `irrelevant` ones add no activation; without a
//! lesson the self-report goes to the evidence; `core` is `unsupported`; without arguments the
//! prompt offers the session's salient memories no reflection cites yet (C5).
#![forbid(unsafe_code)]

use std::sync::Arc;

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
            json!({"meta": {"agent": "agt", "session": {"id": "s1"}}, "input": input}),
        )
    }

    fn remember(&self, text: &str) -> String {
        let r = self.agent("Remember", json!({"text": text, "kind": "fact"}));
        assert!(r["error"].is_null(), "{r}");
        r["data"]["written"][0]["ref"].as_str().unwrap().to_string()
    }

    fn store(&self) -> Arc<dyn Store> {
        self.engine.store("agt").unwrap().unwrap()
    }

    fn rid(&self, r: &str) -> MemRid {
        self.store().read().unwrap().by_ref(r).unwrap()[0]
    }
}

fn both(test: fn(BackendKind)) {
    test(BackendKind::Memory);
    test(BackendKind::SqliteNormal);
}

#[test]
fn a_lesson_is_a_memory_linked_to_its_evidence_and_the_feedback_is_applied() {
    both(|kind| {
        let f = fx(kind);
        let (e1, e2) = (
            f.remember("The staging deploy failed on the rounding test"),
            f.remember("The rounding test is flaky on macOS"),
        );
        let (helped, misled, noise) = (
            f.remember("Run billing tests with one thread"),
            f.remember("Rounding is half-up everywhere"),
            f.remember("Lunch is at noon"),
        );
        let r = f.agent(
            "Reflect",
            json!({"outcome": "success", "felt": "joy", "intensity": 0.6,
                   "lesson": "Run the billing tests with RUST_TEST_THREADS=1 on macOS; rounding state leaks between threads",
                   "from": [e1, e2], "helped": [helped], "misled": [misled], "irrelevant": [noise]}),
        );
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        let lesson = r["data"]["lesson"]["ref"].as_str().unwrap().to_string();
        assert!(lesson.starts_with("m-"), "{kind:?}");
        assert_eq!(r["data"]["feedback_applied"], 3, "{kind:?}");
        assert!(r["data"]["text"].as_str().unwrap().contains(&lesson), "{kind:?}");
        let store = f.store();
        let rd = store.read().unwrap();
        let lrid = f.rid(&lesson);
        let m = rd.memories(&[lrid]).unwrap().remove(0);
        assert_eq!(
            m.stored_kind,
            agent_memory_core::model::enums::StoredKind::Procedure,
            "{kind:?}: a lesson"
        );
        // The self-report of the reflection is the lesson's.
        let sigs = rd.signals_in(&[lrid]).unwrap();
        assert!(
            sigs.iter()
                .any(|s| s.channel == "self_report" && s.tags.contains(&"outcome:success".to_string())),
            "{kind:?}: {sigs:?}"
        );
        // DERIVED_FROM out of the lesson, EXEMPLIFIES into it, for each piece of evidence.
        let ev = [f.rid(&e1), f.rid(&e2)];
        let out = rd.links(&[lrid], Direction::Out, Some(&[LinkType::DerivedFrom]), 100).unwrap();
        assert_eq!(
            out.iter().map(|l| l.to).collect::<std::collections::BTreeSet<_>>(),
            ev.into_iter().collect(),
            "{kind:?}"
        );
        for e in ev {
            let ex = rd.links(&[e], Direction::Out, Some(&[LinkType::Exemplifies]), 100).unwrap();
            assert!(ex.iter().any(|l| l.to == lrid), "{kind:?}: {e:?} exemplifies the lesson");
        }
        // A reflected event names the lesson and its evidence.
        let events = rd.events_since(EventSeq(0), 1000).unwrap();
        let reflected = events
            .iter()
            .find(|e| e.1.kind == agent_memory_proto::v1::EventKind::Reflected as i32)
            .unwrap_or_else(|| panic!("{kind:?}: no reflected event"));
        assert!(
            reflected
                .1
                .data
                .iter()
                .any(|(k, v)| k == "evidence" && v.contains(&e1) && v.contains(&e2)),
            "{kind:?}"
        );
        // Helped is a use event (creation + used); misled and irrelevant add none.
        let act = |r: &str| rd.activations(&[f.rid(r)]).unwrap().remove(0).1.events.len();
        assert_eq!(act(&helped), 2, "{kind:?}: helped");
        assert_eq!(
            (act(&misled), act(&noise)),
            (0, 0),
            "{kind:?}: misled and irrelevant do not strengthen"
        );
    });
}

#[test]
fn without_a_lesson_the_self_report_goes_to_the_evidence_and_a_replay_writes_once() {
    both(|kind| {
        let f = fx(kind);
        let e1 = f.remember("The migration needed a backup first");
        let input = json!({"outcome": "failure", "intensity": 0.8, "from": [e1]});
        let call = || {
            f.call(
                &Caller::agent("agt", "dev_agt"),
                "Reflect",
                json!({"meta": {"agent": "agt", "idempotency_key": "k-refl-1"}, "input": input}),
            )
        };
        let (a, b) = (call(), call());
        assert!(a["error"].is_null(), "{kind:?}: {a}");
        assert!(a["data"]["lesson"].is_null(), "{kind:?}: no lesson was written");
        assert_eq!(a["data"], b["data"], "{kind:?}: the replay answers the same");
        let store = f.store();
        let rd = store.read().unwrap();
        let sigs = rd.signals_in(&[f.rid(&e1)]).unwrap();
        let reports = sigs
            .iter()
            .filter(|s| s.channel == "self_report" && s.tags.contains(&"outcome:failure".to_string()))
            .count();
        assert_eq!(reports, 1, "{kind:?}: once, not twice: {sigs:?}");
        // No memory but the evidence exists.
        assert_eq!(rd.export_rids(ExportTable::Memory, 0, 10).unwrap().len(), 1, "{kind:?}");
    });
}

#[test]
fn what_reflect_does_not_do_is_refused_with_its_field() {
    both(|kind| {
        let f = fx(kind);
        f.remember("Something that happened");
        let code = |r: &Value| {
            (
                r["error"]["code"].as_str().unwrap_or("").to_string(),
                r["error"]["field"].as_str().unwrap_or("").to_string(),
            )
        };
        let cases = [
            (json!({"lesson": "x", "core": true}), "unsupported", "core"),
            (json!({"outcome": "success"}), "invalid_input", "outcome"),
            (json!({"lesson": "y".repeat(501)}), "invalid_input", "lesson"),
            (json!({"helped": ["m-0000000000"]}), "not_found", "helped[0]"),
            (
                json!({"lesson": "a lesson long enough", "from": ["m-0000000000"]}),
                "not_found",
                "from[0]",
            ),
            (
                json!({"lesson": "a lesson long enough", "intensity": 1.5}),
                "invalid_input",
                "intensity",
            ),
        ];
        for (input, want, field) in cases {
            let r = f.agent("Reflect", input.clone());
            let (c, fld) = code(&r);
            assert_eq!((c.as_str(), fld.as_str()), (want, field), "{kind:?}: {input} -> {r}");
        }
        // Nothing was written by any refused call.
        assert_eq!(
            f.store().read().unwrap().export_rids(ExportTable::Memory, 0, 10).unwrap().len(),
            1,
            "{kind:?}"
        );
    });
}

/// C5: prompt mode offers the session's memories that no reflection cites yet, with the questions.
#[test]
fn the_prompt_offers_unreflected_memories_of_the_session() {
    both(|kind| {
        let f = fx(kind);
        let a = f.remember("The billing retry loop doubled the charge on timeouts");
        let b = f.remember("Idempotency keys stopped the duplicate charges");
        let r = f.agent("Reflect", json!({}));
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        let refs: Vec<&str> = r["data"]["prompt"]["memories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["ref"].as_str().unwrap())
            .collect();
        assert!(refs.contains(&a.as_str()) && refs.contains(&b.as_str()), "{kind:?}: {r}");
        assert_eq!(r["data"]["prompt"]["questions"].as_array().unwrap().len(), 2, "{kind:?}");
        let l = f.agent(
            "Reflect",
            json!({"lesson": "Retries of a charge need an idempotency key", "from": [a]}),
        );
        assert!(l["error"].is_null(), "{kind:?}: {l}");
        let r = f.agent("Reflect", json!({}));
        let refs: Vec<String> = r["data"]["prompt"]["memories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["ref"].as_str().unwrap().to_string())
            .collect();
        assert!(!refs.contains(&a) && refs.contains(&b), "{kind:?}: a is reflected now: {r}");
        let lesson = l["data"]["lesson"]["ref"].as_str().unwrap().to_string();
        assert!(!refs.contains(&lesson), "{kind:?}: the agent's own lesson is not offered back: {r}");
    });
}
