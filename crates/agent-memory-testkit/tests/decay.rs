//! Activation, tiers and the read side effects through the live engine on both backends (P1b B3,
//! A1b-2, A1b-3): retention by salience band, shown-not-used never strengthens, use brings a cold
//! memory back, pinned memories stay warm, cold memories are found by meaning, side effects
//! never touch `ops_log`, never wait, and are dropped under back-pressure.
#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::*;
use agent_memory_core::runtime::codes::Knn;
use agent_memory_core::runtime::side_effects::{Effect, DROP_AT};
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const T0: i64 = 1_772_355_600_000;
const DAY: i64 = 86_400_000;
const DIMS: usize = 16;

struct Fake {
    spec: EmbeddingSpaceSpec,
    ready: AtomicBool,
}

impl Embedder for Fake {
    fn space(&self) -> &EmbeddingSpaceSpec {
        &self.spec
    }
    fn max_batch(&self) -> usize {
        8
    }
    fn state(&self) -> EmbedderState {
        if self.ready.load(Ordering::SeqCst) {
            EmbedderState::Ready
        } else {
            EmbedderState::Unloaded
        }
    }
    fn embed(&self, _: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        Ok(texts
            .iter()
            .map(|t| {
                let mut v = [0.3f32; DIMS];
                for w in t.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 2) {
                    let h = blake3::hash(w.to_lowercase().as_bytes());
                    for (x, b) in v.iter_mut().zip(h.as_bytes()) {
                        *x += f32::from(*b) / 255.0 - 0.5;
                    }
                }
                let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                v.iter().map(|x| x / n).collect()
            })
            .collect())
    }
}

