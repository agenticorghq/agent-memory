//! C4a2 through the engine on both backends ([plan](../../../docs/plans/p2.md)): `source read`
//! registers a manifest and queues `project` jobs; a worker claims them, submits the projection
//! with the chunk text, and V17 caps the trust (a paraphrase is `agent`; a verified verbatim quote
//! of a `system` source is `system`); a changed manifest marks memories stale and re-reading
//! supersedes them; export carries sources and their manifests (ingestion §9.2-§9.4).
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::model::enums::Trust;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::conformance::{dump, load};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const T0: i64 = 1_796_256_000_000;
const AGENT: &str = "agt";
const URI: &str = "https://wiki.example/docs/engineering-handbook.md";
const DEPLOY: &str = "Billing is never deployed on Fridays. Every billing deploy runs a 30-minute canary.";
const REVIEW: &str = "Every change needs a reviewer from the owning team.";

fn h(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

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
    f.admin("AgentCreate", json!({}), json!({"agent_id": AGENT, "display_name": "A"}));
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

    fn admin(&self, method: &str, meta: Value, input: Value) -> Value {
        let r = self.call(&Caller::admin("adm"), method, json!({"meta": meta, "input": input}));
        assert!(r["error"].is_null(), "{method}: {r}");
        r["data"].clone()
    }

    fn read(&self, chunks: &[(&str, &str)], authority: &str) -> Value {
        let chunks: Vec<Value> = chunks.iter().map(|(a, t)| json!({"anchor": a, "hash": h(t)})).collect();
        self.admin(
            "SourceRead",
            json!({"agent": AGENT}),
            json!({"uri": URI, "content_hash": h("whole"), "title": "Engineering_Handbook", "kind": "document",
                   "authority": authority, "chunks": chunks}),
        )
    }

    /// The claimed projection jobs, by anchor: (job, lease, input).
    fn claim(&self) -> Vec<(String, String, Value)> {
        let d = self.admin(
            "ExtractClaim",
            json!({}),
            json!({"worker": "w1", "kinds": ["projection"], "max": 8}),
        );
        d["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|j| {
                (
                    j["job"].as_str().unwrap().to_string(),
                    j["lease"].as_str().unwrap().to_string(),
                    serde_json::from_str(j["input_json"].as_str().unwrap()).unwrap(),
                )
            })
            .collect()
    }

    fn submit(&self, job: &(String, String, Value), anchor: &str, text: &str, payload: Value) -> Value {
        let r = self.submit_reply(job, anchor, text, payload);
        assert!(r["error"].is_null(), "{r}");
        r["data"].clone()
    }

    fn submit_reply(&self, job: &(String, String, Value), anchor: &str, text: &str, payload: Value) -> Value {
        self.call(
            &Caller::admin("adm"),
            "ExtractSubmit",
            json!({"meta": {}, "input": {"job": job.0, "lease": job.1, "payload_json": payload.to_string(),
                   "extractor": {"model": "m", "version": "1"}, "chunks": [{"anchor": anchor, "text": text}]}}),
        )
    }

    fn store(&self) -> Arc<dyn Store> {
        self.engine.store(AGENT).unwrap().unwrap()
    }

    /// The memories anchored to the source, current or not.
    fn anchored(&self) -> Vec<Memory> {
        let store = self.store();
        let txn = store.read().unwrap();
        let s = txn.source_by_uri(URI).unwrap().unwrap();
        let mut f = agent_memory_core::model::query::MemoryFilter::current(T0);
        f.at = agent_memory_core::model::query::TimeSel::Any;
        let mut q = agent_memory_core::model::query::MemoryQuery::new(f);
        q.source = Some(s.rid);
        q.limit = 100;
        txn.query(&q).unwrap().items
    }
}

