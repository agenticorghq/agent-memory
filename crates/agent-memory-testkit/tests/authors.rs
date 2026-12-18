//! Round 22 P1b closeout, item 3: the authors of captured content. An admin (host) capture of an
//! episode with authored messages records who said what (`set_message_authors`), creating the
//! person node of an unknown identity through B5's `put_identities`; the episode generator's x1.5
//! boost then applies. A feedback's author is linked with the mention role `author`. An agent
//! connection (a hook) never creates a node or an identity.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::*;
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const T0: i64 = 1_772_355_600_000;

struct Fx {
    clock: Arc<VirtualClock>,
    engine: Arc<Engine>,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Engine::open(EngineConfig::default(), inst.backend, clock.clone(), Arc::new(SeqIds::new(5)));
    let f = Fx {
        clock,
        engine: Arc::new(engine),
        _dir: inst.dir,
    };
    let r = f.call(
        &Caller::admin("adm"),
        "AgentCreate",
        json!({"meta": {}, "input": {"agent_id": "agt", "display_name": "A"}}),
    );
    assert!(r["error"].is_null(), "{r}");
    f
}

impl Fx {
    fn call(&self, c: &Caller, method: &str, req: Value) -> Value {
        self.engine.handle_json(c, method, &req.to_string()).to_amp_json().to_value()
    }

    fn host(&self, method: &str, input: Value) -> Value {
        self.call(
            &Caller::admin("adm"),
            method,
            json!({"meta": {"agent": "agt", "render": "text"}, "input": input}),
        )
    }

    fn hook(&self, method: &str, input: Value) -> Value {
        self.call(
            &Caller::agent("agt", "dev_agt"),
            method,
            json!({"meta": {"agent": "agt", "render": "text"}, "input": input}),
        )
    }

    fn episode(&self, by_host: bool, messages: Value) -> Value {
        let input = json!({"events": [{"at": "2026-03-01T10:00:00.000Z", "episode": {"messages": messages}}]});
        if by_host {
            self.host("Capture", input)
        } else {
            self.hook("Capture", input)
        }
    }

    fn store(&self) -> Arc<dyn Store> {
        self.engine.store("agt").unwrap().unwrap()
    }

    fn node(&self, identity: &str) -> Option<Node> {
        self.store().read().unwrap().node_by_identity(identity).unwrap()
    }
}

fn both(test: fn(BackendKind)) {
    test(BackendKind::Memory);
    test(BackendKind::SqliteNormal);
}

