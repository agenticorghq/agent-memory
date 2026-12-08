//! The last P1b gaps (round 23) through the engine on both backends: late evidence is
//! re-appraised, use events reach the outbox, `entity_stats` and `about` see interactions and
//! feedback, and `about` leaves read side effects.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const T0: i64 = 1_796_256_000_000;
const AGENT: &str = "agt";

struct Fx {
    engine: Arc<Engine>,
    clock: Arc<VirtualClock>,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Engine::open(EngineConfig::default(), inst.backend, clock.clone(), Arc::new(SeqIds::new(5)));
    let f = Fx {
        engine: Arc::new(engine),
        clock,
        _dir: inst.dir,
    };
    let r = f.call(
        &Caller::admin("adm"),
        "AgentCreate",
        json!({"meta": {}, "input": {"agent_id": AGENT, "display_name": "A"}}),
    );
    assert!(r["error"].is_null(), "{r}");
    f
}

fn both(test: fn(BackendKind)) {
    test(BackendKind::Memory);
    test(BackendKind::SqliteNormal);
}

impl Fx {
    fn call(&self, c: &Caller, method: &str, req: Value) -> Value {
        self.engine.handle_json(c, method, &req.to_string()).to_amp_json().to_value()
    }

    fn agent(&self, method: &str, input: Value) -> Value {
        self.agent_meta(method, json!({"agent": AGENT}), input)
    }

    fn agent_meta(&self, method: &str, meta: Value, input: Value) -> Value {
        self.call(&Caller::agent(AGENT, "dev_agt"), method, json!({"meta": meta, "input": input}))
    }

    fn host(&self, method: &str, meta: Value, input: Value) -> Value {
        let mut meta = meta;
        meta["agent"] = json!(AGENT);
        self.call(&Caller::admin("adm"), method, json!({"meta": meta, "input": input}))
    }

    fn remember(&self, text: &str, meta: Value) -> String {
        let mut m = json!({"agent": AGENT});
        if let (Some(o), Some(e)) = (m.as_object_mut(), meta.as_object()) {
            o.extend(e.clone());
        }
        let r = self.agent_meta("Remember", m, json!({"text": text, "kind": "event"}));
        assert!(r["error"].is_null(), "{r}");
        r["data"]["written"][0]["ref"].as_str().unwrap().to_string()
    }

    fn get(&self, r: &str) -> Value {
        self.agent("Get", json!({"refs": [r]}))["data"]["memories"][0].clone()
    }

    fn salience(&self, r: &str) -> f64 {
        self.get(r)["appraisal"]["salience"].as_f64().unwrap_or(0.0)
    }

    fn drain(&self) {
        self.engine
            .drain(Some(&AGENT.to_string()), Instant::now() + Duration::from_secs(30))
            .unwrap();
        agent_memory_core::runtime::side_effects::apply_all(&self.engine);
    }

    fn store(&self) -> Arc<dyn Store> {
        self.engine.store(AGENT).unwrap().unwrap()
    }