struct Fx {
    engine: Arc<Engine>,
    clock: Arc<VirtualClock>,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

fn fx(kind: BackendKind, embed: bool) -> Fx {
    let inst = kind.make().unwrap();
    let clock = Arc::new(VirtualClock::new(T0));
    let mut engine = Engine::open(EngineConfig::default(), inst.backend, clock.clone(), Arc::new(SeqIds::new(5)));
    if embed {
        engine = engine.with_embedder(Arc::new(Fake {
            spec: EmbeddingSpaceSpec {
                model: "fake".into(),
                weights_hash: "f".repeat(64),
                dims: DIMS as u32,
                pooling: "cls".into(),
                query_prefix: String::new(),
                doc_prefix: String::new(),
                max_tokens: 512,
                code_center: vec![0.3; DIMS],
            },
            ready: AtomicBool::new(true),
        }));
    }
    let f = Fx {
        engine: Arc::new(engine),
        clock,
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

    fn remember(&self, input: Value) -> String {
        let r = self.agent("Remember", input);
        assert!(r["error"].is_null(), "{r}");
        r["data"]["written"][0]["ref"].as_str().unwrap().to_string()
    }

    fn get(&self, r: &str) -> Value {
        self.agent("Get", json!({"refs": [r]}))["data"]["memories"][0].clone()
    }

    /// The stored tier (read from the store: a `get` would open the memory and make it hot).
    fn tier(&self, r: &str) -> String {
        let store = self.engine.store("agt").unwrap().unwrap();
        let txn = store.read().unwrap();
        let rid = txn.by_ref(r).unwrap()[0];
        txn.memories(&[rid]).unwrap().remove(0).tier.word().to_string()
    }

    /// `B(now)` of a memory read straight from the store (a `get` would itself open the memory).
    fn b(&self, r: &str) -> f64 {
        let store = self.engine.store("agt").unwrap().unwrap();
        let txn = store.read().unwrap();
        let rid = txn.by_ref(r).unwrap()[0];
        let m = txn.memories(&[rid]).unwrap().remove(0);
        let a = txn.activations(&[rid]).unwrap().remove(0).1;
        a.base_level(
            self.engine.now(),
            agent_memory_core::model::activation::decay_for(m.appraisal.salience),
        )
    }

    fn drain(&self) {
        self.engine
            .drain(Some(&"agt".to_string()), Instant::now() + Duration::from_secs(30))
            .unwrap();
    }

    /// Moves the virtual clock and runs the sleep cycle (the decay sweep).
    fn pass(&self, days: i64) {
        self.clock.advance(days * DAY).unwrap();
        self.engine.sleep(None).unwrap();
    }
}

fn both(test: fn(BackendKind)) {
    test(BackendKind::Memory);
    test(BackendKind::SqliteNormal);
}

#[test]
fn a_memory_used_once_goes_warm_after_72_hours_and_cold_on_the_schedule_of_its_salience() {
    both(|kind| {
        let f = fx(kind, false);
        let m = f.remember(json!({"text": "Quartz pipeline runs nightly in the staging cluster", "kind": "event"}));
        f.drain();
        assert_eq!(f.tier(&m), "hot", "{kind:?}");
        f.pass(2);
        assert_eq!(f.tier(&m), "hot", "{kind:?}: used within 72 hours");
        f.pass(2);
        assert_eq!(f.tier(&m), "warm", "{kind:?}");
        // Salience 0.21 (novelty only): d = 0.5 · (1 − 0.6 · 0.21) = 0.437, cold after
        // exp(2.3 / 0.437) days = about 193 days (model §6.2's table, by salience).
        let s = {
            let store = f.engine.store("agt").unwrap().unwrap();
            let txn = store.read().unwrap();
            let rid = txn.by_ref(&m).unwrap()[0];
            f64::from(txn.memories(&[rid]).unwrap().remove(0).appraisal.salience)
        };
        let d = 0.5 * (1.0 - 0.6 * s);
        let cold_at = (2.3 / d).exp();
        f.pass((cold_at * 0.9) as i64 - 4);
        assert_eq!(f.tier(&m), "warm", "{kind:?}: 10 % before the predicted day");
        f.pass((cold_at * 0.25) as i64);
        assert_eq!(f.tier(&m), "cold", "{kind:?}: 15 % after it");
    });
}

#[test]
fn shown_but_never_used_does_not_strengthen_and_opening_or_feedback_does() {
    both(|kind| {
        let f = fx(kind, false);
        let shown = f.remember(json!({"text": "Quartz pipeline runs nightly in the staging cluster", "kind": "event"}));
        let opened = f.remember(json!({"text": "Marble queue drains weekly in the archive tier", "kind": "event"}));
        let fed = f.remember(json!({"text": "Velvet cache warms hourly for the catalogue", "kind": "event"}));
        f.drain();
        f.pass(10);
        let before = f.b(&shown);
        for _ in 0..30 {
            let r = f.agent("Recall", json!({"query": "quartz pipeline staging cluster"}));
            assert!(r["error"].is_null(), "{r}");
        }
        f.engine.sleep(None).unwrap();
        let after = f.b(&shown);
        assert!(
            (after - before).abs() < 1e-9,
            "{kind:?}: shown 30 times, activation {before} -> {after}"
        );
        f.engine.sleep(None).unwrap();
        let opened_before = f.b(&opened);
        f.get(&opened);
        f.engine.sleep(None).unwrap();
        let opened_after = f.b(&opened);
        assert!(opened_after > opened_before, "{kind:?}: opened: {opened_before} -> {opened_after}");
        let fb = f.agent("Feedback", json!({"refs": [fed], "verdict": "helpful"}));
        assert!(fb["error"].is_null(), "{kind:?}: {fb}");
        assert_eq!(fb["data"]["applied"], 1);
        let fed_after = f.b(&fed);
        assert!(fed_after > opened_before, "{kind:?}: a helpful use counts fully");
        // A harmful or irrelevant verdict adds none.
        let before = f.b(&shown);
        f.agent("Feedback", json!({"refs": [shown], "verdict": "harmful"}));
        f.engine.sleep(None).unwrap();
        let same = f.b(&shown);
        assert!((same - before).abs() < 1e-9, "{kind:?}");
    });
}

#[test]
fn use_brings_a_cold_memory_back_and_pinned_memories_never_go_cold() {
    both(|kind| {
        let f = fx(kind, false);
        let old = f.remember(json!({"text": "Quartz pipeline runs nightly in the staging cluster", "kind": "event"}));
        let bounded = f.remember(json!({
            "text": "Freeze deploys during the audit window of the finance quarter close",
            "kind": "fact",
            "valid_to": "2030-01-01T00:00:00.000Z"
        }));
        f.drain();
        f.pass(400);
        assert_eq!(f.tier(&old), "cold", "{kind:?}");
        assert_eq!(f.tier(&bounded), "warm", "{kind:?}: a current time-bounded memory is pinned");
        let fb = f.agent("Feedback", json!({"refs": [old], "verdict": "helpful"}));
        assert!(fb["error"].is_null(), "{fb}");
        assert_eq!(f.tier(&old), "hot", "{kind:?}: used, it is hot again at once");
    });
}

#[test]
fn a_vector_search_leaves_cold_memories_out_unless_it_is_deep() {
    both(|kind| {
        let f = fx(kind, true);
        let m = f.remember(json!({"text": "Quartz pipeline runs nightly in the staging cluster", "kind": "event"}));
        f.drain();
        let agent = "agt".to_string();
        let filter = MemoryFilter::current(T0 + 1);
        let hits = |at: i64, deep: bool| -> usize {
            let f2 = MemoryFilter::current(at);
            match f
                .engine
                .vector_knn(&agent, "quartz pipeline staging cluster", 5, &f2, deep)
                .unwrap()
            {
                Knn::Hits(h) => h.len(),
                other => panic!("{other:?}"),
            }
        };
        let _ = filter;
        assert_eq!(hits(T0 + 1, false), 1, "{kind:?}");
        f.pass(400);
        assert_eq!(f.tier(&m), "cold");
        assert_eq!(hits(T0 + 400 * DAY, false), 0, "{kind:?}: cold is left out");
        assert_eq!(hits(T0 + 400 * DAY, true), 1, "{kind:?}: and found with `deep`, as Recall does");
    });
}

/// What was told once and not used for months is still what memory knows (AM-ADR-172). The question shares no word
/// with the memory, so only the search by meaning can find it.
#[test]
fn a_recall_finds_a_cold_memory_by_meaning() {
    both(|kind| {
        let f = fx(kind, true);
        let m = f.remember(json!({"text": "Quartz pipeline runs nightly in the staging cluster", "kind": "event"}));
        f.drain();
        f.pass(400);
        assert_eq!(f.tier(&m), "cold", "{kind:?}");
        let r = f.agent("Recall", json!({"query": "at what hour does it start", "k": 60}));
        assert_eq!(r["data"]["memories"][0]["ref"], json!(m), "{kind:?}: {r}");
        // It still holds until the day that something else is said to begin.
        f.remember(json!({
            "text": "The nightly job moves to another vendor",
            "kind": "event",
            "replaces": m,
            "valid_from": "2030-01-01T00:00:00.000Z"
        }));
        assert_eq!(f.tier(&m), "cold", "{kind:?}");
        let r = f.agent("Recall", json!({"query": "at what hour does it start", "k": 60}));
        assert_eq!(r["data"]["memories"][0]["ref"], json!(m), "{kind:?}: {r}");
    });
}

#[test]
fn side_effects_do_not_touch_ops_log_or_the_revision_and_are_dropped_under_back_pressure() {
    both(|kind| {
        let f = fx(kind, false);
        let m = f.remember(json!({"text": "Quartz pipeline runs nightly in the staging cluster", "kind": "event"}));
        f.drain();
        let rev = |f: &Fx| f.agent("Status", json!({}))["meta"]["revision"].clone();
        let _ = rev;
        let store = f.engine.store("agt").unwrap().unwrap();
        let before = store.read().unwrap().revision().unwrap();
        let r = f.agent("Recall", json!({"query": "quartz pipeline"}));
        let answered = r["meta"]["revision"].clone();
        f.get(&m);
        f.drain();
        let after = store.read().unwrap().revision().unwrap();
        assert_eq!(before, after, "{kind:?}: a side effect is never in ops_log");
        assert_eq!(answered, json!(before.0), "{kind:?}: the read's revision is the store's");
        // They did land: one exposure row for the session, one `recalled` event.
        let rid = store.read().unwrap().by_ref(&m).unwrap()[0];
        let exposures = store.read().unwrap().exposures_of(&[rid]).unwrap();
        assert_eq!(exposures.len(), 1, "{kind:?}: {exposures:?}");
        assert_eq!(exposures[0].scope.0, "s:s1");
        assert_eq!(exposures[0].first_rank, 1);
        let events = store.read().unwrap().events_since(EventSeq(0), 1000).unwrap();
        assert!(
            events
                .iter()
                .any(|e| e.1.kind == agent_memory_proto::v1::EventKind::Recalled as i32),
            "{kind:?}"
        );
        // Past 1,024 buffered effects they are dropped and counted, never queued.
        let agent = "agt".to_string();
        let flood: Vec<Effect> = (0..DROP_AT + 10)
            .map(|i| Effect::Exposure {
                scope: "s:x".into(),
                rid,
                rank: i as u32,
            })
            .collect();
        f.engine.side_effects().push(&agent, flood);
        assert!(f.engine.side_effects().dropped() >= DROP_AT as u64 + 10, "{kind:?}");
        // `status` shows the agent's own count, to the agent and to an admin naming it.
        let shown = |v: &Value| -> u64 {
            let d = &v["data"]["side_effects_dropped"];
            d.as_u64()
                .or_else(|| d.as_str().and_then(|s| s.parse().ok()))
                .unwrap_or_else(|| panic!("no count in {v}"))
        };
        let own = shown(&f.agent("Status", json!({})));
        assert_eq!(own, f.engine.side_effects().dropped_of(&agent), "{kind:?}");
        assert!(own >= DROP_AT as u64 + 10, "{kind:?}: {own}");
        let admin = f.call(&Caller::admin("adm"), "Status", json!({"meta": {"agent": "agt"}, "input": {}}));
        assert_eq!(shown(&admin), own, "{kind:?}");
        assert_eq!(
            own,
            f.engine.side_effects().dropped(),
            "{kind:?}: one agent, so its count is the total"
        );
        assert_eq!(f.engine.side_effects().dropped_of(&"other".to_string()), 0, "{kind:?}");
    });
}
