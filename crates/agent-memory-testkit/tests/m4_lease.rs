//! The worker lease and privacy fences apply before the result can write derived rows.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::pipeline;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::storage::{Backend, JobKind, JobRid, MemoryFilter, MemoryQuery, NewJob, Origin, Store, WriteOpts};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::{backends::TempDir, BackendKind};
use serde_json::{json, Value};

const NOW: i64 = 1_796_256_000_000;
const AGENT: &str = "agt";
const URI: &str = "https://example.test/continuity.md";
const CHUNK: &str = "Every restore exercises the isolated backup first.";

struct Fixture {
    engine: Engine,
    backend: Arc<dyn Backend>,
    clock: Arc<VirtualClock>,
    _dir: Option<TempDir>,
}

impl Fixture {
    fn new(kind: BackendKind) -> Self {
        let backend = kind.make().unwrap();
        let clock = Arc::new(VirtualClock::new(NOW));
        let engine = Engine::open(
            EngineConfig {
                extract_jobs: true,
                reflection_threshold: 0.1,
                ..EngineConfig::default()
            },
            backend.backend.clone(),
            clock.clone(),
            Arc::new(SeqIds::new(1)),
        );
        let f = Self {
            engine,
            backend: backend.backend,
            clock,
            _dir: backend.dir,
        };
        ok(f.call("AgentCreate", json!({}), json!({"agent_id": AGENT, "display_name": "Test"})));
        f
    }

    fn call(&self, method: &str, meta: Value, input: Value) -> Value {
        self.engine
            .handle_json(&Caller::admin("admin"), method, &json!({"meta": meta, "input": input}).to_string())
            .to_amp_json()
            .to_value()
    }

    fn store(&self) -> Arc<dyn Store> {
        self.engine.store(AGENT).unwrap().unwrap()
    }

    fn source(&self, workspace: bool) {
        ok(self.call(
            "SourceRead",
            json!({"agent": AGENT}),
            json!({"uri": URI, "content_hash": blake3::hash(CHUNK.as_bytes()).to_hex().to_string(),
                   "kind": "document", "authority": "admin", "rule_policy": "adopt"}),
        ));
        if workspace {
            let store = self.store();
            let mut txn = store.write(WriteOpts::default()).unwrap();
            let rid = txn.source_by_uri(URI).unwrap().unwrap().rid;
            txn.enqueue(&[NewJob {
                kind: JobKind::ProjectWorkspace,
                target: agent_memory_core::write::source_read::job_target(rid, "#"),
                priority: 100,
                next_attempt_at: NOW,
            }])
            .unwrap();
            txn.commit().unwrap();
        }
    }

    fn claim(&self, kind: &str, lease_ms: u32) -> Value {
        let out = ok(self.call(
            "ExtractClaim",
            json!({}),
            json!({"worker": "worker", "agents": [AGENT], "kinds": [kind], "lease_ms": lease_ms}),
        ));
        let jobs = out["jobs"].as_array().unwrap();
        assert_eq!(jobs.len(), 1, "{out}");
        jobs[0].clone()
    }

    fn submit(&self, job: &Value, payload: &Value) -> Value {
        self.call(
            "ExtractSubmit",
            json!({}),
            json!({"job": job["job"], "lease": job["lease"], "payload_json": payload.to_string(),
                   "extractor": {"model": "fixture", "version": "1"}, "chunks": [{"anchor": "#", "text": CHUNK}]}),
        )
    }

    fn remember(&self, text: &str) -> Value {
        let r = self.engine.handle_json(
            &Caller::agent(AGENT, "operator"),
            "Remember",
            &json!({"meta": {"agent": AGENT}, "input": {"text": text, "kind": "event", "outcome": "failure", "intensity": 0.9}})
                .to_string(),
        );
        ok(r.to_amp_json().to_value())["written"][0]["ref"].clone()
    }