    fn rid(&self, r: &str) -> MemRid {
        let mut filter = MemoryFilter::current(T0);
        filter.at = TimeSel::Any;
        let mut q = MemoryQuery::new(filter);
        q.limit = 500;
        q.graph_min_stage = agent_memory_core::model::enums::Stage::Received;
        let store = self.store();
        let read = store.read().unwrap();
        read.query(&q)
            .unwrap()
            .items
            .into_iter()
            .find(|m| m.r#ref == r)
            .expect("memory")
            .rid
    }

    fn signals(&self, r: &str) -> Vec<SignalWrite> {
        let rid = self.rid(r);
        self.store().read().unwrap().signals_in(&[rid]).unwrap()
    }

    fn events(&self, kind: i32) -> Vec<NewEvent> {
        self.store()
            .read()
            .unwrap()
            .events_since(EventSeq(0), 10_000)
            .unwrap()
            .into_iter()
            .map(|e| e.1)
            .filter(|e| e.kind == kind)
            .collect()
    }
}

fn data(e: &NewEvent, key: &str) -> Option<String> {
    e.data.iter().find(|d| d.0 == key).map(|d| d.1.clone())
}

fn feedback(text: &str, refs: Vec<String>) -> Value {
    json!({"events": [{"feedback": {
        "author": {"name": "Alice_Martin", "kind": "person"},
        "polarity": "praise", "strength": 0.9, "text": text, "refs": refs}}]})
}

#[test]
fn f12_a_capture_refs_signal_queues_the_memory_for_reappraisal() {
    both(|kind| {
        let f = fx(kind);
        let m = f.remember("Fixed the rounding bug in the invoice totals", json!({}));
        f.drain();
        let before = f.salience(&m);
        let r = f.host(
            "Capture",
            json!({"content_trust": "person"}),
            feedback("great catch on the rounding bug", vec![m.clone()]),
        );
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        f.drain();
        let after = f.salience(&m);
        assert!(
            after > before + 0.1,
            "{kind:?}: the praise reached the memory's appraisal: {before} -> {after}"
        );
        assert!(
            f.signals(&m).iter().any(|s| s.channel == "feedback"),
            "{kind:?}: and its log holds the signal"
        );
    });
}

#[test]
fn f12_an_outcome_reaches_the_memories_of_its_trajectory_at_half_intensity() {
    both(|kind| {
        let f = fx(kind);
        let meta = json!({"trajectory": "t-1"});
        let a = f.remember("Started the invoice migration on staging", meta.clone());
        f.clock.advance(3 * 3_600_000).unwrap();
        let b = f.remember("Changed the totals column to decimal", meta);
        let other = f.remember("Started an unrelated cleanup of fixtures", json!({"trajectory": "t-2"}));
        f.clock.advance(3 * 3_600_000).unwrap();
        f.drain();
        let (sa, sb, so) = (f.salience(&a), f.salience(&b), f.salience(&other));
        let r = f.host(
            "Capture",
            json!({"content_trust": "system", "trajectory": "t-1"}),
            json!({"events": [{"outcome": {"source_kind": "ci", "outcome": "failure", "summary": "CI failed on the invoice migration", "intensity": 0.8}}]}),
        );
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        f.drain();
        for (m, base) in [(&a, sa), (&b, sb)] {
            let s = f.signals(m);
            let sig = s
                .iter()
                .find(|x| x.channel == "outcome")
                .unwrap_or_else(|| panic!("{kind:?}: no outcome signal on {m}"));
            assert!((sig.value - 0.4).abs() < 1e-6, "{kind:?}: half of 0.8: {}", sig.value);
            assert_eq!(sig.valence, Some(-0.7), "{kind:?}: the outcome's valence");
            assert!(sig.tags.is_empty(), "{kind:?}: no tags, so no first-success or label side effects");
            assert!(
                f.salience(m) > base + 0.1,
                "{kind:?}: {m} was re-appraised: {base} -> {}",
                f.salience(m)
            );
        }
        assert!(
            f.signals(&other).iter().all(|s| s.channel != "outcome"),
            "{kind:?}: another trajectory is untouched"
        );
        assert!((f.salience(&other) - so).abs() < 1e-9, "{kind:?}");
    });
}

#[test]
fn f12_a_merged_duplicate_supports_re_encounters_and_reappraises_the_survivor() {
    both(|kind| {
        let f = fx(kind);
        let first = f.remember(
            "The billing service retries failed invoices every night",
            json!({"session": {"id": "s1"}}),
        );
        f.drain();
        f.clock.advance(3_600_000).unwrap();
        let second = f.remember(
            "The billing service retries failed invoices every night",
            json!({"session": {"id": "s2"}}),
        );
        f.drain();
        assert_eq!(f.get(&second)["status"], "retired", "{kind:?}: the newer twin merged");
        let rid = f.rid(&first);
        let store = f.store();
        let read = store.read().unwrap();
        assert_eq!(
            read.support_counts(&[rid]).unwrap(),
            vec![(rid, 2)],
            "{kind:?}: support_count 1 + 1"
        );
        let act = read.activations(&[rid]).unwrap().remove(0).1;
        assert_eq!(act.events.len(), 2, "{kind:?}: creation and the re-encounter: {act:?}");
        assert!(
            f.signals(&first).iter().any(|s| s.channel == "repetition"),
            "{kind:?}: the repetition signal"
        );
        assert!(
            f.events(agent_memory_core::proto::v1::EventKind::Appraised as i32)
                .iter()
                .any(|e| data(e, "ref").as_deref() == Some(first.as_str()) && data(e, "reason").as_deref() == Some("reappraised")),
            "{kind:?}: the survivor was re-appraised with the repetition"
        );
    });
}

use agent_memory_core::proto::v1::EventKind;

fn used(f: &Fx, r: &str) -> Vec<NewEvent> {
    f.events(EventKind::Used as i32)
        .into_iter()
        .filter(|e| data(e, "ref").as_deref() == Some(r))
        .collect()
}

#[test]
fn f11_helpful_feedback_a_get_and_reflect_helped_write_used_events() {
    both(|kind| {
        let f = fx(kind);
        let a = f.remember("The nightly job runs at two in the morning", json!({}));
        let b = f.remember("Staging deploys need the vpn to be on", json!({}));
        let c = f.remember("The linter config lives in the repo root", json!({}));
        f.drain();
        let r = f.agent("Feedback", json!({"refs": [a], "verdict": "helpful"}));
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        let r = f.agent("Feedback", json!({"refs": [b], "verdict": "harmful"}));
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        let r = f.agent("Reflect", json!({"helped": [c]}));
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        let ev = used(&f, &a);
        assert_eq!(ev.len(), 1, "{kind:?}: one used event for the helpful verdict");
        assert_eq!(
            (data(&ev[0], "weight").as_deref(), data(&ev[0], "use").as_deref()),
            (Some("1"), Some("used"))
        );
        assert!(used(&f, &b).is_empty(), "{kind:?}: a harmful verdict adds no use");
        assert_eq!(used(&f, &c).len(), 1, "{kind:?}: reflect --helped");
        // `get` opens a memory: a use event of weight 0.5, written by the side-effect lane.
        let _ = f.agent("Get", json!({"refs": [b]}));
        f.drain();
        let ev = used(&f, &b);
        assert_eq!(ev.len(), 1, "{kind:?}: get's opened event");
        assert_eq!(
            (data(&ev[0], "weight").as_deref(), data(&ev[0], "use").as_deref()),
            (Some("0.5"), Some("opened"))
        );
    });
}

#[test]
fn f11_a_merged_duplicate_writes_a_reencounter_used_event() {
    both(|kind| {
        let f = fx(kind);
        let first = f.remember(
            "The billing service retries failed invoices every night",
            json!({"session": {"id": "s1"}}),
        );
        f.drain();
        f.remember(
            "The billing service retries failed invoices every night",
            json!({"session": {"id": "s2"}}),
        );
        f.drain();
        let ev = used(&f, &first);
        assert_eq!(ev.len(), 1, "{kind:?}");
        assert_eq!(data(&ev[0], "use").as_deref(), Some("reencounter"));
    });
}

#[test]
fn f11_linking_or_renaming_an_existing_entity_writes_entity_updated() {
    both(|kind| {
        let f = fx(kind);
        let link = |input: Value| {
            let r = f.host("EntityLink", json!({}), input);
            assert!(r["error"].is_null(), "{kind:?}: {r}");
        };
        let updated = || f.events(EventKind::EntityUpdated as i32);
        link(json!({"name": "Alice Martin", "kind": "person", "identity": "acme:member/1"}));
        assert!(updated().is_empty(), "{kind:?}: a new node is entity_created, not updated");
        link(json!({"entity": "acme:member/1", "name": "Alice M. Martin"}));
        let ev = updated();
        assert_eq!(ev.len(), 1, "{kind:?}: a rename");
        assert_eq!(
            data(&ev[0], "changed").as_deref(),
            Some("name aliases"),
            "{kind:?}: the old name stays as an alias"
        );
        assert_eq!(data(&ev[0], "via").as_deref(), Some("entity_link"));
        link(json!({"entity": "acme:member/1", "identity": "acme:member/1"}));
        assert_eq!(updated().len(), 1, "{kind:?}: a link that changes nothing writes nothing");
        link(json!({"entity": "acme:member/1", "identity": "slack:U42"}));
        let ev = updated();
        assert_eq!(ev.len(), 2, "{kind:?}: a second identity");
        assert_eq!(data(&ev[1], "changed").as_deref(), Some("identity"));
    });
}

#[test]
fn f13_entity_stats_count_interactions_and_feedback_and_about_shows_the_last_feedback() {
    both(|kind| {
        let f = fx(kind);
        let author = json!({"identity": "acme:member/7", "name": "Alice_Martin", "kind": "person"});
        let host = |events: Value| {
            let r = f.host("Capture", json!({"content_trust": "person"}), json!({"events": events}));
            assert!(r["error"].is_null(), "{kind:?}: {r}");
            r
        };
        let fb = |polarity: &str, text: &str| json!({"feedback": {"author": author, "polarity": polarity, "strength": 0.8, "text": text}});
        let first = host(json!([fb("praise", "great catch on the rounding bug")]));
        f.clock.advance(60_000).unwrap();
        let second = host(json!([fb("correction", "next time take a backup before the migration")]));
        host(json!([{"episode": {"messages": [
            {"role": "user", "text": "can you look at the billing job", "author": author},
            {"role": "assistant", "text": "looking now"},
            {"role": "user", "text": "thanks, and the retry too", "author": author},
        ]}}]));
        f.drain();
        let about = f.agent("About", json!({"entity": "acme:member/7", "sections": ["relationship"]}));
        assert!(about["error"].is_null(), "{kind:?}: {about}");
        let rel = &about["data"]["relationship"];
        let stats = &rel["stats"];
        // Two feedbacks and one episode with two of her messages: three interactions.
        assert_eq!(stats["interactions"], 3, "{kind:?}: {rel}");
        assert_eq!(
            (stats["feedback_positive"].as_u64(), stats["feedback_negative"].as_u64()),
            (Some(1), Some(1)),
            "{kind:?}: {rel}"
        );
        let last = rel["last_feedback"]["ref"].as_str().unwrap_or_default();
        let second_ref = second["data"]["accepted"][0]["ref"].as_str().unwrap();
        assert_eq!(
            last, second_ref,
            "{kind:?}: the latest feedback she authored, not {}",
            first["data"]["accepted"][0]["ref"]
        );
    });
}

#[test]
fn f16_about_leaves_exposures_a_recalled_event_and_drill_down_uses() {
    both(|kind| {
        let f = fx(kind);
        let meta = json!({"agent": AGENT, "session": {"id": "s-about"}});
        let r = f.agent_meta(
            "Remember",
            meta.clone(),
            json!({"text": "Billing_Service retries failed invoices nightly", "about": ["Billing_Service"], "kind": "fact"}),
        );
        let a = r["data"]["written"][0]["ref"].as_str().unwrap().to_string();
        f.drain();
        let revision = f.agent("Status", json!({}))["meta"]["revision"].clone();
        let about = f.agent_meta("About", meta.clone(), json!({"entity": "Billing_Service"}));
        assert!(about["error"].is_null(), "{kind:?}: {about}");
        f.drain();
        let recalled = f.events(EventKind::Recalled as i32);
        assert_eq!(recalled.len(), 1, "{kind:?}: one recalled event");
        assert!(data(&recalled[0], "refs").unwrap_or_default().contains(&a), "{kind:?}");
        let rid = f.rid(&a);
        let exp = f.store().read().unwrap().exposures_of(&[rid]).unwrap();
        assert_eq!(exp.len(), 1, "{kind:?}: an exposure in the session's scope");
        assert_eq!(exp[0].scope.0, "s:s-about");
        assert!(used(&f, &a).is_empty(), "{kind:?}: the first page is not a drill-down");
        // A drill-down into one section opens what it shows.
        let _ = f.agent_meta("About", meta, json!({"entity": "Billing_Service", "sections": ["facts"]}));
        f.drain();
        let ev = used(&f, &a);
        assert_eq!(ev.len(), 1, "{kind:?}: opened by the drill-down");
        assert_eq!(data(&ev[0], "use").as_deref(), Some("opened"));
        // Read side effects never change the revision.
        assert_eq!(f.agent("Status", json!({}))["meta"]["revision"], revision, "{kind:?}");
    });
}

#[test]
fn f15_an_admin_connections_session_model_labels_the_calibration_statistics() {
    both(|kind| {
        let f = fx(kind);
        let stats = |model: &str| f.store().read().unwrap().self_report_stats(model, "intensity").unwrap();
        let session = |m: &str| json!({"session": {"id": "s1", "model": m}});
        let r = f.host(
            "Remember",
            session("model-a"),
            json!({"text": "Rebuilt the invoice index by hand", "intensity": 0.9}),
        );
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        let r = f.host(
            "Remember",
            session("model-a"),
            json!({"text": "Rotated the staging certificates", "intensity": 0.6}),
        );
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        f.drain();
        assert_eq!(
            stats("model-a").map(|s| s.n),
            Some(2),
            "{kind:?}: statistics under the admin's label"
        );
        assert!(stats("").is_none(), "{kind:?}: and none under the unlabelled ones");
        // An agent connection's `session.model` is not honoured: it calibrates unlabelled.
        let mut meta = session("model-b");
        meta["agent"] = json!(AGENT);
        let r = f.agent_meta(
            "Remember",
            meta,
            json!({"text": "Pruned the stale feature flags", "intensity": 0.8}),
        );
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        f.drain();
        assert!(
            stats("model-b").is_none(),
            "{kind:?}: an agent cannot name its model for calibration"
        );
        assert_eq!(stats("").map(|s| s.n), Some(1), "{kind:?}");
    });
}
