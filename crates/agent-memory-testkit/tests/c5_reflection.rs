//! C5 through the engine on both backends ([plan](../../../docs/plans/p2.md)): once the summed
//! salience of consolidated, unreflected memories passes the threshold, the sleep cycle queues one
//! `reflect` job; a worker claims it (`reflection/1`), and V18 keeps insights that cite at least two
//! of the job's memories. Applied insights are `agent` memories with origin `reflection`, linked to
//! their evidence, which then counts as reflected (ingestion §8).
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};

use agent_memory_core::model::enums::Trust;
use agent_memory_core::model::graph::Direction;
use agent_memory_core::model::memory::Origin;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_extract::{Error, Extractor, Request, Response, Usage, Worker};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const T0: i64 = 1_796_256_000_000;
const AGENT: &str = "agt";

/// Answers a reflection with one good insight (m1, m2), one citing one memory and one citing an
/// id outside the job.
#[derive(Default)]
struct Reflector {
    inputs: Mutex<Vec<Value>>,
    /// Finds nothing that generalizes.
    empty: bool,
}

impl Extractor for Reflector {
    fn id(&self) -> (String, String) {
        ("reflector".into(), "1".into())
    }

    fn extract(&self, req: &Request) -> Result<Response, Error> {
        assert_eq!(req.schema_id, "reflection/1");
        let input: Value = serde_json::from_str(req.input_json).unwrap();
        self.inputs.lock().unwrap().push(input);
        if self.empty {
            return Ok(Response {
                payload: json!({"insights": []}).to_string(),
                model: "reflector".into(),
                version: "1".into(),
                usage: Usage::default(),
            });
        }
        let payload = json!({"insights": [
            {"text": "Charge retries need an idempotency key, or timeouts double the charge", "kind": "lesson",
             "about": ["Billing"], "evidence": ["m1", "m2"], "confidence": 0.8},
            {"text": "One memory is not a pattern at all", "kind": "lesson", "evidence": ["m1"]},
            {"text": "An invented memory proves nothing here", "kind": "lesson", "evidence": ["m1", "m99"]}
        ]});
        Ok(Response {
            payload: payload.to_string(),
            model: "reflector".into(),
            version: "1".into(),
            usage: Usage::default(),
        })
    }
}

fn admin(e: &Engine, method: &str, meta: Value, input: Value) -> Value {
    let r = e
        .handle_json(&Caller::admin("adm"), method, &json!({"meta": meta, "input": input}).to_string())
        .to_amp_json()
        .to_value();
    assert!(r["error"].is_null(), "{method}: {r}");
    r["data"].clone()
}

fn remember(e: &Engine, text: &str) -> String {
    let r = e
        .handle_json(
            &Caller::agent(AGENT, "dev"),
            "Remember",
            &json!({"meta": {"agent": AGENT}, "input": {"text": text, "kind": "event", "outcome": "failure", "intensity": 0.9}})
                .to_string(),
        )
        .to_amp_json()
        .to_value();
    assert!(r["error"].is_null(), "{r}");
    r["data"]["written"][0]["ref"].as_str().unwrap().to_string()
}

