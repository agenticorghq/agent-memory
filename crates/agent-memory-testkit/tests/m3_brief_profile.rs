//! Credential and source boundaries for Context brief hydration, on both stores.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::{backends::TempDir, BackendKind};
use serde_json::{json, Value};

const AGENT: &str = "brief";
const NOW: i64 = 1_767_268_800_000;

struct Fixture {
    engine: Engine,
    _dir: Option<TempDir>,
}

impl Fixture {
    fn new(kind: BackendKind) -> Self {
        let store = kind.make().unwrap();
        let f = Self {
            engine: Engine::open(
                EngineConfig::default(),
                store.backend,
                Arc::new(VirtualClock::new(NOW)),
                Arc::new(SeqIds::new(319)),
            ),
            _dir: store.dir,
        };
        f.admin("AgentCreate", json!({"agent_id": AGENT, "display_name": "Brief agent"}));
        f
    }

    fn call(&self, caller: &Caller, op: &str, meta: Value, input: Value) -> Value {
        self.engine
            .handle_json(caller, op, &json!({"meta": meta, "input": input}).to_string())
            .to_amp_json()
            .to_value()
    }

    fn admin(&self, op: &str, input: Value) -> Value {
        let r = self.call(&Caller::admin("adm_root"), op, json!({"agent": AGENT}), input);
        assert!(r["error"].is_null(), "{op}: {r}");
        r
    }

    fn context(&self, caller: &Caller, user: Option<&str>, task: &str) -> Value {
        let mut input = json!({"brief": true, "task": task, "max_tokens": 1024, "include_primer": false});
        if let Some(user) = user {
            input["bound_user"] = json!(user);
        }
        let r = self.call(caller, "Context", json!({"agent": AGENT, "render": "text"}), input);
        assert!(r["error"].is_null(), "{r}");
        r["data"].clone()
    }

    fn settle(&self) {
        agent_memory_core::pipeline::run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
    }
}

fn node(r: &Value, field: &str) -> String {
    r["data"]["node"][field].as_str().unwrap().to_string()
}

fn has_entry(data: &Value, section: &str, text: &str) -> bool {
    data["brief"]["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|e| e["section"] == section && e["text"].as_str().is_some_and(|s| s.contains(text)))
}

#[test]
fn hydration_requires_the_credential_binding_and_never_uses_a_display_name() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = Fixture::new(kind);
        f.admin(
            "Remember",
            json!({
                "kind": "preference", "about": ["Alex"], "entity_kinds": {"Alex": "person"},
                "text": "oldaliasstyle is the preferred reply format"
            }),
        );
        f.settle();
        let ice = f.admin(
            "EntityLink",
            json!({
                "identity": "person:ice", "name": "Alex", "kind": "person", "bind_credential": "dev_ice"
            }),
        );
        let fire = f.admin(
            "EntityLink",
            json!({
                "identity": "person:fire", "name": "Alex", "kind": "person", "bind_credential": "dev_fire"
            }),
        );
        let ice_ref = node(&ice, "ref");
        let fire_ref = node(&fire, "ref");
        assert_ne!(ice_ref, fire_ref);
        for (person, marker) in [("person:ice", "glacialstyle"), ("person:fire", "moltenstyle")] {
            f.admin(
                "Remember",
                json!({
                    "kind": "preference", "about": [person], "text": format!("{marker} is the preferred reply format")
                }),
            );
            f.admin(
                "IdentityEdit",
                json!({
                    "facet": "relationship", "counterpart": person, "text": format!("{marker} relationship"), "reason": "fixture"
                }),
            );
        }
        f.admin(
            "Remember",
            json!({
                "kind": "fact", "text": "Alex is working toward a quartzgoal.",
                "triple": {"subject": "person:ice", "predicate": "HAS_GOAL", "object": "quartzgoal"}
            }),
        );
        f.admin(
            "Remember",
            json!({"kind": "fact", "text": "The release checklist covers rollout and rollback."}),
        );
        f.admin(
            "Remember",
            json!({
                "kind": "fact", "about": ["person:fire"], "text": "The rollout uses the private firemark address."
            }),
        );
        f.settle();

        let a = Caller::agent(AGENT, "dev_ice");
        let b = Caller::agent(AGENT, "dev_fire");
        let unlinked = Caller::agent(AGENT, "dev_third");
        let task = "release rollout glacialstyle moltenstyle firemark Alex";
        let own = f.context(&a, Some(&ice_ref), task);
        assert_eq!(own["brief"]["user_status"], "bound", "{kind:?}: {own}");
        assert!(has_entry(&own, "user", "glacialstyle"), "{kind:?}: {own}");
        assert!(has_entry(&own, "user", "quartzgoal"), "{kind:?}: {own}");
        assert!(has_entry(&own, "relationship", "glacialstyle"), "{kind:?}: {own}");
        assert!(has_entry(&own, "task", "release checklist"), "{kind:?}: {own}");
        assert!(!own.to_string().contains("moltenstyle"), "{kind:?}: {own}");
        assert!(!own.to_string().contains("firemark"), "{kind:?}: {own}");
        assert!(!own.to_string().contains("oldaliasstyle"), "{kind:?}: {own}");
        for (caller, user) in [
            (&a, Some(fire_ref.as_str())),
            (&b, Some(ice_ref.as_str())),
            (&unlinked, Some("person:ice")),
            (&a, Some("Alex")),
            (&a, Some("person:unknown")),
            (&a, None),
        ] {
            let denied = f.context(caller, user, task);
            assert_eq!(
                denied["brief"]["user_status"],
                if user.is_some() { "unavailable" } else { "unbound" }
            );
            for marker in ["glacialstyle", "moltenstyle", "firemark"] {
                assert!(!denied.to_string().contains(marker), "{kind:?}: {denied}");
            }
        }
        let denied_bind = f.call(
            &a,
            "EntityLink",
            json!({"agent": AGENT}),
            json!({
                "entity": fire_ref, "bind_credential": "dev_ice"
            }),
        );
        assert_eq!(denied_bind["error"]["code"], "forbidden");
        let by_name = f.call(
            &Caller::admin("adm_root"),
            "EntityLink",
            json!({"agent": AGENT}),
            json!({
                "entity": "Alex", "bind_credential": "dev_ice"
            }),
        );
        assert_eq!(by_name["error"]["code"], "invalid_input");

        f.admin("EntityLink", json!({"entity": node(&fire, "id"), "bind_credential": "dev_ice"}));
        assert_eq!(f.context(&a, Some("person:ice"), "")["brief"]["user_status"], "unavailable");
        let rebound = f.context(&a, Some("person:fire"), "");
        assert_eq!(rebound["brief"]["user_status"], "bound", "{rebound}");
        assert!(has_entry(&rebound, "user", "moltenstyle"), "{rebound}");
        assert!(!rebound.to_string().contains("glacialstyle"), "{rebound}");
    }
}

