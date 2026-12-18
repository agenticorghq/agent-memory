//! Long-horizon retention, expiry and archive queue progress on both real writer backends.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::model::activation::DAY_MS;
use agent_memory_core::model::enums::Tier;
use agent_memory_core::model::{short_ref, RefKind};
use agent_memory_core::pipeline::{decay, PipelineControl};
use agent_memory_core::ports::{IdSource, SeqIds, VirtualClock};
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const T0: i64 = 1_772_355_600_000;
const AGENT: &str = "agt";

struct Fixture {
    engine: Engine,
    clock: Arc<VirtualClock>,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

impl Fixture {
    fn new(kind: BackendKind) -> Self {
        let instance = kind.make().unwrap();
        let clock = Arc::new(VirtualClock::new(T0));
        let engine = Engine::open(EngineConfig::default(), instance.backend, clock.clone(), Arc::new(SeqIds::new(5)));
        let fixture = Self {
            engine,
            clock,
            _dir: instance.dir,
        };
        fixture.call(
            &Caller::admin("admin"),
            "AgentCreate",
            "setup",
            json!({"agent_id": AGENT, "display_name": "A"}),
        );
        fixture
    }

    fn call(&self, caller: &Caller, method: &str, session: &str, input: Value) -> Value {
        let meta = if method == "AgentCreate" {
            json!({})
        } else {
            json!({"agent": AGENT, "session": {"id": session}})
        };
        let envelope = json!({"meta": meta, "input": input});
        let reply = self
            .engine
            .handle_json(caller, method, &envelope.to_string())
            .to_amp_json()
            .to_value();
        assert!(reply["error"].is_null(), "{method}: {reply}");
        reply["data"].clone()
    }

    fn remember(&self, session: &str, input: Value) -> String {
        let reply = self.call(&Caller::agent(AGENT, "device"), "Remember", session, input);
        reply["written"][0]["ref"].as_str().expect("memory ref").to_owned()
    }

    fn settle(&self) {
        self.engine
            .drain(Some(&AGENT.to_owned()), Instant::now() + Duration::from_secs(30))
            .unwrap();
    }

    fn store(&self) -> Arc<dyn Store> {
        self.engine.store(AGENT).unwrap().unwrap()
    }

    fn day(&self, day: i64) -> Millis {
        let now = T0 + day * DAY_MS;
        self.clock.set(now).unwrap();
        now
    }

    fn sweep(&self) -> decay::Step {
        decay::sweep_agent(&self.engine, &AGENT.to_owned()).unwrap()
    }

    #[track_caller]
    fn check(&self, r: &str, tier: Tier, archived: Option<bool>) {
        let store = self.store();
        let read = store.read().unwrap();
        let rid = read.by_ref(r).unwrap()[0];
        let memory = read.memories(&[rid]).unwrap().pop().unwrap();
        assert_eq!(memory.tier, tier, "{r} {} salience={}", memory.text, memory.appraisal.salience);
        assert_eq!(read.detail_archived(&[rid]).unwrap().first().map(|row| row.1), archived, "{r}");
    }
}

#[test]
fn retention_honors_rules_identity_watch_expiry_and_explicit_forget() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = Fixture::new(kind);
        let agent = Caller::agent(AGENT, "device");
        let admin = Caller::admin("admin");
        let fleeting = f.remember(
            "staging",
            json!({"text": "Nightly seed job ran in staging", "kind": "event", "detail": "Temporary console output."}),
        );
        let watched = f.remember(
            "audio",
            json!({"text": "Use the secondary input for demos", "kind": "preference", "about": ["Slate console"],
                   "detail": "The input has a spare adapter."}),
        );
        let expiring = f.remember(
            "temporary",
            json!({"text": "Disable the uplink during calibration", "kind": "fact", "detail": "Receiver maintenance window.",
                   "valid_to": agent_memory_proto::time::format_ms(T0 + 100 * DAY_MS)}),
        );
        let policy = f.call(
            &admin,
            "RuleAdd",
            "policy",
            json!({"rule": {"text": "Keep production credentials out of build output.", "target": "Build logs",
                            "polarity": "forbid", "scope": "always"}}),
        );
        let rule = policy["rule"]["ref"].as_str().unwrap();
        let identity = f.call(
            &admin,
            "IdentityEdit",
            "identity",
            json!({"facet": "purpose", "text": "Maintain dependable build and release systems."}),
        );
        let core = identity["core"]["ref"].as_str().unwrap();
        let persona = identity["admin_memory"].as_str().unwrap();
        f.settle();
        let watch = f.call(
            &agent,
            "WatchAdd",
            "watch",
            json!({"text": "Bring a spare adapter for the demonstration.", "on_entity": "Slate console"}),
        );
        let watch_ref = watch["watchpoint"]["ref"].as_str().unwrap();

        for day in [1, 30, 180, 730] {
            f.day(day);
            f.sweep();
            assert_eq!(f.sweep(), decay::Step::default(), "{kind:?}, day {day}");
            let retained = if day == 1 { Tier::Hot } else { Tier::Warm };
            f.check(watched.as_str(), retained, Some(false));
            f.check(persona, retained, None);
            f.check(rule, retained, None);
            let transient = match day {
                1 => Tier::Hot,
                730 => Tier::Cold,
                _ => Tier::Warm,
            };
            f.check(&fleeting, transient, Some(day > 1));
            // At salience 0.189, one use crosses the cold threshold just before day 180.
            // Its validity (and any pin) ended on day 100.
            f.check(&expiring, if day >= 180 { Tier::Cold } else { retained }, Some(day >= 180));
        }