#[test]
fn salient_unreflected_memories_are_reflected_by_the_worker() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let inst = kind.make().unwrap();
        let cfg = EngineConfig {
            extract_jobs: true,
            reflection_threshold: 0.1,
            ..EngineConfig::default()
        };
        let engine = Arc::new(Engine::open(
            cfg,
            inst.backend,
            Arc::new(VirtualClock::new(T0)),
            Arc::new(SeqIds::new(3)),
        ));
        admin(&engine, "AgentCreate", json!({}), json!({"agent_id": AGENT, "display_name": "A"}));
        let a = remember(
            &engine,
            "The billing retry loop doubled a customer's charge after a gateway timeout",
        );
        let b = remember(
            &engine,
            "Adding an idempotency key to the charge call stopped the duplicate charges",
        );
        let agent = AGENT.to_string();
        agent_memory_core::pipeline::run_pending(&engine, &agent, true).unwrap();
        agent_memory_core::pipeline::decay::sleep_cycle(&engine, &agent).unwrap();
        let reflector = Reflector::default();
        let w = Worker::new(&engine, &reflector, "builtin");
        let (stats, reports) = w.run(1, &[]);
        assert_eq!((stats.jobs, stats.failed), (1, 0), "{kind:?}: {reports:?}");
        let r = &reports[0];
        assert_eq!(r.memories, 1, "{kind:?}: {r:?}");
        let paths: Vec<&str> = r.rejected.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(paths, vec!["insights[1]", "insights[2]"], "{kind:?}: {r:?}");
        let input = reflector.inputs.lock().unwrap()[0].clone();
        let texts: Vec<&str> = input["memories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["text"].as_str().unwrap())
            .collect();
        assert!(texts.iter().any(|t| t.contains("doubled")), "{kind:?}: {input}");

        let store = engine.store(AGENT).unwrap().unwrap();
        let txn = store.read().unwrap();
        let rules = txn.rules(None).unwrap();
        assert!(rules.is_empty());
        let (ra, rb) = (txn.by_ref(&a).unwrap()[0], txn.by_ref(&b).unwrap()[0]);
        let links = txn.links(&[ra, rb], Direction::Out, Some(&[LinkType::Exemplifies]), 5).unwrap();
        assert_eq!(links.len(), 2, "{kind:?}: both cite the insight");
        let insight = txn.memories(&[links[0].to]).unwrap().pop().unwrap();
        assert_eq!((insight.origin, insight.trust), (Origin::Reflection, Trust::Agent), "{kind:?}");
        drop(txn);
        // Both are reflected now: the next sleep cycle queues nothing.
        agent_memory_core::pipeline::run_pending(&engine, &agent, true).unwrap();
        agent_memory_core::pipeline::decay::sleep_cycle(&engine, &agent).unwrap();
        let (stats, _) = w.run(1, &[]);
        assert_eq!(stats.jobs, 0, "{kind:?}");
    }
}

/// A reflection that finds nothing still moves the watermark: the same memories never queue
/// another job; new ones do.
#[test]
fn an_empty_reflection_is_not_repeated() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let inst = kind.make().unwrap();
        let cfg = EngineConfig {
            extract_jobs: true,
            reflection_threshold: 0.1,
            ..EngineConfig::default()
        };
        let clock = Arc::new(VirtualClock::new(T0));
        let engine = Arc::new(Engine::open(cfg, inst.backend, clock.clone(), Arc::new(SeqIds::new(3))));
        admin(&engine, "AgentCreate", json!({}), json!({"agent_id": AGENT, "display_name": "A"}));
        remember(
            &engine,
            "The billing retry loop doubled a customer's charge after a gateway timeout",
        );
        remember(
            &engine,
            "Adding an idempotency key to the charge call stopped the duplicate charges",
        );
        let agent = AGENT.to_string();
        let reflector = Reflector {
            empty: true,
            ..Default::default()
        };
        let w = Worker::new(&engine, &reflector, "builtin");
        agent_memory_core::pipeline::run_pending(&engine, &agent, true).unwrap();
        agent_memory_core::pipeline::decay::sleep_cycle(&engine, &agent).unwrap();
        assert_eq!(w.run(1, &[]).0.jobs, 1, "{kind:?}");
        agent_memory_core::pipeline::decay::sleep_cycle(&engine, &agent).unwrap();
        assert_eq!(w.run(1, &[]).0.jobs, 0, "{kind:?}: the same memories again");
        clock.advance(60_000).unwrap();
        remember(&engine, "A second gateway timeout retried the refund twice as well");
        remember(&engine, "Refund calls had no idempotency key either");
        agent_memory_core::pipeline::run_pending(&engine, &agent, true).unwrap();
        agent_memory_core::pipeline::decay::sleep_cycle(&engine, &agent).unwrap();
        assert_eq!(w.run(1, &[]).0.jobs, 1, "{kind:?}: new memories");
    }
}