#[test]
fn a_projection_lease_is_bound_to_the_claimed_manifest_and_current_rows() {
    both(|k| {
        let f = fx(k);
        f.read(&[("#deploy", DEPLOY)], "system");
        let claimed = f.claim();
        let old = job_for(&claimed, "#deploy");
        let revised = "Only the on-call lead can approve a deploy after a failed canary.";
        f.read(&[("#deploy", revised)], "system");
        let discarded = f.submit_reply(old, "#deploy", DEPLOY, json!({"memories": [{"text": DEPLOY, "quote": DEPLOY}]}));
        assert_eq!(discarded["error"]["code"], "conflict", "{k:?}: {discarded}");
        assert!(discarded["error"]["message"].as_str().unwrap().contains("stale_refs"));
        assert!(f.anchored().is_empty());

        let claimed = f.claim();
        let fresh = job_for(&claimed, "#deploy");
        assert_eq!(
            f.submit(fresh, "#deploy", revised, json!({"memories": [{"text": revised}]}))["memories"],
            1
        );
        let latest = "A failed canary blocks a deploy until automated health checks pass.";
        f.read(&[("#deploy", latest)], "system");
        let claimed = f.claim();
        let stale = job_for(&claimed, "#deploy");
        assert_eq!(stale.2["current"][0]["id"], "c1");
        let old = f.anchored().pop().unwrap();
        let store = f.store();
        let mut txn = store.write(WriteOpts::default()).unwrap();
        txn.update_memories(&[MemoryChange {
            rid: old.rid,
            valid_to: Some(Some(T0)),
            ..Default::default()
        }])
        .unwrap();
        txn.commit().unwrap();
        let rejected = f.submit_reply(
            stale,
            "#deploy",
            latest,
            json!({"memories": [{"text": latest, "supersedes": ["c1"]}]}),
        );
        assert_eq!(rejected["error"]["code"], "conflict", "{k:?}: {rejected}");
        assert_eq!(f.anchored().len(), 1);
    });
}

fn job_for<'a>(jobs: &'a [(String, String, Value)], anchor: &str) -> &'a (String, String, Value) {
    jobs.iter()
        .find(|j| j.2["chunks"][0]["anchor"] == anchor)
        .unwrap_or_else(|| panic!("no job for {anchor}"))
}