    fn forget_unrelated(&self) {
        let reference = self.remember("The coffee cupboard has a green door.");
        ok(self.call(
            "Forget",
            json!({"agent": AGENT}),
            json!({"purge": true, "reason": "remove an unrelated event", "refs": {"refs": [reference]}}),
        ));
    }

    fn derived(&self, origin: Origin) -> usize {
        let store = self.store();
        let txn = store.read().unwrap();
        let mut query = MemoryQuery::new(MemoryFilter::current(self.engine.now()));
        query.limit = 100;
        query.graph_min_stage = agent_memory_core::model::enums::Stage::Received;
        txn.query(&query).unwrap().items.into_iter().filter(|m| m.origin == origin).count()
    }
}

fn ok(reply: Value) -> Value {
    assert!(reply["error"].is_null(), "{reply}");
    reply["data"].clone()
}

fn conflict(reply: Value, why: &str) {
    assert_eq!(reply["error"]["code"], "conflict", "{reply}");
    assert!(reply["error"]["message"].as_str().unwrap().contains(why), "{reply}");
}

fn rid(job: &Value) -> JobRid {
    JobRid(job["job"].as_str().unwrap().split_once('@').unwrap().0.parse().unwrap())
}

fn projection_payload() -> Value {
    json!({"document": {"text": "The restore guide calls for an isolated backup exercise."}, "rules": [
        {"text": "Exercise the isolated backup for every restore", "quote": CHUNK, "target": "Restore", "polarity": "require"}
    ]})
}

#[test]
fn projection_workers_discard_results_after_forget_and_reclaim_current_sources() {
    for backend in [BackendKind::Memory, BackendKind::SqliteNormal] {
        for kind in ["projection", "workspace"] {
            let f = Fixture::new(backend);
            f.source(kind == "workspace");
            let old = f.claim(kind, 5_000);
            f.forget_unrelated();
            conflict(f.submit(&old, &projection_payload()), "stale_refs: content was forgotten");
            assert_eq!(f.derived(Origin::Projection), 0);
            assert!(f.store().read().unwrap().rules(None).unwrap().is_empty());
            let key = agent_memory_core::ingest::projection_rules::key(URI, "#", CHUNK);
            assert!(f.backend.registry().stores_with_rule(&key).unwrap().is_empty());

            let fresh = f.claim(kind, 5_000);
            assert_eq!(fresh["job"], old["job"]);
            assert_ne!(fresh["lease"], old["lease"]);
            assert_eq!(ok(f.submit(&fresh, &projection_payload()))["memories"], 1);
            assert_eq!(f.store().read().unwrap().rules(None).unwrap().len(), 1);
            assert_eq!(f.backend.registry().stores_with_rule(&key).unwrap(), [AGENT.to_string()]);
        }
    }
}

#[test]
fn reflection_discards_results_after_forget_without_consuming_the_evidence() {
    for backend in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = Fixture::new(backend);
        f.remember("The scheduler missed an alert when the lead worker restarted.");
        f.remember("A separate watchdog reported stalled workers during the last outage.");
        pipeline::run_pending(&f.engine, &AGENT.to_string(), true).unwrap();
        pipeline::decay::sleep_cycle(&f.engine, &AGENT.to_string()).unwrap();
        let old = f.claim("reflect", 5_000);
        f.forget_unrelated();
        let result = json!({"insights": [{"text": "Monitor the alert scheduler with a separate heartbeat.",
            "kind": "fact", "evidence": ["m1", "m2"]}]});
        conflict(f.submit(&old, &result), "stale_refs: content was forgotten");
        assert_eq!(f.derived(Origin::Reflection), 0);

        let fresh = f.claim("reflect", 5_000);
        assert_eq!(fresh["job"], old["job"]);
        assert_ne!(fresh["lease"], old["lease"]);
        assert_eq!(ok(f.submit(&fresh, &result))["memories"], 1);
        assert_eq!(f.derived(Origin::Reflection), 1);
    }
}

