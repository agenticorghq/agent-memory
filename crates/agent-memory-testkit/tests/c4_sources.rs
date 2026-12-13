//! C4a through the engine on both backends ([plan](../../../docs/plans/p2.md)): `remember --source`
//! registers the source (authority none) with its document node and anchors the memory; `list
//! --source/--anchor`, `group_by source`, `about <document>` and `forget --source` read and act on
//! the projection; export and import carry the anchors (ingestion §9.1, storage §3.6).
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::model::enums::Status;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::conformance::{dump, load};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const T0: i64 = 1_796_256_000_000;
const AGENT: &str = "agt";
const URI: &str = "https://wiki.example/docs/engineering-handbook.md";

struct Fx {
    engine: Arc<Engine>,
    clock: Arc<VirtualClock>,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Engine::open(EngineConfig::default(), inst.backend, clock.clone(), Arc::new(SeqIds::new(9)));
    let f = Fx {
        engine: Arc::new(engine),
        clock,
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

    fn try_agent(&self, method: &str, input: Value) -> Value {
        self.call(
            &Caller::agent(AGENT, "dev_agt"),
            method,
            json!({"meta": {"agent": AGENT}, "input": input}),
        )
    }

    fn agent(&self, method: &str, input: Value) -> Value {
        let r = self.try_agent(method, input);
        assert!(r["error"].is_null(), "{method}: {r}");
        r
    }

    fn read(&self, text: &str, anchor: &str, hash: Option<&str>) -> String {
        let mut source = json!({"uri": URI, "anchor": anchor});
        if let Some(h) = hash {
            source["hash"] = json!(h);
        }
        let r = self.agent("Remember", json!({"text": text, "source": source}));
        r["data"]["written"][0]["ref"].as_str().unwrap().to_string()
    }

    fn settle(&self) {
        agent_memory_core::pipeline::run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
    }

    fn store(&self) -> Arc<dyn Store> {
        self.engine.store(AGENT).unwrap().unwrap()
    }

    fn list(&self, input: Value) -> Vec<String> {
        let d = self.agent("List", input);
        let mut v: Vec<String> = d["data"]["memories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["ref"].as_str().unwrap().to_string())
            .collect();
        v.sort();
        v
    }
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

/// Remembering with a source registers it once (authority none, a document node), anchors each
/// memory to its chunk and counts the reads; the memory carries its anchor on the wire.
#[test]
fn remember_with_a_source_registers_and_anchors() {
    both(|k| {
        let f = fx(k);
        let whole = f.read("Engineering handbook: how the backend team builds, reviews and deploys.", "#", None);
        let deploy = f.read(
            "Billing deploys need a 30-minute green canary before full rollout.",
            "#deploy",
            Some("b3:9f2a"),
        );
        f.settle();
        let store = f.store();
        let txn = store.read().unwrap();
        let s = txn.source_by_uri(URI).unwrap().expect("registered");
        assert_eq!((s.reads, s.authority, s.rule_policy), (2, SourceAuthority::None, 0), "{k:?}");
        let node = txn.nodes(&[s.node]).unwrap().remove(0);
        assert_eq!(
            (node.name.as_str(), node.kind.as_str()),
            ("engineering_handbook", "document"),
            "{k:?}"
        );
        let rid = txn.by_ref(&deploy).unwrap()[0];
        let m = txn.memories(&[rid]).unwrap().remove(0);
        let a = m.source.expect("anchored");
        assert_eq!(
            (a.source, a.uri.as_str(), a.anchor.as_str(), a.hash.as_deref()),
            (s.rid, URI, "#deploy", Some("b3:9f2a"))
        );
        drop(txn);
        let d = f.agent("List", json!({"source": URI, "anchor": "#deploy"}));
        let w = &d["data"]["memories"][0]["source"];
        assert_eq!(
            (w["uri"].as_str(), w["anchor"].as_str(), w["hash"].as_str()),
            (Some(URI), Some("#deploy"), Some("b3:9f2a")),
            "{k:?}: {d}"
        );
        let _ = whole;
    });
}

/// `list --source` takes the URI, the `s-` ref or the document's name; `--anchor` narrows it;
/// `group_by source` counts by URI; `--anchor` alone and a bad URI are refused.
#[test]
fn list_and_group_by_source() {
    both(|k| {
        let f = fx(k);
        let whole = f.read("Engineering handbook: build, review and deploy rules.", "#", None);
        let deploy = f.read("Billing deploys need a green canary.", "#deploy", None);
        let other = f.agent("Remember", json!({"text": "Ana prefers short standups."}))["data"]["written"][0]["ref"]
            .as_str()
            .unwrap()
            .to_string();
        f.settle();
        let s_ref = f.store().read().unwrap().source_by_uri(URI).unwrap().unwrap().r#ref;
        let all = sorted(vec![whole.clone(), deploy.clone()]);
        assert_eq!(f.list(json!({"source": URI})), all, "{k:?}: by URI");
        assert_eq!(f.list(json!({"source": s_ref})), all, "{k:?}: by ref");
        assert_eq!(f.list(json!({"source": "Engineering_Handbook"})), all, "{k:?}: by name");
        assert_eq!(f.list(json!({"source": URI, "anchor": "#deploy"})), vec![deploy.clone()], "{k:?}");
        let c = f.agent("List", json!({"mode": "count", "group_by": "source"}));
        let mut g: Vec<(String, u64)> = c["data"]["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| (g["key"].as_str().unwrap().to_string(), g["count"].as_u64().unwrap()))
            .collect();
        g.sort();
        assert_eq!(g, vec![(String::new(), 1), (URI.to_string(), 2)], "{k:?}: {c}");
        let e = f.try_agent("List", json!({"anchor": "#deploy"}));
        assert_eq!(e["error"]["field"], "anchor", "{k:?}: {e}");
        let e = f.try_agent("List", json!({"source": "https://nowhere.example/x"}));
        assert_eq!(e["error"]["code"], "not_found", "{k:?}: {e}");
        let e = f.try_agent(
            "Remember",
            json!({"text": "A takeaway from a page.", "source": {"uri": "has space"}}),
        );
        assert_eq!(e["error"]["field"], "source.uri", "{k:?}: {e}");
        let _ = other;
    });
}

/// `about <document>` shows the projection by anchor in its sources section (not in facts); for
/// another entity, the documents its memories came from.
#[test]
fn about_a_document_shows_its_projection() {
    both(|k| {
        let f = fx(k);
        let whole = f.read("Engineering handbook: build, review and deploy rules.", "#", None);
        let deploy = f.read("Billing deploys need a green canary before rollout.", "#deploy", None);
        f.settle();
        let d = f.agent("About", json!({"entity": "engineering_handbook"}));
        let items = d["data"]["sources"]["items"].as_array().unwrap_or_else(|| panic!("{k:?}: {d}"));
        assert_eq!(items.len(), 1, "{k:?}: {d}");
        assert_eq!(items[0]["source"]["uri"], URI);
        let refs: Vec<&str> = items[0]["memories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["ref"].as_str().unwrap())
            .collect();
        assert_eq!(refs, vec![whole.as_str(), deploy.as_str()], "{k:?}: whole-document memory first");
        let facts = d["data"]["facts"]["items"].as_array().cloned().unwrap_or_default();
        assert!(facts.iter().all(|m| m["ref"] != json!(deploy)), "{k:?}: not repeated in facts: {d}");
    });
}

#[test]
fn about_withholds_a_projection_whose_current_version_is_newer_than_the_read() {
    both(|k| {
        let f = fx(k);
        let before = f.read("The handbook used the hazel deployment marker.", "#rollout", None);
        f.settle();
        f.clock.advance(60_000).unwrap();
        let after = f.read("The handbook uses the willow deployment marker.", "#canary", None);
        f.settle();
        let historical = f.agent(
            "About",
            json!({"entity": "engineering_handbook", "as_of": agent_memory_proto::time::format_ms(T0)}),
        );
        assert!(
            historical["data"]["sources"]["items"].as_array().is_none_or(Vec::is_empty),
            "{k:?}: {historical}"
        );
        assert!(!historical.to_string().contains(&after), "{k:?}: {historical}");
        assert!(!historical.to_string().contains(&before), "{k:?}: {historical}");
        let current = f.agent("About", json!({"entity": "engineering_handbook"}));
        assert!(current["data"]["sources"].to_string().contains(&after), "{k:?}: {current}");
    });
}

/// `forget --source` retracts the memories anchored to the document and nothing else.
#[test]
fn forget_by_source() {
    both(|k| {
        let f = fx(k);
        let a = f.read("Engineering handbook: build, review and deploy rules.", "#", None);
        let b = f.read("Billing deploys need a green canary.", "#deploy", None);
        let other = f.agent("Remember", json!({"text": "Ana prefers short standups."}))["data"]["written"][0]["ref"]
            .as_str()
            .unwrap()
            .to_string();
        f.settle();
        let out = f.agent("Forget", json!({"source": "engineering_handbook", "reason": "superseded"}));
        assert_eq!(out["data"]["retracted"].as_u64(), Some(2), "{k:?}: {out}");
        let store = f.store();
        let txn = store.read().unwrap();
        for (r, want) in [(&a, Status::Retired), (&b, Status::Retired), (&other, Status::Active)] {
            let rid = txn.by_ref(r).unwrap()[0];
            assert_eq!(txn.memories(&[rid]).unwrap()[0].status, want, "{k:?}: {r}");
        }
    });
}

/// Export and import carry the anchors: the stream loads into the other backend unchanged.
#[test]
fn anchors_round_trip_through_export() {
    for (from, to) in [
        (BackendKind::Memory, BackendKind::Sqlite),
        (BackendKind::Sqlite, BackendKind::Memory),
    ] {
        let f = fx(from);
        f.read("Engineering handbook: build, review and deploy rules.", "#", None);
        f.read("Billing deploys need a green canary.", "#deploy", Some("b3:9f2a"));
        f.settle();
        let stream = dump(&*f.store(), false, 7).unwrap();
        let anchored = stream
            .iter()
            .filter(|r| matches!(r, ExportRecord::Memory(m) if m.source.is_some()))
            .count();
        assert_eq!(anchored, 2, "{from:?}");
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
        let s = dst.read().unwrap().source_by_uri(URI).unwrap().expect("recreated");
        assert_eq!(s.r#ref, f.store().read().unwrap().source_by_uri(URI).unwrap().unwrap().r#ref);
    }
}

/// Review fixes: two sources with the same file name get entities of their own; an anchor without
/// `#` is the same anchor; `about` on one document keeps memories anchored to another; a purge
/// takes the sources with it.
#[test]
fn same_names_anchors_and_purge() {
    both(|k| {
        let f = fx(k);
        let r = |uri: &str, anchor: &str, text: &str| {
            let d = f.agent("Remember", json!({"text": text, "source": {"uri": uri, "anchor": anchor}}));
            d["data"]["written"][0]["ref"].as_str().unwrap().to_string()
        };
        let a = r("repo:acme/README.md", "setup", "The acme readme explains local setup.");
        let b = r("https://wiki.example/README.md", "#", "The wiki readme is the team's front page.");
        let x = f.agent(
            "Remember",
            json!({"text": "The handbook links the billing runbook.", "about": ["engineering_handbook"],
                   "source": {"uri": "repo:acme/billing-runbook.md"}}),
        )["data"]["written"][0]["ref"]
            .as_str()
            .unwrap()
            .to_string();
        f.read("Engineering handbook: build, review and deploy rules.", "#", None);
        f.settle();
        {
            let store = f.store();
            let txn = store.read().unwrap();
            let s1 = txn.source_by_uri("repo:acme/README.md").unwrap().unwrap();
            let s2 = txn.source_by_uri("https://wiki.example/README.md").unwrap().unwrap();
            assert_ne!(s1.node, s2.node, "{k:?}: one entity per source");
            let kinds: Vec<String> = txn.nodes(&[s1.node, s2.node]).unwrap().into_iter().map(|n| n.kind).collect();
            assert_eq!(kinds, vec!["file".to_string(), "document".to_string()], "{k:?}");
        }
        assert_eq!(
            f.list(json!({"source": "repo:acme/README.md", "anchor": "#setup"})),
            vec![a.clone()],
            "{k:?}"
        );
        assert_eq!(
            f.list(json!({"source": "repo:acme/README.md", "anchor": "setup"})),
            vec![a.clone()],
            "{k:?}"
        );
        let d = f.agent("About", json!({"entity": "engineering_handbook"}));
        assert!(d.to_string().contains(&x), "{k:?}: the runbook memory still shows: {d}");
        f.call(
            &Caller::admin("adm"),
            "Forget",
            json!({"meta": {"agent": AGENT}, "input": {"agent_wide": true, "reason": "reset"}}),
        );
        assert!(
            f.store().read().unwrap().source_by_uri("repo:acme/README.md").unwrap().is_none(),
            "{k:?}: purged"
        );
        let again = r("repo:acme/README.md", "setup", "The acme readme explains local setup.");
        assert_eq!(f.list(json!({"source": "README"})).len(), 1, "{k:?}: {again}");
        let _ = b;
    });
}