#[test]
fn an_authored_message_creates_the_person_and_gets_the_boost() {
    both(|kind| {
        let f = fx(kind);
        assert!(f.node("github:anaruiz").is_none());
        let r = f.episode(
            true,
            json!([
                {"role": "user", "text": "The canary gate blocked the deploy again today."},
                {"role": "user", "text": "The canary gate blocked the deploy again this week.",
                 "author": {"identity": "github:anaruiz", "name": "Ana Ruiz", "kind": "person"}}
            ]),
        );
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        // The unknown identity created a person node, linked through put_identities.
        let ana = f
            .node("github:anaruiz")
            .unwrap_or_else(|| panic!("{kind:?}: no node for the author"));
        assert_eq!((ana.name.as_str(), ana.kind.as_str()), ("Ana Ruiz", "person"), "{kind:?}");
        // Who said what is stored, by seq.
        let store = f.store();
        let r = store.read().unwrap();
        let ep = EpisodeRid(r.export_rids(ExportTable::Episode, 0, 10).unwrap()[0]);
        assert_eq!(r.message_authors(ep).unwrap(), vec![(1, ana.rid)], "{kind:?}");
        drop(r);
        // The episode generator: by BM25 alone the shorter message leads; with Ana as a seed the
        // message she said is boosted ahead (x1.5).
        let order = |about: Option<&str>| -> Vec<u64> {
            let mut input = json!({"query": "canary gate deploy"});
            if let Some(a) = about {
                input["about"] = json!([a]);
            }
            let r = f.hook("Recall", input);
            assert!(r["error"].is_null(), "{kind:?}: {r}");
            r["data"]["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| e["seq"].as_u64().unwrap())
                .collect()
        };
        assert!(order(None).is_empty(), "{kind:?}: no evidence before the episode");
        f.clock.advance(3_600_000).unwrap();
        assert_eq!(order(None), vec![0, 1], "{kind:?}: unseeded");
        let seeded = f.hook("Recall", json!({"query": "canary gate deploy", "about": ["github:anaruiz"]}));
        let ev = seeded["data"]["evidence"].as_array().unwrap();
        assert_eq!(ev[0]["seq"], 1, "{kind:?}: the seed's own message leads: {ev:?}");
        assert_eq!(ev[0]["author"], ana.r#ref.as_str(), "{kind:?}");
        // The registry's identity index knows the identity (forgetting a person fans out by it).
        let known = f
            .engine
            .store_manager()
            .backend()
            .registry()
            .stores_knowing("github:anaruiz")
            .unwrap();
        assert_eq!(known, vec!["agt".to_string()], "{kind:?}");
    });
}

#[test]
fn an_author_who_is_already_linked_is_found_and_a_hook_creates_nothing() {
    both(|kind| {
        let f = fx(kind);
        // A hook (an agent connection) names an identity no node holds: no node, no author.
        let r = f.episode(
            false,
            json!([{"role": "user", "text": "ben says the deploy gate is flaky",
                    "author": {"identity": "github:ben", "name": "Ben", "kind": "person"}}]),
        );
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        assert!(f.node("github:ben").is_none(), "{kind:?}: a hook creates no node");
        let store = f.store();
        let ep = EpisodeRid(store.read().unwrap().export_rids(ExportTable::Episode, 0, 10).unwrap()[0]);
        assert!(store.read().unwrap().message_authors(ep).unwrap().is_empty(), "{kind:?}");
        // The admin links Ben; the next hook capture resolves to him without creating anything.
        let r = f.host(
            "EntityLink",
            json!({"identity": "github:ben", "name": "Ben Okoro", "kind": "person"}),
        );
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        let ben = f.node("github:ben").unwrap();
        let r = f.episode(
            false,
            json!([{"role": "user", "text": "ben again about the gate",
                    "author": {"identity": "github:ben", "name": "Ben", "kind": "person"}}]),
        );
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        let r = store.read().unwrap();
        let rids = r.export_rids(ExportTable::Episode, 0, 10).unwrap();
        assert_eq!(rids.len(), 2, "{kind:?}");
        assert_eq!(r.message_authors(EpisodeRid(rids[1])).unwrap(), vec![(0, ben.rid)], "{kind:?}");
        // A bad author is refused with its field.
        drop(r);
        let bad = f.episode(
            true,
            json!([{"role": "user", "text": "x", "author": {"identity": "no spaces here", "name": "X"}}]),
        );
        assert_eq!(bad["error"]["field"], "events[0].messages[0].author.identity", "{kind:?}: {bad}");
    });
}

#[test]
fn a_feedbacks_author_is_linked_with_the_role_author() {
    both(|kind| {
        let f = fx(kind);
        let r = f.host(
            "Capture",
            json!({"events": [{"feedback": {"author": {"identity": "github:anaruiz", "name": "Ana Ruiz", "kind": "person"},
                                             "polarity": "correction", "text": "Do not deploy billing on Fridays."}}]}),
        );
        assert!(r["error"].is_null(), "{kind:?}: {r}");
        f.engine
            .drain(
                Some(&"agt".to_string()),
                std::time::Instant::now() + std::time::Duration::from_secs(30),
            )
            .unwrap();
        let ana = f
            .node("github:anaruiz")
            .unwrap_or_else(|| panic!("{kind:?}: no node for the author"));
        let store = f.store();
        let r = store.read().unwrap();
        let mems = r.export_rids(ExportTable::Memory, 0, 10).unwrap();
        let ms: Vec<MemRid> = mems.into_iter().map(MemRid).collect();
        let roles: Vec<(NodeRid, i32)> = r.mentions_in(&ms).unwrap().into_iter().map(|m| (m.node, m.role)).collect();
        assert_eq!(
            roles,
            vec![(ana.rid, agent_memory_proto::v1::MentionRole::Author as i32)],
            "{kind:?}: the author is an author, once, and not also a mention"
        );
    });
}
