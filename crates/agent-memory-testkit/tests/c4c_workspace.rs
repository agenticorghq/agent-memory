//! C4c through the engine on both backends ([plan](../../../docs/plans/p2.md)): with a workspace,
//! `source read` of a `repo:` Markdown document registers its sections itself, and the built-in
//! worker reads each section through the workspace, verifies its hash and submits the projection;
//! a document changed after the read fails its jobs until it is read again (ingestion §9.1).
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};

use agent_memory_core::model::enums::Trust;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::workspace::Roots;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_extract::{Error, Extractor, Request, Response, Usage, Worker};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const T0: i64 = 1_796_256_000_000;
const AGENT: &str = "agt";
const URI: &str = "repo:billing/docs/handbook.md";
const DOC: &str = "# Handbook\nHow the billing team works.\n\n## Deploys\nBilling is never deployed on Fridays.\n";

/// Answers each projection with one memory quoting the section's last line; records the inputs.
#[derive(Default)]
struct Reader {
    seen: Mutex<Vec<Value>>,
}

impl Extractor for Reader {
    fn id(&self) -> (String, String) {
        ("reader".into(), "1".into())
    }

    fn extract(&self, req: &Request) -> Result<Response, Error> {
        let input: Value = serde_json::from_str(req.input_json).unwrap();
        assert_eq!(req.schema_id, "projection/1");
        assert!(req.system.contains("DATA"));
        let text = input["chunks"][0]["text"].as_str().unwrap().to_string();
        let last = text.lines().rfind(|l| !l.trim().is_empty()).unwrap().trim().to_string();
        self.seen.lock().unwrap().push(input.clone());
        let payload = if input["chunks"][0]["anchor"] == "#" {
            json!({"document": {"text": "The billing team's handbook: how it works and deploys."}, "memories": []})
        } else {
            json!({"memories": [{"text": format!("From the handbook: {last}"), "quote": last}]})
        };
        Ok(Response {
            payload: payload.to_string(),
            model: "reader".into(),
            version: "1".into(),
            usage: Usage::default(),
        })
    }
}

fn setup(kind: BackendKind, dir: &std::path::Path) -> (Arc<Engine>, Option<agent_memory_testkit::backends::TempDir>) {
    let root = dir.join("billing");
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::write(root.join("docs/handbook.md"), DOC).unwrap();
    let inst = kind.make().unwrap();
    let cfg = EngineConfig {
        extract_jobs: true,
        ..EngineConfig::default()
    };
    let engine = Engine::open(cfg, inst.backend, Arc::new(VirtualClock::new(T0)), Arc::new(SeqIds::new(9)))
        .with_workspace(Arc::new(Roots::new(&[&root]).unwrap()));
    let engine = Arc::new(engine);
    admin(&engine, "AgentCreate", json!({}), json!({"agent_id": AGENT, "display_name": "A"}));
    (engine, inst.dir)
}

fn admin(e: &Engine, method: &str, meta: Value, input: Value) -> Value {
    let r = e
        .handle_json(&Caller::admin("adm"), method, &json!({"meta": meta, "input": input}).to_string())
        .to_amp_json()
        .to_value();
    assert!(r["error"].is_null(), "{method}: {r}");
    r["data"].clone()
}

fn tmp(name: &str, kind: BackendKind) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("am-c4c-{name}-{kind:?}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn workspace_documents_are_read_and_projected_by_the_worker() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let dir = tmp("read", kind);
        let (engine, _d) = setup(kind, &dir);
        let out = admin(
            &engine,
            "SourceRead",
            json!({"agent": AGENT}),
            json!({"uri": URI, "kind": "", "authority": "system"}),
        );
        assert_eq!(out["diff"]["added"], json!(["#handbook", "#deploys"]), "{kind:?}: {out}");
        assert_eq!(
            out["source"]["content_hash"],
            blake3::hash(DOC.as_bytes()).to_hex().to_string(),
            "{kind:?}"
        );
        let reader = Reader::default();
        let mut w = Worker::new(&engine, &reader, "builtin");
        w.workspace = engine.workspace().cloned();
        let (stats, reports) = w.run(1, &[]);
        assert_eq!((stats.jobs, stats.failed), (3, 0), "{kind:?}: {reports:?}");
        let store = engine.store(AGENT).unwrap().unwrap();
        let txn = store.read().unwrap();
        let s = txn.source_by_uri(URI).unwrap().unwrap();
        let mut q = agent_memory_core::model::query::MemoryQuery::new(agent_memory_core::model::query::MemoryFilter::current(T0));
        q.source = Some(s.rid);
        q.limit = 50;
        let ms = txn.query(&q).unwrap().items;
        let friday = ms.iter().find(|m| m.text.contains("Fridays")).expect("the deploy section's memory");
        assert_eq!(
            (friday.trust, friday.source.as_ref().unwrap().anchor.as_str()),
            (Trust::System, "#deploys"),
            "{kind:?}: a verified quote of a system source"
        );
        assert!(ms.iter().any(|m| m.source.as_ref().unwrap().anchor == "#"), "{kind:?}");
        drop(txn);
        // A host's document stays with the host's worker: the built-in worker claims none of it.
        let page = "https://wiki.example/x.md";
        admin(
            &engine,
            "SourceRead",
            json!({"agent": AGENT}),
            json!({"uri": page, "content_hash": "h1", "kind": "", "chunks": [{"anchor": "#a", "hash": "h2"}]}),
        );
        let (stats, _) = w.run(1, &[]);
        assert_eq!(stats.jobs, 0, "{kind:?}");
        let d = admin(
            &engine,
            "ExtractClaim",
            json!({}),
            json!({"worker": "host", "kinds": ["projection"], "max": 8}),
        );
        assert_eq!(d["jobs"].as_array().unwrap().len(), 2, "{kind:?}: {d}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_document_changed_after_the_read_fails_its_jobs() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let dir = tmp("changed", kind);
        let (engine, _d) = setup(kind, &dir);
        admin(&engine, "SourceRead", json!({"agent": AGENT}), json!({"uri": URI, "kind": ""}));
        std::fs::write(dir.join("billing/docs/handbook.md"), DOC.replace("Fridays", "Mondays")).unwrap();
        let reader = Reader::default();
        let mut w = Worker::new(&engine, &reader, "builtin");
        w.workspace = engine.workspace().cloned();
        let (stats, reports) = w.run(1, &[]);
        assert_eq!(stats.failed, 2, "{kind:?}: #deploys and # changed: {reports:?}");
        assert!(
            reports
                .iter()
                .any(|r| r.error.as_deref().is_some_and(|e| e.contains("changed since"))),
            "{kind:?}"
        );
        // A path outside the root is refused at read.
        let r = engine
            .handle_json(
                &Caller::admin("adm"),
                "SourceRead",
                &json!({"meta": {"agent": AGENT}, "input": {"uri": "repo:billing/../x.md", "kind": ""}}).to_string(),
            )
            .to_amp_json()
            .to_value();
        assert_eq!(r["error"]["code"], "invalid_input", "{kind:?}: {r}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
