//! C6 through the engine on both backends ([plan](../../../docs/plans/p2.md)): the link stage
//! resolves a near spelling of an existing name to its node (shingle Jaccard ≥ 0.82, keys of 6
//! characters or more, the same numbers, agreeing kinds) and keeps the spelling as an alias; it
//! never does so for people or agents, whose near pairs `review` lists for the admin unless their
//! external identities tell them apart (ingestion §11).
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{SeqIds, VirtualClock};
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
        Arc::new(SeqIds::new(9)),
    );
    let f = Fx {
        engine,
        backend: inst.backend,
        _dir: inst.dir,
    };
    let r = f.admin("AgentCreate", json!({}), json!({"agent_id": AGENT, "display_name": "A"}));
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

    fn admin(&self, method: &str, meta: Value, input: Value) -> Value {
        self.call(&Caller::admin("adm"), method, meta, input)
    }

    fn remember(&self, input: Value) -> String {
        let r = self.call(&Caller::agent(AGENT, "dev"), "Remember", json!({"agent": AGENT}), input);
        assert!(r["error"].is_null(), "{r}");
        agent_memory_core::pipeline::run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
        r["data"]["written"][0]["ref"].as_str().unwrap().to_string()
    }

    fn store(&self) -> Arc<dyn Store> {
        let rec = self.backend.registry().store_by_agent(&AGENT.to_string()).unwrap().unwrap();
        self.backend.open(&rec.id).unwrap()
    }

    /// The nodes a memory mentions.
    fn about(&self, r: &str) -> Vec<Node> {
        let s = self.store();
        let txn = s.read().unwrap();
        let rid = txn.by_ref(r).unwrap()[0];
        let mut nodes: Vec<NodeRid> = txn.mentions_in(&[rid]).unwrap().into_iter().map(|m| m.node).collect();
        nodes.sort();
        nodes.dedup();
        txn.nodes(&nodes).unwrap()
    }

    fn review(&self) -> Value {
        let r = self.admin("Review", json!({"agent": AGENT}), json!({}));
        assert!(r["error"].is_null(), "{r}");
        r
    }
}

#[test]
fn a_near_spelling_resolves_to_the_existing_node_and_becomes_an_alias() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = fx(kind);
        let a = f.remember(json!({"text": "The kubernetes cluster runs the billing jobs", "kind": "fact",
                                  "about": ["Kubernetes_Cluster"], "entity_kinds": {"Kubernetes_Cluster": "service"}}));
        let b = f.remember(json!({"text": "Node pressure on the kubernetes clusters again", "kind": "event",
                                  "about": ["Kubernetes Clusters"]}));
        let (na, nb) = (f.about(&a), f.about(&b));
        assert_eq!(na.len(), 1, "{kind:?}: {na:?}");
        assert_eq!(nb.len(), 1, "{kind:?}: {nb:?}");
        assert_eq!(na[0].rid, nb[0].rid, "{kind:?}: one node");
        assert!(
            nb[0].aliases.iter().any(|x| x == "Kubernetes Clusters"),
            "{kind:?}: {:?}",
            nb[0].aliases
        );
        // The spelling now resolves exactly; a different number never fuzzes into it.
        let c = f.remember(json!({"text": "Project Alpha 2 shipped", "kind": "event", "about": ["Project_Alpha_2"]}));
        let d = f.remember(json!({"text": "Project Alpha 3 started", "kind": "event", "about": ["Project_Alpha_3"]}));
        assert_ne!(f.about(&c)[0].rid, f.about(&d)[0].rid, "{kind:?}: numbers differ");
        // A short name matches exactly only; another kind is not taken.
        let e = f.remember(json!({"text": "Redis is the cache", "kind": "fact", "about": ["Redis"]}));
        let g = f.remember(json!({"text": "Rediss is a typo service", "kind": "fact", "about": ["Rediss"]}));
        assert_ne!(f.about(&e)[0].rid, f.about(&g)[0].rid, "{kind:?}: short keys");
        let h = f.remember(json!({"text": "The billing service owns charges", "kind": "fact",
                                  "about": ["Billing_Service"], "entity_kinds": {"Billing_Service": "service"}}));
        let i = f.remember(json!({"text": "The billing services team meets Monday", "kind": "event",
                                  "about": ["Billing_Services"], "entity_kinds": {"Billing_Services": "team"}}));
        assert_ne!(f.about(&h)[0].rid, f.about(&i)[0].rid, "{kind:?}: kinds disagree");
    }
}

#[test]
fn people_are_never_fuzzed_and_review_lists_the_pair() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = fx(kind);
        let a = f.remember(json!({"text": "Katherine Johnson reviews the orbit code", "kind": "fact",
                                  "about": ["Katherine_Johnson"], "entity_kinds": {"Katherine_Johnson": "person"}}));
        let b = f.remember(json!({"text": "The junior approved the release", "kind": "event",
                                  "about": ["Katherine_Johnson_Jr"], "entity_kinds": {"Katherine_Johnson_Jr": "person"}}));
        let (na, nb) = (f.about(&a), f.about(&b));
        assert_ne!(na[0].rid, nb[0].rid, "{kind:?}: never merged by name");
        // A name with no kind hint that is near a person is not taken either.
        let c = f.remember(json!({"text": "Someone sent notes", "kind": "event", "about": ["Katherine_Johnsons"]}));
        assert!(f.about(&c)[0].rid != na[0].rid && f.about(&c)[0].rid != nb[0].rid, "{kind:?}");
        let r = f.review();
        let pairs = r["data"]["merge_candidates"].as_array().cloned().unwrap_or_default();
        assert_eq!(pairs.len(), 1, "{kind:?}: {r}");
        let names = [pairs[0]["a"]["name"].as_str().unwrap(), pairs[0]["b"]["name"].as_str().unwrap()];
        assert_eq!(names, ["Katherine_Johnson", "Katherine_Johnson_Jr"], "{kind:?}");
        assert!(pairs[0]["similarity"].as_f64().unwrap() >= 0.82);
        // Different external identities tell them apart.
        for (id, name) in [
            ("github:kjohnson", "Katherine_Johnson"),
            ("github:kjohnsonjr", "Katherine_Johnson_Jr"),
        ] {
            let l = f.admin(
                "EntityLink",
                json!({"agent": AGENT}),
                json!({"identity": id, "name": name, "kind": "person"}),
            );
            assert!(l["error"].is_null(), "{kind:?}: {l}");
        }
        let r = f.review();
        assert!(
            r["data"]["merge_candidates"].as_array().is_none_or(|v| v.is_empty()),
            "{kind:?}: {r}"
        );
        // An agent credential may not review.
        let denied = f.call(&Caller::agent(AGENT, "dev"), "Review", json!({"agent": AGENT}), json!({}));
        assert!(!denied["error"].is_null(), "{kind:?}: {denied}");
    }
}