#[test]
fn task_hits_obey_current_time_and_cited_episode_eligibility() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = Fixture::new(kind);
        f.admin(
            "EntityLink",
            json!({
                "identity": "person:caller", "name": "Arun", "kind": "person", "bind_credential": "dev_caller"
            }),
        );
        let host = Caller::admin("adm_root");
        let meta = json!({"agent": AGENT, "session": {"id": "m3_sources"}});
        let good = "The slategate uses a checksum for each manifest.";
        let hidden = "The slategate private turn includes the blackorchid marker.";
        let injected = "The slategate carry-over has the blueorchid marker.";
        let tool = "The slategate tool output contains the violetorchid marker.";
        let future = "The slategate future note contains the goldorchid marker.";
        for text in [good, hidden, injected, tool] {
            let r = f.call(&host, "Remember", meta.clone(), json!({"text": text, "kind": "fact"}));
            assert!(r["error"].is_null(), "{kind:?}: {r}");
        }
        f.admin(
            "Remember",
            json!({"text": future, "kind": "fact", "valid_from": "2026-03-01T10:00:00Z"}),
        );
        let capture = f.call(
            &host,
            "Capture",
            meta,
            json!({"events": [{
                "at": "2026-01-01T11:00:00Z", "episode": {"messages": [
                    {"role": "user", "author": {"identity": "person:caller"}, "text": good},
                    {"role": "user", "author": {"identity": "person:other", "name": "Casey", "kind": "person"}, "text": hidden},
                    {"role": "assistant", "injected": true, "text": injected},
                    {"role": "tool", "name": "check", "text": tool}
                ]}
            }]}),
        );
        assert!(capture["error"].is_null(), "{kind:?}: {capture}");
        f.settle();

        let a = Caller::agent(AGENT, "dev_caller");
        let own = f.context(&a, Some("person:caller"), "slategate manifest");
        assert!(has_entry(&own, "task", "checksum"), "{kind:?}: {own}");
        let task = own["brief"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["section"] == "task")
            .unwrap();
        assert_eq!(task["support"], "grounded", "{kind:?}: {own}");
        let refs = task["sources"].as_array().unwrap();
        assert!(refs.iter().any(|r| r.as_str().unwrap().starts_with("e-")), "{kind:?}: {own}");
        for marker in ["blackorchid", "blueorchid", "violetorchid", "goldorchid"] {
            assert!(!own.to_string().contains(marker), "{kind:?}: {own}");
        }
        let outsider = f.context(&Caller::agent(AGENT, "dev_outsider"), Some("person:caller"), "slategate manifest");
        assert!(!has_entry(&outsider, "task", "checksum"), "{kind:?}: {outsider}");
    }
}

#[test]
fn section_limits_count_only_supported_omissions() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = Fixture::new(kind);
        f.admin(
            "EntityLink",
            json!({"identity":"person:birch","name":"Ina","kind":"person","bind_credential":"dev_birch"}),
        );
        for format in ["maps", "notes", "charts", "audio", "video", "diagrams", "outlines"] {
            f.admin(
                "Remember",
                json!({"kind":"preference", "about":["person:birch"], "text":format!("Prefers {format} in briefings")}),
            );
        }
        f.settle();
        let data = f.context(&Caller::agent(AGENT, "dev_birch"), Some("person:birch"), "");
        assert_eq!(data["brief"]["entries"].as_array().unwrap().len(), 6, "{data}");
        assert_eq!(data["brief"]["omitted"], 1, "{data}");
        let other = f.context(&Caller::agent(AGENT, "dev_other"), Some("person:birch"), "");
        assert_eq!(other["brief"]["omitted"].as_u64().unwrap_or_default(), 0, "{other}");
    }
}
