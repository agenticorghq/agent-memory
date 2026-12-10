//! C7a through the engine on both backends ([plan](../../../docs/plans/p2.md), decision D1): a new
//! memory is queued for lexical indexing instead of indexed by its own commit, and the pipeline
//! indexes the queue in one batch per round. Until then the lexical generator scores queued
//! memories in the core, so a memory is found by its words at once; a queued memory that is
//! retracted or purged before its round never reaches the index.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::model::enums::Status;
use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::read::lexical::{search, LexConfig};
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const T0: i64 = 1_796_256_000_000;
const AGENT: &str = "agt";

struct Fx {
    engine: Engine,
    backend: Arc<dyn Backend>,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let engine = Engine::open(
        EngineConfig::default(),
        inst.backend.clone(),
        Arc::new(VirtualClock::new(T0)),
        Arc::new(SeqIds::new(11)),
    );
    let f = Fx {
        engine,
        backend: inst.backend,
        _dir: inst.dir,
    };
    let r = f.call(
        &Caller::admin("adm"),
        "AgentCreate",
        json!({}),
        json!({"agent_id": AGENT, "display_name": "A"}),
    );
    assert!(r["error"].is_null(), "{r}");
    f
}

impl Fx {
    fn call(&self, caller: &Caller, method: &str, meta: Value, input: Value) -> Value {
        self.engine
            .handle_json(caller, method, &json!({"meta": meta, "input": input}).to_string())
            .to_amp_json()
            .to_value()
    }

    /// Remembers without running the pipeline: the memory stays queued.
    fn remember(&self, text: &str) -> String {
        let r = self.call(
            &Caller::agent(AGENT, "dev"),
            "Remember",
            json!({"agent": AGENT}),
            json!({"text": text}),
        );
        assert!(r["error"].is_null(), "{r}");
        r["data"]["written"][0]["ref"].as_str().unwrap().to_string()
    }

    fn settle(&self) {
        agent_memory_core::pipeline::run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
    }

    fn store(&self) -> Arc<dyn Store> {
        let rec = self.backend.registry().store_by_agent(&AGENT.to_string()).unwrap().unwrap();
        self.backend.open(&rec.id).unwrap()
    }

    /// The lexical generator's refs and scores for a query, best first.
    fn lexical(&self, q: &str) -> Vec<(String, f64)> {
        let s = self.store();
        let txn = s.read().unwrap();
        let f = MemoryFilter::current(T0 + 1);
        search(txn.as_ref(), &f, q, 10, &LexConfig::default())
            .unwrap()
            .hits
            .into_iter()
            .map(|(m, s)| (m.r#ref, s))
            .collect()
    }

    fn queued(&self) -> usize {
        let s = self.store();
        let txn = s.read().unwrap();
        txn.lexical_pending(&MemoryFilter::current(T0 + 1), false, 1_000).unwrap().len()
    }
}

#[test]
fn queued_memories_are_found_by_their_words_before_and_after_their_round() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = fx(kind);
        let base = [
            "The billing service runs nightly reconciliation against the ledger.",
            "Deploys need a green canary for thirty minutes first.",
            "The search team owns the ranking service and its dashboards.",
        ];
        for t in base {
            f.remember(t);
        }
        f.settle();
        assert_eq!(f.queued(), 0, "{kind:?}: the round indexed the queue");
        let fresh = f.remember("Zanzibar is the codename of the billing ledger migration.");
        let other = f.remember("The ledger migration needs a freeze window on Fridays.");
        if kind == BackendKind::SqliteNormal {
            assert_eq!(f.queued(), 2, "the new memories wait for their round");
        }
        // A word only the queued memory has: found at once, ranked first.
        let before = f.lexical("zanzibar ledger");
        assert_eq!(before.first().map(|h| h.0.as_str()), Some(fresh.as_str()), "{kind:?}: {before:?}");
        assert!(before.iter().any(|h| h.0 == other), "{kind:?}: {before:?}");
        f.settle();
        assert_eq!(f.queued(), 0);
        let after = f.lexical("zanzibar ledger");
        let order = |h: &[(String, f64)]| h.iter().map(|x| x.0.clone()).collect::<Vec<_>>();
        assert_eq!(order(&before), order(&after), "{kind:?}: the same order once indexed");
        if kind == BackendKind::SqliteNormal {
            // Queued, the core scores them as FTS5 does once they are indexed (the indexed rows'
            // own scores move: the index's statistics now count the queue).
            for r in [&fresh, &other] {
                let score = |h: &[(String, f64)]| h.iter().find(|x| &x.0 == r).unwrap().1;
                assert!((score(&before) - score(&after)).abs() < 1e-9, "{before:?} {after:?}");
            }
        }
    }
}