#[test]
fn missing_or_malformed_claim_metadata_cannot_apply_a_projection() {
    for backend in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = Fixture::new(backend);
        f.source(false);
        f.forget_unrelated();
        for key in ["privacy_epoch", "current"] {
            let job = f.claim("projection", 5_000);
            let store = f.store();
            let mut txn = store.write(WriteOpts::default()).unwrap();
            let mut mapping: Value = serde_json::from_str(&txn.job_payload(rid(&job)).unwrap().unwrap()).unwrap();
            assert_eq!(mapping["privacy_epoch"], 1, "{mapping}");
            if key == "privacy_epoch" {
                mapping.as_object_mut().unwrap().remove(key);
            } else {
                mapping[key] = json!([]);
            }
            assert!(txn
                .set_job_payload(rid(&job), &job["lease"].as_str().unwrap().to_owned(), &mapping.to_string())
                .unwrap());
            txn.commit().unwrap();
            conflict(f.submit(&job, &projection_payload()), "stale_refs:");
            assert_eq!(f.derived(Origin::Projection), 0);
            assert!(store.read().unwrap().rules(None).unwrap().is_empty());
        }
        assert_eq!(ok(f.submit(&f.claim("projection", 5_000), &projection_payload()))["memories"], 1);
    }
}

#[test]
fn a_legacy_episode_claim_can_prove_the_current_privacy_epoch() {
    let fixture: Value = serde_json::from_str(include_str!("data/extraction_episodes.json")).unwrap();
    let episode = &fixture["episodes"][0];
    for backend in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = Fixture::new(backend);
        f.forget_unrelated();
        ok(f.call(
            "Capture",
            json!({"agent": AGENT, "session": {"id": episode["session"]}, "content_trust": "person"}),
            json!({"events": [{"at": episode["at"], "episode": {"messages": episode["messages"]}}]}),
        ));
        let job = f.claim("episode", 5_000);
        let store = f.store();
        let mut txn = store.write(WriteOpts::default()).unwrap();
        let mut mapping: Value = serde_json::from_str(&txn.job_payload(rid(&job)).unwrap().unwrap()).unwrap();
        assert_eq!(mapping["epoch"], "1");
        mapping.as_object_mut().unwrap().remove("privacy_epoch");
        assert!(txn
            .set_job_payload(rid(&job), &job["lease"].as_str().unwrap().to_owned(), &mapping.to_string())
            .unwrap());
        txn.commit().unwrap();

        assert!(ok(f.submit(&job, &episode["output"]))["memories"].as_u64().unwrap() > 0);
        assert!(f.derived(Origin::Extracted) > 0);
    }
}

#[test]
fn an_expired_lease_is_rejected_before_another_worker_reclaims_it() {
    for backend in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = Fixture::new(backend);
        f.source(false);
        let job = f.claim("projection", 5_000);
        f.clock.advance(4_000).unwrap();
        let token = json!({"job": job["job"], "lease": job["lease"], "lease_ms": 10_000});
        ok(f.call("ExtractRenew", json!({}), token.clone()));
        f.clock.advance(10_000).unwrap();
        let stored = f.store().read().unwrap().leased_job(rid(&job)).unwrap().unwrap();
        assert_eq!(stored.token, job["lease"].as_str().unwrap());
        conflict(f.submit(&job, &projection_payload()), "the lease was lost");
        conflict(f.call("ExtractRenew", json!({}), token), "the lease was lost");
        conflict(
            f.call(
                "ExtractFail",
                json!({}),
                json!({"job": job["job"], "lease": job["lease"], "error": "late", "retryable": false}),
            ),
            "the lease was lost",
        );
        assert_eq!(f.derived(Origin::Projection), 0);

        let fresh = f.claim("projection", 5_000);
        assert_eq!(fresh["job"], job["job"]);
        assert_ne!(fresh["lease"], job["lease"]);
        assert_eq!(ok(f.submit(&fresh, &projection_payload()))["memories"], 1);
    }
}
