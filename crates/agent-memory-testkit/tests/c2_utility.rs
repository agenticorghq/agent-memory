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
    fx_with(kind, EngineConfig::default(), None)
}

fn fx_with(kind: BackendKind, cfg: EngineConfig, reranker: Option<Arc<dyn agent_memory_core::ports::Reranker>>) -> Fx {
    let inst = kind.make().unwrap();
    let clock = Arc::new(VirtualClock::new(T0));
    let mut engine = Engine::open(cfg, inst.backend, clock, Arc::new(SeqIds::new(9)));
    if let Some(r) = reranker {
        engine = engine.with_reranker(r);
    }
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

/// Prefers a passage that names a release tag.
struct Tags;

impl agent_memory_core::ports::Reranker for Tags {
    fn ready(&self) -> bool {
        true
    }

    fn score(&self, _q: &str, p: &[&str]) -> std::result::Result<Vec<f32>, agent_memory_core::ports::EmbedError> {
        Ok(p.iter().map(|t| if t.contains("tag") { 1.0 } else { 0.0 }).collect())
    }
}

/// The cross-encoder (round 28) reorders the top candidates by text alone; a lesson rated harmful
/// keeps its `U` after it, so a lesson that misled ranks below one that did not.
#[test]
fn factor_u_holds_after_the_cross_encoder() {
    both(|k| {
        let mut cfg = EngineConfig::default();
        cfg.recall.rerank_top = 20;
        cfg.recall.rerank_budget_ms = 1;
        let f = fx_with(k, cfg, Some(Arc::new(Tags)));
        let q = "how to roll back the billing deploy";
        let a = f.remember("Roll back the billing deploy with the previous release tag.", "lesson");
        let b = f.remember("Roll back the billing deploy by reverting the last migration.", "lesson");
        f.settle();
        let order = || -> Vec<String> {
            let d = f.agent("Recall", json!({"query": q}));
            d["data"]["memories"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["ref"].as_str().unwrap().to_string())
                .filter(|r| *r == a || *r == b)
                .collect()
        };
        assert_eq!(order(), [a.clone(), b.clone()], "{k:?}: the cross-encoder prefers the tag");
        let mut u = Utility::default();
        u.rate(utility::FULL, false);
        u.rate(utility::FULL, false);
        {
            let rid = f.rid(&a);
            let store = f.store();
            let mut w = store.write(WriteOpts::default()).unwrap();
            w.put_utility(rid, &u).unwrap();
            w.set_meta_value(utility::EVENTS_KEY, "4").unwrap();
            w.commit().unwrap();
        }
        assert_eq!(order(), [b.clone(), a.clone()], "{k:?}: U = {} still applies", u.factor(4));
    });
}

impl Fx {
    fn in_trajectory(&self, t: &str, method: &str, input: Value) -> Value {
        self.call(
            &Caller::agent(AGENT, "dev_agt"),
            method,
            json!({"meta": {"agent": AGENT, "trajectory": t}, "input": input}),
        )
    }

    fn listed(&self, meta: Value) -> Vec<String> {
        let mut m = json!({"agent": AGENT});
        m.as_object_mut().unwrap().extend(meta.as_object().unwrap().clone());
        let r = self.call(&Caller::agent(AGENT, "dev_agt"), "List", json!({"meta": m, "input": {}}));
        assert!(r["error"].is_null(), "{r}");
        r["data"]["memories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["ref"].as_str().unwrap().to_string())
            .collect()
    }
}

/// Lessons and preferences written under a trajectory are staged and seen only by that trajectory;
/// facts are active at once. `success` activates them, rates the `used` refs and answers
/// `conflict` the second time; what the trajectory writes afterwards is active at once.
#[test]
fn a_successful_trajectory_activates_its_staged_lessons() {
    both(|k| {
        let f = fx(k);
        let helper = f.remember("Use the staging database for schema experiments.", "lesson");
        f.settle();
        let r = f.in_trajectory(
            "task-1",
            "Remember",
            json!({"text": "Vacuum the events table after the backfill.", "kind": "lesson"}),
        );
        assert_eq!(r["data"]["written"][0]["status"], "staged", "{k:?}: {r}");
        let lesson = r["data"]["written"][0]["ref"].as_str().unwrap().to_string();
        let r = f.in_trajectory(
            "task-1",
            "Remember",
            json!({"text": "The events table has 40 million rows.", "kind": "fact"}),
        );
        let fact = r["data"]["written"][0]["ref"].as_str().unwrap().to_string();
        assert_eq!(r["data"]["written"][0]["status"], "active", "{k:?}");
        f.settle();
        assert!(!f.listed(json!({})).contains(&lesson), "{k:?}: invisible outside the trajectory");
        assert!(
            f.listed(json!({"trajectory": "task-1"})).contains(&lesson),
            "{k:?}: visible inside it"
        );
        let r = f.in_trajectory(
            "task-1",
            "TrajectoryResolve",
            json!({"trajectory": "task-1", "verdict": "success", "used": [helper]}),
        );
        assert!(r["error"].is_null(), "{k:?}: {r}");
        assert_eq!(r["data"]["activated"], 1, "{k:?}: {r}");
        assert_eq!(f.row(&lesson).0, Status::Active, "{k:?}");
        assert!(f.listed(json!({})).contains(&lesson), "{k:?}");
        let (_, _, u) = f.row(&helper);
        assert!(close(u.alpha, 2.97) && u.obs == 1, "{k:?}: the used lesson is rated: {u:?}");
        assert!(f.row(&fact).2.is_prior(), "{k:?}");
        let again = f.in_trajectory("task-1", "TrajectoryResolve", json!({"trajectory": "task-1", "verdict": "success"}));
        assert_eq!(again["error"]["code"], "conflict", "{k:?}: {again}");
        let r = f.in_trajectory("task-1", "Remember", json!({"text": "Backfills run at night.", "kind": "lesson"}));
        assert_eq!(
            r["data"]["written"][0]["status"], "active",
            "{k:?}: resolved trajectories stage nothing"
        );
    });
}

/// `failure` retires the staged lessons as `aborted` and counts against the used refs; the purge
/// aborts staged items of a trajectory idle for a day.
#[test]
fn failed_and_idle_trajectories_abort_their_staged_lessons() {
    both(|k| {
        let f = fx(k);
        let used = f.remember("Restart the worker pool after a config change.", "lesson");
        let a = f.in_trajectory(
            "task-2",
            "Remember",
            json!({"text": "Bump the pool size to 64.", "kind": "preference"}),
        );
        let a = a["data"]["written"][0]["ref"].as_str().unwrap().to_string();
        f.settle();
        let r = f.in_trajectory(
            "task-2",
            "TrajectoryResolve",
            json!({"trajectory": "task-2", "verdict": "failure", "used": [used]}),
        );
        assert_eq!(r["data"]["aborted"], 1, "{k:?}: {r}");
        assert_eq!(f.row(&a).0, Status::Retired, "{k:?}");
        assert_eq!(f.row(&a).1, Some(RetiredReason::Aborted), "{k:?}");
        let (_, _, u) = f.row(&used);
        assert!(close(u.beta, 2.5), "{k:?}: {u:?}");
        // An idle trajectory: the purge after a day aborts its staged lesson.
        let b = f.in_trajectory(
            "task-3",
            "Remember",
            json!({"text": "Cache the token for an hour.", "kind": "lesson"}),
        );
        let b = b["data"]["written"][0]["ref"].as_str().unwrap().to_string();
        agent_memory_core::write::maintain::purge_agent(&f.engine, &AGENT.to_string(), T0 + 3_600_000).unwrap();
        assert_eq!(f.row(&b).0, Status::Staged, "{k:?}: not idle yet");
        agent_memory_core::write::maintain::purge_agent(&f.engine, &AGENT.to_string(), T0 + 25 * 3_600_000).unwrap();
        assert_eq!(f.row(&b).0, Status::Retired, "{k:?}: idle for a day");
        let bad = f.agent_err("TrajectoryResolve", json!({"trajectory": "task-4", "verdict": "near_miss"}));
        assert_eq!(bad["error"]["code"], "invalid_input", "{k:?}");
    });
}

impl Fx {
    fn agent_err(&self, method: &str, input: Value) -> Value {
        self.call(
            &Caller::agent(AGENT, "dev_agt"),
            method,
            json!({"meta": {"agent": AGENT}, "input": input}),
        )
    }
}
