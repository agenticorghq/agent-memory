//! C3 through the engine on both backends ([plan](../../../docs/plans/p2.md)): `epoch bump` makes
//! older lessons suspect and touches nothing else (recall §12); suspect lessons rank at 0.7 and
//! render under SUSPECT; a helpful rating or `revise restore` returns them in the current epoch.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::model::enums::{RetiredReason, Status};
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

    /// Status, retired reason and epoch.
    fn row(&self, r: &str) -> (Status, Option<RetiredReason>, u32) {
        let rid = self.rid(r);
        let m = self.store().read().unwrap().memories(&[rid]).unwrap().remove(0);
        (m.status, m.retired_reason, m.epoch)
    }

    fn bump(&self, label: &str, stack: Option<&str>) -> Value {
        let mut input = json!({"label": label});
        if let Some(s) = stack {
            input["stack"] = json!(s);
        }
        let r = self.call(
            &Caller::admin("adm"),
            "EpochBump",
            json!({"meta": {"agent": AGENT}, "input": input}),
        );
        assert!(r["error"].is_null(), "{r}");
        r["data"].clone()
    }

    fn remember_stack(&self, text: &str, kind: &str, stack: &str) -> String {
        let r = self.agent("Remember", json!({"text": text, "kind": kind, "stack": stack}));
        r["data"]["written"][0]["ref"].as_str().unwrap().to_string()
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

/// A bump makes the older lessons suspect and touches nothing else; a stack prefix narrows it;
/// what is written afterwards carries the new epoch; an agent cannot bump.
#[test]
fn a_bump_quarantines_older_lessons_only() {
    both(|k| {
        let f = fx(k);
        let lesson = f.remember_stack("Use runes for component state.", "lesson", "svelte@5");
        let other = f.remember_stack("Pin the Rust toolchain in CI.", "lesson", "rust@1.99");
        let fact = f.remember("The dashboard is written in Svelte.", "fact");
        let pref = f.remember("Prefer small pull requests.", "preference");
        f.settle();
        assert_eq!(f.row(&lesson).2, 1, "{k:?}: the first epoch");
        let out = f.bump("stack:svelte@6", Some("svelte"));
        assert_eq!(
            (out["epoch"].as_u64(), out["suspected"].as_u64()),
            (Some(2), Some(1)),
            "{k:?}: {out}"
        );
        assert_eq!(f.row(&lesson).0, Status::Suspect, "{k:?}");
        assert_eq!(f.row(&other).0, Status::Active, "{k:?}: another stack");
        assert_eq!(f.row(&fact).0, Status::Active, "{k:?}: facts are never touched");
        assert_eq!(f.row(&pref).0, Status::Active, "{k:?}: preferences are never touched");
        let fresh = f.remember("Check the bundle size after upgrading.", "lesson");
        assert_eq!(f.row(&fresh).2, 2, "{k:?}: written in the new epoch");
        let out = f.bump("model:claude-opus-5.5", None);
        assert_eq!(
            (out["epoch"].as_u64(), out["suspected"].as_u64()),
            (Some(3), Some(2)),
            "{k:?}: {out}"
        );
        assert_eq!(f.row(&other).0, Status::Suspect, "{k:?}");
        let r = f.call(
            &Caller::agent(AGENT, "dev_agt"),
            "EpochBump",
            json!({"meta": {"agent": AGENT}, "input": {"label": "x"}}),
        );
        assert!(!r["error"].is_null(), "{k:?}: admin only: {r}");
    });
}

/// Suspect lessons rank at 0.7 of their score and render under SUSPECT.
#[test]
fn suspect_lessons_rank_lower_and_are_labelled() {
    both(|k| {
        let f = fx(k);
        let q = "how to roll back the billing deploy";
        let a = f.remember("Roll back the billing deploy with the previous release tag.", "lesson");
        f.settle();
        let before = f.score(q, &a);
        f.bump("model:new", None);
        let after = f.score(q, &a);
        assert!((after / before - 0.7).abs() < 1e-3, "{k:?}: {after} / {before}");
        let r = f.call(
            &Caller::agent(AGENT, "dev_agt"),
            "Recall",
            json!({"meta": {"agent": AGENT, "render": "text"}, "input": {"query": q}}),
        );
        let text = r["data"]["text"].as_str().unwrap_or_default();
        assert!(text.contains("SUSPECT"), "{k:?}: {text}");
    });
}

/// A harmful rating keeps a suspect lesson suspect (and counts); one full-weight helpful rating
/// returns it to active in the current epoch; `revise restore` does the same.
#[test]
fn suspect_lessons_come_back_by_use_or_restore() {
    both(|k| {
        let f = fx(k);
        let a = f.remember("Run the linter before committing.", "lesson");
        let b = f.remember("Squash fixup commits before merging.", "lesson");
        f.settle();
        f.bump("model:new", None);
        f.agent("Feedback", json!({"refs": [a], "verdict": "harmful"}));
        assert_eq!(f.row(&a).0, Status::Suspect, "{k:?}");
        let u = f.store().read().unwrap().utilities(&[f.rid(&a)]).unwrap()[0].1;
        assert_eq!(u.obs, 1, "{k:?}: the harm counts");
        f.agent("Feedback", json!({"refs": [a], "verdict": "helpful", "weight": 0.25}));
        assert_eq!(f.row(&a).0, Status::Suspect, "{k:?}: shown, not used, is not proof");
        f.agent("Feedback", json!({"refs": [a], "verdict": "helpful"}));
        assert_eq!((f.row(&a).0, f.row(&a).2), (Status::Active, 2), "{k:?}: proven in epoch 2");
        f.agent("Revise", json!({"ref": b, "action": "restore"}));
        assert_eq!((f.row(&b).0, f.row(&b).2), (Status::Active, 2), "{k:?}: restored into epoch 2");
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

/// The cross-encoder (round 28) reorders by text alone; a suspect lesson keeps its 0.7 after it,
/// so it ranks below an active one the cross-encoder liked less.
#[test]
fn suspect_holds_after_the_cross_encoder() {
    both(|k| {
        let mut cfg = EngineConfig::default();
        cfg.recall.rerank_top = 20;
        cfg.recall.rerank_budget_ms = 1;
        let f = fx_with(k, cfg, Some(Arc::new(Tags)));
        let q = "how to roll back the billing deploy";
        let a = f.remember_stack("Roll back the billing deploy with the previous release tag.", "lesson", "svelte@5");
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
        f.bump("stack:svelte@6", Some("svelte"));
        assert_eq!(f.row(&a).0, Status::Suspect, "{k:?}");
        assert_eq!(order(), [b.clone(), a.clone()], "{k:?}: suspect still ranks at 0.7");
    });
}
