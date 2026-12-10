//! C5b through the engine on both backends ([plan](../../../docs/plans/p2.md)): each sleep cycle
//! replays the top unreplayed memories by `S × recency` against the memories that arrived after
//! them: a later outcome of the same trajectory is linked `FOLLOWED_BY` (with no signal, F1; one
//! arriving after the replay is linked by the next cycle), the
//! same claim from another session `SUPPORTS` it, and near vectors are linked `RELATED`. A memory
//! is replayed once; replay adds no use event (model §5, §6.1; ingestion §12).
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::model::graph::Direction;
use agent_memory_core::pipeline::replay;
use agent_memory_core::ports::{EmbedError, Embedder, EmbedderState, EmbeddingSpaceSpec, Purpose, SeqIds, VirtualClock};
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const T0: i64 = 1_796_256_000_000;
const AGENT: &str = "agt";
const DIMS: usize = 16;

/// Word-hash vectors: texts sharing most words are near.
struct Fake(EmbeddingSpaceSpec);

impl Embedder for Fake {
    fn space(&self) -> &EmbeddingSpaceSpec {
        &self.0
    }
    fn max_batch(&self) -> usize {
        8
    }
    fn state(&self) -> EmbedderState {
        EmbedderState::Ready
    }
    fn embed(&self, _: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        Ok(texts
            .iter()
            .map(|t| {
                let mut v = [0.0f32; DIMS];
                for w in t.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 2) {
                    let h = blake3::hash(w.to_lowercase().as_bytes());
                    for (x, b) in v.iter_mut().zip(h.as_bytes()) {
                        *x += f32::from(*b) / 255.0 - 0.5;
                    }
                }
                let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
                v.iter().map(|x| x / n).collect()
            })
            .collect())
    }
}

struct Fx {
    engine: Arc<Engine>,
    backend: Arc<dyn Backend>,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

fn fx(kind: BackendKind, batch: usize) -> Fx {
    let inst = kind.make().unwrap();
    let cfg = EngineConfig {
        replay_batch: batch,
        ..EngineConfig::default()
    };
    let engine = Engine::open(cfg, inst.backend.clone(), Arc::new(VirtualClock::new(T0)), Arc::new(SeqIds::new(7))).with_embedder(
        Arc::new(Fake(EmbeddingSpaceSpec {
            model: "fake".into(),
            weights_hash: "f".repeat(64),
            dims: DIMS as u32,
            pooling: "cls".into(),
            query_prefix: String::new(),
            doc_prefix: String::new(),
            max_tokens: 512,
            code_center: vec![0.0; DIMS],
        })),
    );
    let f = Fx {
        engine: Arc::new(engine),
        backend: inst.backend,
        _dir: inst.dir,
    };
    let r = f.call("AgentCreate", json!({}), json!({"agent_id": AGENT, "display_name": "A"}), true);
    assert!(r["error"].is_null(), "{r}");
    f
}

impl Fx {
    fn call(&self, method: &str, meta: Value, input: Value, admin: bool) -> Value {
        let caller = if admin { Caller::admin("adm") } else { Caller::agent(AGENT, "dev") };
        self.engine
            .handle_json(&caller, method, &json!({"meta": meta, "input": input}).to_string())
            .to_amp_json()
            .to_value()
    }