/// A first read queues each section and the whole document; V17 keeps paraphrases at `agent`,
/// lifts a verified quote of a `system` source to `system`, and rejects rules and stray anchors.
#[test]
fn a_read_is_projected_with_trust_caps() {
    both(|k| {
        let f = fx(k);
        let out = f.read(&[("#deploy", DEPLOY), ("review", REVIEW)], "system");
        assert_eq!(out["diff"]["added"], json!(["#deploy", "#review"]), "{k:?}: {out}");
        assert_eq!(out["diff"]["jobs"], 3, "{k:?}: the sections and the whole document");
        let e = f.call(
            &Caller::agent(AGENT, "dev_agt"),
            "SourceRead",
            json!({"meta": {"agent": AGENT}, "input": {"uri": URI, "content_hash": "x", "kind": ""}}),
        );
        assert_eq!(e["error"]["code"], "forbidden", "{k:?}: admin only: {e}");
        let jobs = f.claim();
        assert_eq!(jobs.len(), 3, "{k:?}");
        let deploy = job_for(&jobs, "#deploy");
        assert_eq!(deploy.2["source"]["authority"], "system");
        let r = f.submit(
            deploy,
            "#deploy",
            DEPLOY,
            json!({"memories": [
                {"anchor": "#deploy", "text": "Billing deploys wait for a green 30-minute canary.", "about": ["Billing"]},
                {"anchor": "#deploy", "text": "Billing is never deployed on Fridays.", "quote": "Billing is never deployed on Fridays."},
                {"anchor": "#deploy", "text": "Deploys are frozen on Mondays too.", "quote": "Deploys are frozen on Mondays."},
                {"anchor": "#review", "text": "A reviewer from the owning team signs off."}
              ],
              "rules": [{"text": "Never deploy billing on Fridays", "quote": "Billing is never deployed on Fridays."}]}),
        );
        assert_eq!(r["memories"], 3, "{k:?}: {r}");
        let reasons: Vec<String> = r["rejected"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["path"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(reasons, vec!["rules[0]", "memories[2].quote", "memories[3]"], "{k:?}: {r}");
        let ms = f.anchored();
        let trust = |t: &str| ms.iter().find(|m| m.text.starts_with(t)).unwrap().trust;
        assert_eq!(trust("Billing deploys wait"), Trust::Agent, "{k:?}: a paraphrase");
        assert_eq!(trust("Billing is never"), Trust::System, "{k:?}: a verified quote");
        assert_eq!(trust("Deploys are frozen"), Trust::Agent, "{k:?}: a quote that is not in the text");
        assert!(ms.iter().all(|m| m.source.as_ref().unwrap().anchor == "#deploy"));
        // The whole-document job takes the document memory; a wrong chunk text verifies nothing.
        let whole = job_for(&jobs, "#");
        let r = f.submit(
            whole,
            "#",
            "not the document",
            json!({"document": {"text": "Engineering handbook: how the backend team builds, reviews and deploys."},
                   "memories": [{"anchor": "#", "text": "The handbook is the source of deploy rules.", "quote": "not the document"}]}),
        );
        assert_eq!(r["memories"], 2, "{k:?}: {r}");
        assert!(f
            .anchored()
            .iter()
            .filter(|m| m.source.as_ref().unwrap().anchor == "#")
            .all(|m| m.trust == Trust::Agent));
    });
}

/// A changed manifest marks the section's memories stale and queues it again; a removed section
/// ends its memories; re-reading supersedes the stale ones through the claim's local ids.
#[test]
fn a_change_marks_stale_and_rereading_supersedes() {
    both(|k| {
        let f = fx(k);
        f.read(&[("#deploy", DEPLOY), ("#review", REVIEW)], "none");
        let jobs = f.claim();
        f.submit(
            job_for(&jobs, "#deploy"),
            "#deploy",
            DEPLOY,
            json!({"memories": [{"anchor": "#deploy", "text": "Billing deploys need a 30-minute canary."}]}),
        );
        f.submit(
            job_for(&jobs, "#review"),
            "#review",
            REVIEW,
            json!({"memories": [{"anchor": "#review", "text": "Changes need a reviewer from the owning team."}]}),
        );
        let deploy2 = "Billing deploys run a 45-minute canary.";
        let out = f.read(&[("#deploy", deploy2)], "none");
        assert_eq!(
            (
                out["diff"]["changed"].clone(),
                out["diff"]["removed"].clone(),
                out["diff"]["jobs"].clone()
            ),
            (json!(["#deploy"]), json!(["#review"]), json!(1)),
            "{k:?}: {out}"
        );
        assert_eq!(out["diff"]["stale_memories"], 2, "{k:?}");
        let ms = f.anchored();
        let old = ms.iter().find(|m| m.text.contains("30-minute")).unwrap().clone();
        let review = ms.iter().find(|m| m.text.contains("reviewer")).unwrap();
        assert!(old.stale && review.stale && review.valid_to.is_some(), "{k:?}");
        // Recall still finds the stale memory, marked, so the agent knows to re-read.
        agent_memory_core::pipeline::run_pending(&f.engine, &AGENT.to_string(), true).unwrap();
        let r = f.call(
            &Caller::agent(AGENT, "dev_agt"),
            "Recall",
            json!({"meta": {"agent": AGENT}, "input": {"query": "billing deploys canary"}}),
        );
        let hit = r["data"]["memories"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["ref"] == json!(old.r#ref))
            .cloned();
        assert_eq!(hit.map(|m| m["stale"].clone()), Some(json!(true)), "{k:?}: {r}");
        let jobs = f.claim();
        assert_eq!(jobs.len(), 1, "{k:?}");
        assert_eq!(jobs[0].2["current"][0]["id"], "c1", "{k:?}: {}", jobs[0].2);
        let r = f.submit(
            &jobs[0],
            "#deploy",
            deploy2,
            json!({"memories": [{"anchor": "#deploy", "text": "Billing deploys need a 45-minute canary.", "supersedes": ["c1", "c9"]}]}),
        );
        assert_eq!((r["memories"].clone(), r["superseded"].clone()), (json!(1), json!(1)), "{k:?}: {r}");
        let old = f.anchored().into_iter().find(|m| m.rid == old.rid).unwrap();
        assert!(old.valid_to.is_some(), "{k:?}: the stale memory is history now");
    });
}

/// Export and import carry the source with its authority and manifest.
#[test]
fn sources_round_trip_through_export() {
    for (from, to) in [
        (BackendKind::Memory, BackendKind::Sqlite),
        (BackendKind::Sqlite, BackendKind::Memory),
    ] {
        let f = fx(from);
        f.read(&[("#deploy", DEPLOY), ("#review", REVIEW)], "admin");
        let jobs = f.claim();
        f.submit(
            job_for(&jobs, "#deploy"),
            "#deploy",
            DEPLOY,
            json!({"memories": [{"anchor": "#deploy", "text": "Billing deploys need a 30-minute canary."}]}),
        );
        let stream = dump(&*f.store(), false, 7).unwrap();
        let src = stream.iter().find_map(|r| match r {
            ExportRecord::Source(s) => Some(s.clone()),
            _ => None,
        });
        let src = src.expect("a source record");
        assert_eq!((src.authority, src.chunks.len()), (SourceAuthority::Admin, 2), "{from:?}");
        let inst = to.make().unwrap();
        let id = inst
            .backend
            .create(&NewStore {
                store_id: "st-x".into(),
                agent: AGENT.into(),
                display_name: "x".into(),
                settings: vec![],
                created_at: 0,
            })
            .unwrap();
        let dst = inst.backend.open(&id).unwrap();
        load(&*dst, &stream, ConflictPolicy::Skip).unwrap();
        assert_eq!(dump(&*dst, false, 1_000).unwrap(), stream, "{from:?} -> {to:?}");
    }
}

/// Review fixes: a memory without an anchor takes the job's; a section takes at most 8; a short
/// or unrelated quote never lifts trust; what the worker keeps on a re-read is no longer stale; an
/// unchanged re-read does not project the whole document again.
#[test]
fn caps_defaults_and_rereads() {
    both(|k| {
        let f = fx(k);
        f.read(&[("#deploy", DEPLOY)], "system");
        let jobs = f.claim();
        let mut many: Vec<Value> = (0..9)
            .map(|i| json!({"text": format!("Deploy note number {i} about billing.")}))
            .collect();
        many.push(json!({"text": "Billing may be deployed on Fridays.", "quote": "Billing"}));
        let r = f.submit(job_for(&jobs, "#deploy"), "#deploy", DEPLOY, json!({ "memories": many }));
        assert_eq!(r["memories"], 8, "{k:?}: {r}");
        assert!(f
            .anchored()
            .iter()
            .all(|m| m.trust == Trust::Agent && m.source.as_ref().unwrap().anchor == "#deploy"));
        // A change marks the eight stale; a re-read that keeps them clears the marks.
        let changed = format!("{DEPLOY} Hotfixes skip the canary.");
        let out = f.read(&[("#deploy", &changed)], "system");
        assert_eq!(out["diff"]["jobs"], 1, "{k:?}: the whole document is unchanged: {out}");
        assert!(f.anchored().iter().all(|m| m.stale), "{k:?}");
        let jobs = f.claim();
        let deploy = jobs.iter().find(|j| j.2["chunks"][0]["anchor"] == "#deploy").unwrap();
        let r = f.submit(
            deploy,
            "#deploy",
            &changed,
            json!({"memories": [{"text": "Hotfixes skip the billing canary."}]}),
        );
        assert_eq!(r["memories"], 1, "{k:?}: {r}");
        assert!(f.anchored().iter().all(|m| !m.stale), "{k:?}: re-read");
    });
}
