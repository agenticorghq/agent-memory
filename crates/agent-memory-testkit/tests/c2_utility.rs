//! C2 through the engine on both backends ([plan](../../../docs/plans/p2.md)): rated uses update the
//! utility of preferences and lessons (recall §11), move them to probation and retire them as
//! `evicted`; `revise restore` brings an evicted memory back at the prior; facts are never scored;
//! factor `U` scales recall and is 1.0 for an unrated memory.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::model::enums::{RetiredReason, Status};
use agent_memory_core::model::utility::{self, Utility};
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const T0: i64 = 1_796_256_000_000;
const AGENT: &str = "agt";

struct Fx {
    engine: Arc<Engine>,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Engine::open(EngineConfig::default(), inst.backend, clock, Arc::new(SeqIds::new(9)));
    let f = Fx {
        engine: Arc::new(engine),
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
        let r = self.call(
            &Caller::agent(AGENT, "dev_agt"),
            method,
            json!({"meta": {"agent": AGENT}, "input": input}),
        );
        assert!(r["error"].is_null(), "{method}: {r}");
        r
    }

    fn remember(&self, text: &str, kind: &str) -> String {
        let r = self.agent("Remember", json!({"text": text, "kind": kind}));
        r["data"]["written"][0]["ref"].as_str().unwrap().to_string()
    }

    fn settle(&self) {
        agent_memory_core::pipeline::run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
    }

    fn store(&self) -> Arc<dyn Store> {
        self.engine.store(AGENT).unwrap().unwrap()
    }

    fn rid(&self, r: &str) -> MemRid {
        self.store().read().unwrap().by_ref(r).unwrap()[0]
    }

    fn row(&self, r: &str) -> (Status, Option<RetiredReason>, Utility) {
        let rid = self.rid(r);
        let store = self.store();
        let read = store.read().unwrap();
        let m = read.memories(&[rid]).unwrap().remove(0);
        (m.status, m.retired_reason, read.utilities(&[rid]).unwrap()[0].1)
    }

    fn events(&self) -> u64 {
        let v = self.store().read().unwrap().meta_value(utility::EVENTS_KEY).unwrap();
        v.and_then(|v| v.parse().ok()).unwrap_or(0)
    }

    fn score(&self, query: &str, r: &str) -> f64 {
        let d = self.agent("Recall", json!({"query": query}));
        d["data"]["memories"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["ref"] == r)
            .unwrap_or_else(|| panic!("{r} missing: {d}"))["score"]
            .as_f64()
            .unwrap()
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 5e-4
}

/// Recall §11's worked example through `feedback harmful`: probation after the second rating,
/// evicted after the third; a fact rated the same way is untouched; `N` counts the ratings.
#[test]
fn three_harmful_ratings_retire_a_lesson_and_never_touch_a_fact() {
    both(|k| {
        let f = fx(k);
        let lesson = f.remember("Retry the flaky payment test three times before failing the build.", "lesson");
        let fact = f.remember("The payment service runs on port 8443.", "fact");
        f.settle();
        let want = [
            (1.9700, 2.5000, Status::Active),
            (1.9409, 3.9550, Status::Probation),
            (1.9127, 5.3664, Status::Retired),
        ];
        for (i, (a, b, s)) in want.into_iter().enumerate() {
            let r = f.agent("Feedback", json!({"refs": [lesson, fact], "verdict": "harmful"}));
            assert_eq!(r["data"]["applied"], 2, "{k:?}");
            let (status, reason, u) = f.row(&lesson);
            assert!(close(u.alpha, a) && close(u.beta, b), "{k:?} step {i}: {u:?}");
            assert_eq!(u.obs, i as u32 + 1, "{k:?}");
            assert_eq!(status, s, "{k:?} step {i}");
            if s == Status::Retired {
                assert_eq!(reason, Some(RetiredReason::Evicted), "{k:?}");
            }
        }
        let (status, _, u) = f.row(&fact);
        assert_eq!(status, Status::Active, "{k:?}: facts are never utility-scored");
        assert!(u.is_prior(), "{k:?}: {u:?}");
        assert_eq!(f.events(), 3, "{k:?}: one event per rated memory");
        // Irrelevant is recorded as a mark only: no utility evidence.
        let other = f.remember("Prefer squash merges on the payments repository.", "preference");
        f.settle();
        f.agent("Feedback", json!({"refs": [other], "verdict": "irrelevant"}));
        assert!(f.row(&other).2.is_prior(), "{k:?}");
    });
}

/// Eviction is soft: `revise restore` returns the lesson to active, at the prior.
#[test]
fn an_evicted_lesson_is_restored_at_the_prior() {
    both(|k| {
        let f = fx(k);
        let lesson = f.remember("Pin the CI image digest before a release.", "lesson");
        f.settle();
        for _ in 0..3 {
            f.agent("Feedback", json!({"refs": [lesson], "verdict": "harmful"}));
        }
        assert_eq!(f.row(&lesson).0, Status::Retired, "{k:?}");
        f.agent("Revise", json!({"ref": lesson, "action": "restore"}));
        let (status, reason, u) = f.row(&lesson);
        assert_eq!((status, reason), (Status::Active, None), "{k:?}");
        assert!(u.is_prior(), "{k:?}: {u:?}");
    });
}

/// `reflect --helped` and `--misled` rate at full weight; "shown, not used" (0.25) counts as an
/// observation with a quarter of the evidence.
#[test]
fn reflect_and_partial_weight_rate_the_lesson() {
    both(|k| {
        let f = fx(k);
        let a = f.remember("Run database migrations before deploying the API.", "lesson");
        let b = f.remember("Prefer feature flags over long-lived branches.", "preference");
        f.settle();
        f.agent("Reflect", json!({"helped": [a], "misled": [b]}));
        let (_, _, ua) = f.row(&a);
        let (_, _, ub) = f.row(&b);
        assert!(close(ua.alpha, 2.97) && close(ua.beta, 1.0), "{k:?}: {ua:?}");
        assert!(close(ub.alpha, 1.97) && close(ub.beta, 2.5), "{k:?}: {ub:?}");
        f.agent("Feedback", json!({"refs": [a], "verdict": "helpful", "weight": 0.25}));
        let (_, _, ua2) = f.row(&a);
        assert!(close(ua2.alpha, 1.0 + 0.97 * 1.97 + 0.25), "{k:?}: {ua2:?}");
        assert_eq!(ua2.obs, 2, "{k:?}");
    });
}

/// Factor `U` multiplies the recall score of a rated lesson by exactly `U(N)`; an unrated one is
/// unchanged (U = 1.0).
#[test]
fn factor_u_scales_the_recall_score() {
    both(|k| {
        let f = fx(k);
        let q = "how to roll back the billing deploy";
        let a = f.remember("Roll back the billing deploy with the previous release tag.", "lesson");
        f.settle();
        let before = f.score(q, &a);
        let mut u = Utility::default();
        u.rate(utility::FULL, false);
        {
            let rid = f.rid(&a);
            let store = f.store();
            let mut w = store.write(WriteOpts::default()).unwrap();
            w.put_utility(rid, &u).unwrap();
            w.set_meta_value(utility::EVENTS_KEY, "4").unwrap();
            w.commit().unwrap();
        }
        let after = f.score(q, &a);
        let want = u.factor(4);
        assert!(want < 1.0);
        assert!((after / before - want).abs() < 1e-3, "{k:?}: {after} / {before} vs U = {want}");
    });
}