    fn remember(&self, session: &str, trajectory: Option<&str>, input: Value) -> String {
        let mut meta = json!({"agent": AGENT, "session": {"id": session}});
        if let Some(t) = trajectory {
            meta["trajectory"] = json!(t);
        }
        let r = self.call("Remember", meta, input, false);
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

    fn memory(&self, r: &str) -> Memory {
        let s = self.store();
        let txn = s.read().unwrap();
        let rid = txn.by_ref(r).unwrap()[0];
        txn.memories(&[rid]).unwrap().remove(0)
    }

    fn links(&self, r: &str) -> Vec<Link> {
        let m = self.memory(r);
        let s = self.store();
        let txn = s.read().unwrap();
        let mut out = txn.links(&[m.rid], Direction::Out, None, 100).unwrap();
        out.extend(txn.links(&[m.rid], Direction::In, None, 100).unwrap());
        out
    }
}

fn has(links: &[Link], from: &Memory, kind: LinkType, to: &Memory) -> bool {
    links.iter().any(|l| l.from == from.rid && l.kind == kind && l.to == to.rid)
}

#[test]
fn replay_links_late_outcomes_supporting_claims_and_related_memories_once() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = fx(kind, replay::BATCH);
        let salient = |text: &str| json!({"text": text, "kind": "event", "outcome": "failure", "intensity": 0.9});
        let a = f.remember(
            "s1",
            Some("t1"),
            salient("The billing retry loop doubled a customer charge after a gateway timeout"),
        );
        let fact = f.remember(
            "s1",
            None,
            json!({"text": "The billing service depends on the ledger service", "kind": "fact", "intensity": 0.8,
                   "triple": {"subject": "Billing_Service", "predicate": "DEPENDS_ON", "object": "Ledger_Service"}}),
        );
        f.settle();
        // What arrives later: the outcome of the same trajectory (a hook: recorded, no signal), the
        // same claim from another session, a near restatement, and an unrelated memory.
        let o = f.call(
            "Capture",
            json!({"agent": AGENT, "session": {"id": "s1"}, "trajectory": "t1"}),
            json!({"events": [{"outcome": {"source_kind": "ci", "outcome": "failure", "summary": "CI failed on the billing retry fix"}}]}),
            false,
        );
        assert!(o["error"].is_null(), "{o}");
        let outcome = o["data"]["accepted"][0]["ref"].as_str().unwrap().to_string();
        let again = f.remember(
            "s2",
            None,
            json!({"text": "Billing calls the ledger service for every charge", "kind": "fact",
                   "triple": {"subject": "Billing_Service", "predicate": "DEPENDS_ON", "object": "Ledger_Service"}}),
        );
        let near = f.remember(
            "s2",
            None,
            salient("The billing retry loop doubled a customer charge after a gateway timeout today"),
        );
        let other = f.remember("s3", None, salient("The office coffee machine broke on Monday morning"));
        f.settle();
        let (ma, mfact, mo, magain, mnear, mother) = (
            f.memory(&a),
            f.memory(&fact),
            f.memory(&outcome),
            f.memory(&again),
            f.memory(&near),
            f.memory(&other),
        );
        let (signals_before, support_before) = {
            let s = f.store();
            let txn = s.read().unwrap();
            let sup = txn.support_counts(&[mfact.rid]).unwrap().first().map_or(0, |x| x.1);
            (txn.signals_in(&[ma.rid]).unwrap().len(), sup)
        };
        let r = agent_memory_core::pipeline::decay::replay_agent(&f.engine, &AGENT.to_string()).unwrap();
        assert!(r.replayed >= 2, "{kind:?}: {r:?}");
        let la = f.links(&a);
        assert!(has(&la, &ma, LinkType::FollowedBy, &mo), "{kind:?}: the late outcome: {la:?}");
        assert!(has(&la, &ma, LinkType::Related, &mnear), "{kind:?}: the near restatement: {la:?}");
        assert!(!la.iter().any(|l| l.to == mother.rid || l.from == mother.rid), "{kind:?}: {la:?}");
        let lf = f.links(&fact);
        assert!(has(&lf, &magain, LinkType::Supports, &mfact), "{kind:?}: {lf:?}");
        let s = f.store();
        let txn = s.read().unwrap();
        assert_eq!(
            txn.signals_in(&[ma.rid]).unwrap().len(),
            signals_before,
            "F1: replay adds no signal"
        );
        assert_eq!(txn.support_counts(&[mfact.rid]).unwrap()[0].1, support_before + 1, "{kind:?}");
        drop(txn);
        // Replayed once: a second cycle links nothing new to them, except an outcome of their run
        // that arrived since (an outcome of another trajectory is not theirs).
        let late = |trajectory: &str, summary: &str| {
            let o = f.call(
                "Capture",
                json!({"agent": AGENT, "session": {"id": "s9"}, "trajectory": trajectory}),
                json!({"events": [{"outcome": {"source_kind": "ci", "outcome": "success", "summary": summary}}]}),
                false,
            );
            assert!(o["error"].is_null(), "{o}");
            o["data"]["accepted"][0]["ref"].as_str().unwrap().to_string()
        };
        let fixed = late("t1", "CI passed on the billing retry fix after the idempotency key");
        let unrelated = late("t2", "CI passed on the coffee machine inventory script");
        f.settle();
        let again = agent_memory_core::pipeline::decay::replay_agent(&f.engine, &AGENT.to_string()).unwrap();
        assert_eq!((again.related, again.supports, again.outcomes), (0, 0, 1), "{kind:?}: {again:?}");
        let la = f.links(&a);
        assert!(has(&la, &ma, LinkType::FollowedBy, &f.memory(&fixed)), "{kind:?}: {la:?}");
        assert!(!has(&la, &ma, LinkType::FollowedBy, &f.memory(&unrelated)), "{kind:?}: {la:?}");
        let third = agent_memory_core::pipeline::decay::replay_agent(&f.engine, &AGENT.to_string()).unwrap();
        assert_eq!(third.outcomes, 0, "{kind:?}: {third:?}");
    }
}

#[test]
fn a_zero_batch_turns_replay_off_and_the_sleep_cycle_runs_it() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let off = fx(kind, 0);
        let salient = |text: &str| json!({"text": text, "kind": "event", "outcome": "failure", "intensity": 0.9});
        off.remember("s1", None, salient("The deploy script removed the staging database by mistake"));
        off.remember(
            "s1",
            None,
            salient("The deploy script removed the staging database by mistake again"),
        );
        off.settle();
        let r = agent_memory_core::pipeline::decay::replay_agent(&off.engine, &AGENT.to_string()).unwrap();
        assert_eq!(r, replay::Replay::default(), "{kind:?}");
        let on = fx(kind, replay::BATCH);
        let a = on.remember("s1", None, salient("The deploy script removed the staging database by mistake"));
        let b = on.remember(
            "s1",
            None,
            salient("The deploy script removed the staging database by mistake again"),
        );
        on.settle();
        agent_memory_core::pipeline::decay::sleep_cycle(&on.engine, &AGENT.to_string()).unwrap();
        let (ma, mb) = (on.memory(&a), on.memory(&b));
        assert!(has(&on.links(&a), &ma, LinkType::Related, &mb), "{kind:?}");
    }
}
