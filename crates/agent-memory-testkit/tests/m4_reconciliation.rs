#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::model::activation::DAY_MS;
use agent_memory_core::model::enums::{RetiredReason, Status};
use agent_memory_core::pipeline;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const T0: Millis = 1_796_256_000_000;
const AGENT: &str = "agt";

struct TestStore {
    engine: Engine,
    backend: Arc<dyn Backend>,
    clock: Arc<VirtualClock>,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

impl TestStore {
    fn new(kind: BackendKind) -> Self {
        let instance = kind.make().unwrap();
        let clock = Arc::new(VirtualClock::new(T0));
        let engine = Engine::open(
            EngineConfig::default(),
            instance.backend.clone(),
            clock.clone(),
            Arc::new(SeqIds::new(12)),
        );
        let fixture = Self {
            engine,
            backend: instance.backend,
            clock,
            _dir: instance.dir,
        };
        fixture.call(
            &Caller::admin("admin"),
            "AgentCreate",
            json!({}),
            json!({"agent_id": AGENT, "display_name": "A"}),
        );
        fixture
    }

    fn call(&self, caller: &Caller, method: &str, meta: Value, input: Value) -> Value {
        let response = self
            .engine
            .handle_json(caller, method, &json!({"meta": meta, "input": input}).to_string())
            .to_amp_json()
            .to_value();
        assert!(response["error"].is_null(), "{response}");
        response["data"].clone()
    }

    fn remember_as(&self, credential: &str, session: &str, input: Value) -> Memory {
        let data = self.call(
            &Caller::agent(AGENT, credential),
            "Remember",
            json!({"agent": AGENT, "session": {"id": session}}),
            input,
        );
        self.memory(data["written"][0]["ref"].as_str().unwrap())
    }

    fn remember(&self, session: &str, input: Value) -> Memory {
        self.remember_as("dev", session, input)
    }

    fn settle(&self) {
        pipeline::run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
    }

    fn store(&self) -> Arc<dyn Store> {
        let record = self.backend.registry().store_by_agent(&AGENT.to_string()).unwrap().unwrap();
        self.backend.open(&record.id).unwrap()
    }

    fn memory(&self, r: &str) -> Memory {
        let store = self.store();
        let txn = store.read().unwrap();
        let rid = txn.by_ref(r).unwrap()[0];
        txn.memories(&[rid]).unwrap().pop().unwrap()
    }

    fn support(&self, base: MemRid) -> (u32, Vec<MemRid>) {
        let store = self.store();
        let txn = store.read().unwrap();
        let count = txn.support_counts(&[base]).unwrap()[0].1;
        let from = txn
            .links(&[base], Direction::In, Some(&[LinkType::Supports]), 20)
            .unwrap()
            .into_iter()
            .map(|link| link.from)
            .collect();
        (count, from)
    }
}

fn claim(text: &str) -> Value {
    json!({"kind": "fact", "text": text, "intensity": 0.9,
           "triple": {"subject": "Hilltop_Observatory", "predicate": "DEPENDS_ON", "object": "Weather_Station"}})
}

#[test]
fn newly_linked_evidence_can_corroborate_after_year_two_once() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = TestStore::new(kind);
        let base = f.remember(
            "maintenance",
            claim("Hilltop Observatory gets its wind readings from the weather station."),
        );
        f.remember("unrelated", json!({"text": "The archives are in the basement.", "intensity": 0.8}));
        f.settle();
        let report = pipeline::decay::replay_agent(&f.engine, &AGENT.to_string()).unwrap();
        assert!(report.replayed > 0, "{kind:?}: {report:?}");
        let before = f.support(base.rid).0;

        f.clock.advance(760 * DAY_MS).unwrap();
        let independent = f.remember(
            "inspection",
            claim("The weather station provides current readings to the observatory telescope."),
        );
        f.settle();
        assert_eq!(f.support(base.rid), (before + 1, vec![independent.rid]), "{kind:?}");

        // A linked assertion that cites the same original report is still a copy even if it is
        // paraphrased and written in a different session.
        let copy = f.remember(
            "copied-report",
            claim("Stargazing depends on wind telemetry for position corrections."),
        );
        {
            let store = f.store();
            let mut txn = store.write(WriteOpts::default()).unwrap();
            txn.put_links(&[Link {
                from: copy.rid,
                kind: LinkType::DerivedFrom,
                to: independent.rid,
                weight: 1.0,
                created_at: T0 + 760 * DAY_MS,
            }])
            .unwrap();
            txn.commit().unwrap();
        }
        f.settle();
        pipeline::decay::replay_agent(&f.engine, &AGENT.to_string()).unwrap();
        f.settle();
        assert_eq!(f.support(base.rid), (before + 1, vec![independent.rid]), "{kind:?}");
        assert!(f.support(independent.rid).1.is_empty(), "{kind:?}: no corroboration from the copy");
        assert_eq!(f.memory(&copy.r#ref).status, Status::Active, "{kind:?}: retained citation");
    }
}

#[test]
fn normalized_text_cannot_merge_incompatible_owners_sensitivity_or_intervals() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = TestStore::new(kind);
        let preferences = |person: &str| json!({"kind": "preference", "text": "Always book the side room", "about": [person], "entity_kinds": { (person): "person"}});
        let olga = f.remember("shared", preferences("Olga_Leone"));
        let indira = f.remember("shared", preferences("Indira_Sato"));
        let different_writer = f.remember_as("other-dev", "shared", preferences("Olga_Leone"));
        f.settle();
        for memory in [olga, indira, different_writer] {
            assert_eq!(f.memory(&memory.r#ref).status, Status::Active, "{kind:?}: {}", memory.r#ref);
        }

        let captured = f.call(
            &Caller::agent(AGENT, "dev"),
            "Capture",
            json!({"agent": AGENT, "session": {"id": "original"}}),
            json!({"events": [{"episode": {"messages": [{"role": "user", "text": "The observatory uses the weather station."}]}}]}),
        );
        let episode_ref = captured["accepted"][0]["episode"].as_str().unwrap();
        let store = f.store();
        let episode = store.read().unwrap().episodes_by_ref(episode_ref).unwrap()[0];
        let cite = |memory: MemRid| {
            let mut txn = store.write(WriteOpts::default()).unwrap();
            txn.put_evidence(memory, episode, &[0]).unwrap();
            txn.commit().unwrap();
        };
        let original = f.remember("original", claim("The observatory uses the weather station."));
        cite(original.rid);
        f.settle();
        let mut personal = claim("The observatory uses the weather station.");
        personal["personal"] = json!(true);
        let private = f.remember("private", personal);
        let twin = f.remember("duplicate", claim("The observatory uses the weather station."));
        cite(twin.rid);
        f.settle();
        let merged = f.memory(&twin.r#ref);
        assert_eq!(merged.retired_reason, Some(RetiredReason::Merged), "{kind:?}");
        let citations = store.read().unwrap().evidence_of(&[original.rid, twin.rid]).unwrap();
        assert_eq!(citations.len(), 2, "{kind:?}: both refs retain their citation");
        assert_eq!(f.memory(&private.r#ref).status, Status::Active, "{kind:?}");

        f.clock.advance(DAY_MS).unwrap();
        let fresh = f.remember("restatement", claim("The observatory uses the weather station."));
        f.settle();
        assert_eq!(f.memory(&fresh.r#ref).status, Status::Active, "{kind:?}: different validity start");
        assert_eq!(f.support(original.rid), (1, vec![]), "{kind:?}: duplicates do not corroborate");
    }
}