#[test]
fn a_queued_memory_scores_as_the_index_would() {
    // Same rows, one store queued and one indexed: equal scores (FTS5's formula in the core).
    let f = fx(BackendKind::SqliteNormal);
    let texts = [
        "Ledger reconciliation runs nightly for the billing service.",
        "Canary deploys hold for thirty minutes before full rollout.",
        "The ledger service is written in Rust and stores money as integers.",
    ];
    for t in texts {
        f.remember(t);
    }
    f.settle();
    let probe = f.remember("Ledger exports go to the finance bucket every Monday.");
    let queued = f.lexical("ledger finance monday");
    f.settle();
    let indexed = f.lexical("ledger finance monday");
    let score = |h: &[(String, f64)]| h.iter().find(|x| x.0 == probe).unwrap().1;
    // The queued scores use the index's statistics before the probe joined them: close, not equal.
    assert!(
        (score(&queued) - score(&indexed)).abs() / score(&indexed) < 0.25,
        "{queued:?} {indexed:?}"
    );
    assert_eq!(queued[0].0, probe);
    assert_eq!(indexed[0].0, probe);
}

#[test]
fn a_queued_memory_retracted_before_its_round_is_never_indexed() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = fx(kind);
        f.remember("The quarterly audit uses the Kestrel checklist.");
        f.settle();
        let gone = f.remember("Kestrel checklist step nine was dropped in March.");
        let r = f.call(
            &Caller::agent(AGENT, "dev"),
            "Forget",
            json!({"agent": AGENT}),
            json!({"refs": {"refs": [gone]}, "reason": "wrong"}),
        );
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        let hits = f.lexical("kestrel checklist");
        assert!(hits.iter().all(|h| h.0 != gone), "{kind:?}: {hits:?}");
        f.settle();
        let hits = f.lexical("kestrel checklist");
        assert_eq!(hits.len(), 1, "{kind:?}: {hits:?}");
        let s = f.store();
        let txn = s.read().unwrap();
        let rid = txn.by_ref(&gone).unwrap()[0];
        let m = txn.memories(&[rid]).unwrap().remove(0);
        assert_eq!(m.status, Status::Retired, "{kind:?}");
    }
}

#[test]
fn a_paused_pipeline_still_indexes_and_a_drain_empties_a_long_queue() {
    let f = fx(BackendKind::SqliteNormal);
    let agent = AGENT.to_string();
    f.engine.pause(Some(&agent));
    f.remember("The nightly export writes to the Osprey bucket.");
    assert_eq!(f.queued(), 1);
    assert_eq!(agent_memory_core::pipeline::run_round(&f.engine, &agent, false).unwrap(), 1);
    assert_eq!(f.queued(), 0, "indexing is not a stage: a paused agent's queue still drains");
    f.engine.resume(Some(&agent));
    // More than one round's batch, with every stage job done first: the drain still empties it.
    for i in 0..(agent_memory_core::pipeline::LEX_BATCH as usize + 40) {
        f.remember(&format!("Batch note {i} about the Osprey bucket rotation."));
    }
    f.settle();
    assert_eq!(f.queued(), 0);
    assert_eq!(f.lexical("osprey").len(), 10);
}