        f.call(&agent, "WatchDone", "watch", json!({"ref": watch_ref}));
        f.call(
            &admin,
            "IdentityEdit",
            "identity",
            json!({"ref": core, "facet": "purpose", "remove": true, "reason": "The release project ended"}),
        );
        f.call(
            &admin,
            "Forget",
            "privacy",
            json!({"purge": true, "reason": "Remove temporary preference evidence", "refs": {"refs": [expiring]}}),
        );
        f.day(731);
        f.sweep();
        assert_eq!(f.sweep(), decay::Step::default(), "{kind:?}");
        f.check(&watched, Tier::Cold, Some(true));
        f.check(persona, Tier::Cold, None);
        assert!(f.store().read().unwrap().by_ref(&expiring).unwrap().is_empty(), "{kind:?}");
    }
}

#[test]
fn retention_rechecks_independent_witnesses_and_ignores_copied_support() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = Fixture::new(kind);
        let claim = |text, system| {
            json!({"text": text, "kind": "fact", "detail": "Receiver installation notes.",
                   "triple": {"subject": system, "predicate": "DEPENDS_ON", "object": "Saffron receiver"}})
        };
        let canonical = f.remember("factory", claim("Factory verified that Sable needs the receiver", "Sable"));
        let witness = f.remember("field", claim("Field checks traced Sable input to the receiver", "Sable"));
        let copied = f.remember("bench", claim("The Ember rig requires the receiver", "Ember"));
        let copy = f.remember("bench", claim("The receiver supplies all Ember rig input", "Ember"));
        f.settle();
        let store = f.store();
        let mut writer = store.write(WriteOpts::default()).unwrap();
        let rid = |r: &str| writer.by_ref(r).unwrap()[0];
        let (base, evidence, unverified, duplicate) = (rid(&canonical), rid(&witness), rid(&copied), rid(&copy));
        writer
            .put_links(&[
                Link {
                    from: evidence,
                    kind: LinkType::Supports,
                    to: base,
                    weight: 1.0,
                    created_at: T0,
                },
                Link {
                    from: duplicate,
                    kind: LinkType::Supports,
                    to: unverified,
                    weight: 1.0,
                    created_at: T0,
                },
            ])
            .unwrap();
        writer
            .update_memories(&[base, unverified].map(|rid| MemoryChange {
                rid,
                appraisal: Some(Appraisal {
                    salience: 0.6,
                    ..Default::default()
                }),
                ..Default::default()
            }))
            .unwrap();
        writer.commit().unwrap();

        // A single creation event at this salience normally goes cold after 3.6 years.
        f.day(1825);
        f.sweep();
        f.check(&canonical, Tier::Warm, Some(false));
        f.check(&copied, Tier::Cold, Some(false));
        f.call(
            &Caller::admin("admin"),
            "Forget",
            "privacy",
            json!({"purge": true, "reason": "Withdraw field evidence", "refs": {"refs": [witness]}}),
        );
        f.day(1826);
        f.sweep();
        assert_eq!(f.sweep(), decay::Step::default(), "{kind:?}");
        f.check(&canonical, Tier::Cold, Some(false));
    }
}

#[test]
fn more_than_one_batch_of_protected_due_details_does_not_starve_transient_details() {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let f = Fixture::new(kind);
        let sample = f.remember(
            "staging",
            json!({"text": "A trial job ran today", "detail": "Trial detail", "kind": "event"}),
        );
        f.settle();
        let store = f.store();
        let mut writer = store.write(WriteOpts::default()).unwrap();
        let sample = writer.memories(&writer.by_ref(&sample).unwrap()).unwrap().remove(0);
        let ids = SeqIds::new(10_000);
        let rows: Vec<_> = (0..=decay::BATCH)
            .map(|index| {
                let id = ids.uuid_v7(T0);
                let memory = Memory {
                    id,
                    r#ref: short_ref(RefKind::Memory, &id),
                    valid_to: Some(T0 + 100 * DAY_MS),
                    text: format!("Temporary policy window {index}"),
                    ..sample.clone()
                };
                NewMemory {
                    memory,
                    link_hints: LinkHints::default(),
                }
            })
            .collect();
        let rids = writer.insert_memories(&rows).unwrap();
        for rid in &rids {
            writer
                .put_details(&[DetailWrite {
                    memory: *rid,
                    detail: "Window details".into(),
                }])
                .unwrap();
            // Put the protected rows first in the archive queue.
            writer.set_archive(*rid, Some(T0 + DAY_MS), false).unwrap();
        }
        writer.commit().unwrap();
        let now = f.day(30);
        let mut writer = store.write(WriteOpts::default()).unwrap();
        let batch = decay::step(writer.as_mut(), now).unwrap();
        assert!(batch.more, "{kind:?}: {batch:?}");
        assert_eq!(batch.archived, 0, "{kind:?}");
        assert_eq!(writer.archive_due(now, decay::BATCH).unwrap().len(), 2, "{kind:?}");
        writer.commit().unwrap();
        let first = f.sweep();
        assert_eq!(first.archived, 1, "{kind:?}: {first:?}");
        assert_eq!(f.sweep(), decay::Step::default(), "{kind:?}");
        let read = store.read().unwrap();
        assert!(read.archive_due(f.engine.now(), decay::BATCH).unwrap().is_empty(), "{kind:?}");
        assert_eq!(
            read.detail_archived(&rids).unwrap(),
            rids.iter().copied().map(|rid| (rid, false)).collect::<Vec<_>>(),
            "{kind:?}"
        );
    }
}
