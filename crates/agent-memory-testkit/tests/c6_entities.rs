//! C6 through the engine on both backends ([plan](../../../docs/plans/p2.md)): the link stage
//! resolves a near spelling of an existing name to its node (shingle Jaccard ≥ 0.82, keys of 6
//! characters or more, the same numbers, agreeing kinds) and keeps the spelling as an alias; it
//! never does so for people or agents, whose near pairs `review` lists for the admin unless their
//! external identities tell them apart (ingestion §11).
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::model::graph::Direction;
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

fn node_by_name(f: &Fx, name: &str) -> Node {
    let s = f.store();
    let txn = s.read().unwrap();
    txn.nodes_by_key(&[agent_memory_core::text::name_key(name)]).unwrap().remove(0)
}

#[test]
fn the_admin_merges_two_people_reads_follow_and_unmerge_restores_them() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = fx(kind);
        let a = f.remember(json!({"text": "Katherine Johnson reviews the orbit code", "kind": "fact",
                                  "about": ["Katherine_Johnson"], "entity_kinds": {"Katherine_Johnson": "person"}}));
        let b = f.remember(json!({"text": "The junior approved the release", "kind": "event",
                                  "about": ["Katherine_Johnson_Jr"], "entity_kinds": {"Katherine_Johnson_Jr": "person"},
                                  "triple": {"subject": "Katherine_Johnson_Jr", "predicate": "WORKS_ON", "object": "Orbit_Code"}}));
        let (ka, kb) = (node_by_name(&f, "Katherine_Johnson"), node_by_name(&f, "Katherine_Johnson_Jr"));
        assert_ne!(ka.rid, kb.rid);
        let meta = json!({"agent": AGENT});
        let r = f.admin(
            "EntityMerge",
            meta.clone(),
            json!({"from": kb.r#ref, "into": "Katherine_Johnson", "reason": "same person"}),
        );
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        assert_eq!(r["data"]["node"]["ref"], ka.r#ref.as_str(), "{kind:?}");
        // Names, refs and mentions answer as the survivor; its edges and mentions gather both.
        assert_eq!(node_by_name(&f, "Katherine_Johnson_Jr").rid, ka.rid, "{kind:?}");
        assert_eq!(f.about(&b)[0].rid, ka.rid, "{kind:?}");
        {
            let s = f.store();
            let txn = s.read().unwrap();
            assert_eq!(txn.node_by_ref(&kb.r#ref).unwrap()[0].rid, ka.rid, "{kind:?}");
            assert_eq!(txn.merged_into(&[kb.rid, ka.rid]).unwrap(), vec![(kb.rid, ka.rid)], "{kind:?}");
            let now = agent_memory_core::model::query::MemoryFilter::current(T0);
            let page = txn.mentions_of(ka.rid, MentionOrder::Recent, &now, 10).unwrap();
            let mut mems: Vec<MemRid> = page.items.iter().map(|m| m.memory).collect();
            mems.dedup();
            assert_eq!(mems.len(), 2, "{kind:?}: {:?}", page.items);
            assert!(page.items.iter().all(|m| m.node == ka.rid), "{kind:?}");
            let edges = txn.edges(&now, &[ka.rid], None, Direction::Out, None).unwrap();
            assert!(
                edges.len() == 1 && edges[0].subject == ka.rid && edges[0].predicate == "WORKS_ON",
                "{kind:?}: {edges:?}"
            );
        }
        let about = f.call(
            &Caller::agent(AGENT, "dev"),
            "About",
            json!({"agent": AGENT}),
            json!({"entity": "Katherine_Johnson"}),
        );
        assert!(about["error"].is_null(), "{kind:?}: {about}");
        // The review no longer lists the pair; a merged entity is not merged again.
        assert!(
            f.review()["data"]["merge_candidates"].as_array().is_none_or(|v| v.is_empty()),
            "{kind:?}"
        );
        let again = f.admin(
            "EntityMerge",
            meta.clone(),
            json!({"from": kb.r#ref, "into": ka.r#ref, "reason": "twice"}),
        );
        assert!(!again["error"].is_null(), "{kind:?}: {again}");
        // Undo: each stands alone again.
        let u = f.admin(
            "EntityUnmerge",
            meta.clone(),
            json!({"entity": kb.r#ref, "reason": "different people"}),
        );
        assert!(u["error"].is_null(), "{kind:?}: {u}");
        assert_eq!(node_by_name(&f, "Katherine_Johnson_Jr").rid, kb.rid, "{kind:?}");
        assert_eq!(f.about(&b)[0].rid, kb.rid, "{kind:?}");
        assert_eq!(f.about(&a)[0].rid, ka.rid, "{kind:?}");
        let twice = f.admin("EntityUnmerge", meta.clone(), json!({"entity": kb.r#ref, "reason": "again"}));
        assert_eq!(twice["error"]["code"], "not_found", "{kind:?}: {twice}");
        // Different identities are never merged.
        for (id, name) in [("github:kj", "Katherine_Johnson"), ("github:kjjr", "Katherine_Johnson_Jr")] {
            let l = f.admin("EntityLink", meta.clone(), json!({"identity": id, "name": name, "kind": "person"}));
            assert!(l["error"].is_null(), "{kind:?}: {l}");
        }
        let refused = f.admin(
            "EntityMerge",
            meta.clone(),
            json!({"from": kb.r#ref, "into": ka.r#ref, "reason": "x"}),
        );
        assert_eq!(refused["error"]["code"], "conflict", "{kind:?}: {refused}");
        // An agent may not merge.
        let denied = f.call(
            &Caller::agent(AGENT, "dev"),
            "EntityMerge",
            meta,
            json!({"from": kb.r#ref, "into": ka.r#ref, "reason": "x"}),
        );
        assert!(!denied["error"].is_null(), "{kind:?}: {denied}");
    }
}

#[test]
fn the_daily_consolidation_merges_near_duplicates_of_one_kind() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = fx(kind);
        f.remember(json!({"text": "The billing service owns charges", "kind": "fact",
                          "about": ["Billing_Service"], "entity_kinds": {"Billing_Service": "service"}}));
        let y = f.remember(json!({"text": "Billing svc was paged", "kind": "event",
                                  "about": ["Billing_Svc"], "entity_kinds": {"Billing_Svc": "service"}}));
        let (x, ys) = (node_by_name(&f, "Billing_Service"), node_by_name(&f, "Billing_Svc"));
        assert_ne!(x.rid, ys.rid, "{kind:?}: too far apart to fuzz at link time");
        // An alias brings them within reach of the daily pass.
        let l = f.admin(
            "EntityLink",
            json!({"agent": AGENT}),
            json!({"entity": "Billing_Svc", "aliases": ["Billing Services"]}),
        );
        assert!(l["error"].is_null(), "{kind:?}: {l}");
        agent_memory_core::pipeline::decay::sleep_cycle(&f.engine, &AGENT.to_string()).unwrap();
        assert_eq!(f.about(&y)[0].rid, x.rid, "{kind:?}: the newer node merged into the older");
        // People are left to the admin.
        let p = f.remember(
            json!({"text": "Ana Ruiz leads the team", "kind": "fact", "about": ["Ana_Ruizz"], "entity_kinds": {"Ana_Ruizz": "person"}}),
        );
        let q = f
            .remember(json!({"text": "Ana leads planning", "kind": "fact", "about": ["Ana_Ruiz"], "entity_kinds": {"Ana_Ruiz": "person"}}));
        let s = f.store();
        let txn = s.read().unwrap();
        txn.meta_value("entities_consolidated_at").unwrap();
        drop(txn);
        assert_ne!(f.about(&p)[0].rid, f.about(&q)[0].rid, "{kind:?}");
    }
}

/// The precision gate of A2-4 (plan C6): the fuzzy rule's precision on a name-variant set.
#[test]
fn fuzzy_resolution_precision_on_name_variants_is_at_least_0_95() {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/name_variants.json");
    let set: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    let (mut tp, mut fp, mut fneg) = (0u32, 0u32, 0u32);
    let mut wrong = Vec::new();
    for pair in set["pairs"].as_array().unwrap() {
        let key = |f: &str| agent_memory_core::text::name_key(pair[f].as_str().unwrap());
        let sim = agent_memory_core::text::name_similarity(&key("a"), &key("b"));
        let said = sim >= agent_memory_core::text::FUZZY_MIN;
        match (said, pair["same"].as_bool().unwrap()) {
            (true, true) => tp += 1,
            (true, false) => {
                fp += 1;
                wrong.push((pair.clone(), sim));
            }
            (false, true) => fneg += 1,
            _ => {}
        }
    }
    let precision = f64::from(tp) / f64::from(tp + fp).max(1.0);
    let recall = f64::from(tp) / f64::from(tp + fneg).max(1.0);
    println!("precision {precision:.3} recall {recall:.3} (tp {tp}, fp {fp}, fn {fneg}); false positives {wrong:?}");
    assert!(precision >= 0.95, "precision {precision:.3}: {wrong:?}");
    assert!(recall >= 0.5, "recall {recall:.3}");
}
