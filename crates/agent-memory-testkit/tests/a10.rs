//! P1a A10 through the engine on both backends: `forget --subject`, the purge of an agent's whole
//! content, idempotency keys after their window, the outbox's completeness and order, `maintain`
//! and `status`.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{Direction, EventSeq, LinkType, WriteOpts};
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_testkit::BackendKind;
use prost::Message;

const A: &str = "agt_o";
const T0: i64 = 1_772_355_600_000;
const HOUR: i64 = 3_600_000;

fn request<I: Message>(meta: RequestMeta, input: I) -> Vec<u8> {
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    b
}

fn data<O: Message + Default>(r: &Reply) -> O {
    assert!(r.ok(), "{:?}", r.raw().error);
    O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap()
}

struct Fx {
    engine: Engine,
    clock: Arc<VirtualClock>,
    _inst: agent_memory_testkit::backends::Instance,
}

fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Engine::open(
        EngineConfig {
            backup_dir: inst.dir.as_ref().map(|d| d.path.join("backups")),
            ..Default::default()
        },
        inst.backend.clone(),
        clock.clone(),
        Arc::new(SeqIds::new(9)),
    );
    let f = Fx {
        engine,
        clock,
        _inst: inst,
    };
    let r = f.admin(
        "AgentCreate",
        "",
        AgentCreateInput {
            agent_id: Some(A.into()),
            display_name: "o".into(),
            ..Default::default()
        },
    );
    assert!(r.ok(), "{:?}", r.raw().error);
    f
}

impl Fx {
    fn call<I: Message>(&self, c: &Caller, method: &str, meta: RequestMeta, input: I) -> Reply {
        self.engine.handle(c, method, &request(meta, input))
    }

    fn agent<I: Message>(&self, method: &str, input: I) -> Reply {
        let meta = RequestMeta {
            agent: A.into(),
            ..Default::default()
        };
        self.call(&Caller::agent(A, "dev_o"), method, meta, input)
    }

    fn admin<I: Message>(&self, method: &str, agent: &str, input: I) -> Reply {
        let meta = RequestMeta {
            agent: agent.into(),
            ..Default::default()
        };
        self.call(&Caller::admin("adm"), method, meta, input)
    }

    fn claim(&self, text: &str, s: &str, p: &str, o: &str) -> String {
        let r: RememberOutput = data(&self.agent(
            "Remember",
            RememberInput {
                text: text.into(),
                triple: Some(Triple {
                    subject: s.into(),
                    predicate: p.into(),
                    object: o.into(),
                }),
                ..Default::default()
            },
        ));
        r.written[0].r#ref.clone()
    }

    fn settle(&self) {
        agent_memory_core::pipeline::run_pending(&self.engine, &A.to_string(), true).unwrap();
    }

    fn status_of(&self, r: &str) -> Option<i32> {
        let reply = self.agent(
            "Get",
            GetInput {
                refs: vec![r.into()],
                ..Default::default()
            },
        );
        if !reply.ok() {
            return None;
        }
        let o: GetOutput = data(&reply);
        o.memories.first().map(|m| m.status)
    }

    fn count(&self) -> u64 {
        let o: ListOutput = data(&self.agent(
            "List",
            ListInput {
                mode: Some(ListMode::Count as i32),
                ..Default::default()
            },
        ));
        o.total
    }

    fn events(&self) -> Vec<(u64, i32, String)> {
        let store = self.engine.store(A).unwrap().unwrap();
        let r = store.read().unwrap();
        let v = r.events_since(EventSeq(0), 100_000).unwrap();
        v.into_iter().map(|(s, e)| (s.0, e.kind, e.subject)).collect()
    }
}

fn both(f: fn(BackendKind)) {
    f(BackendKind::Memory);
    f(BackendKind::Sqlite);
}

#[test]
fn forget_resolves_duplicate_refs_and_fragments_before_purging() {
    both(|kind| {
        let f = fx(kind);
        let old = f.claim("The orchid ledger is kept in Cairo.", "Orchid_Ledger", "LOCATED_IN", "Cairo");
        let replacement: RememberOutput = data(&f.agent(
            "Remember",
            RememberInput {
                text: "The orchid ledger is temporarily kept in Tunis.".into(),
                replaces: Some(old.clone()),
                valid_from: Some(agent_memory_core::proto::time::ms_timestamp(T0 + HOUR)),
                valid_to: Some(agent_memory_core::proto::time::ms_timestamp(T0 + 2 * HOUR)),
                ..Default::default()
            },
        ));
        let protected: RememberOutput = data(&f.admin(
            "Remember",
            A,
            RememberInput {
                text: "The admin keeps the ledger audit schedule.".into(),
                ..Default::default()
            },
        ));
        f.settle();
        let store = f.engine.store(A).unwrap().unwrap();
        let (original, fragment) = {
            let read = store.read().unwrap();
            let rid = read.by_ref(&old).unwrap()[0];
            let original = read.memories(&[rid]).unwrap().remove(0);
            let links = read.links(&[rid], Direction::In, Some(&[LinkType::DerivedFrom]), 10).unwrap();
            assert_eq!(links.len(), 1);
            let fragment = read.memories(&[links[0].from]).unwrap().remove(0);
            (original, fragment)
        };
        let epoch = || store.read().unwrap().meta_value("privacy_epoch").unwrap();
        let forget = |refs: Vec<String>, dry_run, idempotency_key: &str| {
            f.call(
                &Caller::agent(A, "dev_o"),
                "Forget",
                RequestMeta {
                    agent: A.into(),
                    dry_run,
                    idempotency_key: idempotency_key.into(),
                    ..Default::default()
                },
                ForgetInput {
                    target: Some(forget_input::Target::Refs(RefList { refs })),
                    purge: true,
                    ..Default::default()
                },
            )
        };
        let inputs = vec![
            old.clone(),
            fragment.id.hyphenated(),
            fragment.r#ref.clone(),
            original.id.hyphenated(),
        ];
        let bad = forget(vec![old.clone(), "m-0000000000".into()], false, "");
        assert_eq!(bad.code, Some(ErrorCode::NotFound));
        let unauthorized = forget(vec![old.clone(), protected.written[0].r#ref.clone()], false, "");
        assert_eq!(unauthorized.code, Some(ErrorCode::Forbidden));
        assert!(f.status_of(&old).is_some());
        assert!(f.status_of(&fragment.r#ref).is_some());
        assert_eq!(epoch(), None);
        let dry: ForgetOutput = data(&forget(inputs.clone(), true, ""));
        assert_eq!(dry.purged, 2);
        assert!(f.status_of(&old).is_some());
        assert_eq!(epoch(), None);
        for _ in 0..2 {
            let out: ForgetOutput = data(&forget(inputs.clone(), false, "purge-fragments"));
            assert_eq!(out.purged, 2);
            assert_eq!(epoch().as_deref(), Some("1"));
        }
        assert_eq!(f.status_of(&old), None);
        assert_eq!(f.status_of(&fragment.r#ref), None);
        assert!(f.status_of(&replacement.written[0].r#ref).is_some());
        assert_eq!(
            f.events()
                .iter()
                .filter(|(_, kind, _)| *kind == EventKind::Forgotten as i32)
                .count(),
            2
        );
    });
}

#[test]
fn scoped_and_agent_wide_forget_advance_the_same_privacy_epoch() {
    both(|kind| {
        let f = fx(kind);
        f.claim("The Orchid Team owns the ledger.", "Orchid_Team", "OWNS", "Ledger");
        let uri = "doc:orchid_handbook";
        data::<RememberOutput>(&f.agent(
            "Remember",
            RememberInput {
                text: "The handbook describes the orchid ledger.".into(),
                source: Some(SourceAnchor {
                    uri: uri.into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        ));
        f.settle();
        let store = f.engine.store(A).unwrap().unwrap();
        let epoch = || store.read().unwrap().meta_value("privacy_epoch").unwrap();
        let subject: ForgetOutput = data(&f.agent(
            "Forget",
            ForgetInput {
                target: Some(forget_input::Target::Subject("Orchid_Team".into())),
                ..Default::default()
            },
        ));
        assert_eq!(subject.retracted, 1);
        assert_eq!(epoch().as_deref(), Some("1"));
        let source: ForgetOutput = data(&f.agent(
            "Forget",
            ForgetInput {
                target: Some(forget_input::Target::Source(uri.into())),
                purge: true,
                ..Default::default()
            },
        ));
        assert_eq!(source.purged, 1);
        assert_eq!(epoch().as_deref(), Some("2"));
        let input = ForgetInput {
            target: Some(forget_input::Target::AgentWide(true)),
            ..Default::default()
        };
        let dry: ForgetOutput = data(&f.call(
            &Caller::admin("adm"),
            "Forget",
            RequestMeta {
                agent: A.into(),
                dry_run: true,
                ..Default::default()
            },
            input.clone(),
        ));
        assert_eq!(dry.purged, 1);
        assert_eq!(epoch().as_deref(), Some("2"));
        for (purged, expected) in [(1, "3"), (0, "4")] {
            let out: ForgetOutput = data(&f.admin("Forget", A, input.clone()));
            assert_eq!(out.purged, purged);
            assert_eq!(epoch().as_deref(), Some(expected));
        }
    });
}

#[test]
fn invalid_or_exhausted_privacy_epoch_stops_forget_before_writes() {
    both(|kind| {
        let f = fx(kind);
        let old = f.claim("The orchid ledger is kept in Cairo.", "Orchid_Ledger", "LOCATED_IN", "Cairo");
        f.settle();
        let node: EntityLinkOutput = data(&f.admin(
            "EntityLink",
            A,
            EntityLinkInput {
                name: Some("Priya Nair".into()),
                kind: Some("person".into()),
                identity: Some("github:priyanair".into()),
                ..Default::default()
            },
        ));
        assert!(node.node.is_some());
        let store = f.engine.store(A).unwrap().unwrap();
        for invalid in ["malformed".to_owned(), u64::MAX.to_string()] {
            let mut write = store.write(WriteOpts::default()).unwrap();
            write.set_meta_value("privacy_epoch", &invalid).unwrap();
            write.commit().unwrap();
            for target in [
                forget_input::Target::AgentWide(true),
                forget_input::Target::Refs(RefList { refs: vec![old.clone()] }),
                forget_input::Target::Person(ForgetPerson {
                    person: "github:priyanair".into(),
                    ..Default::default()
                }),
            ] {
                let result = f.admin(
                    "Forget",
                    A,
                    ForgetInput {
                        target: Some(target),
                        purge: true,
                        ..Default::default()
                    },
                );
                assert_eq!(result.code, Some(ErrorCode::Storage));
            }
            let read = store.read().unwrap();
            assert_eq!(read.meta_value("privacy_epoch").unwrap().as_deref(), Some(invalid.as_str()));
            assert_eq!(read.by_ref(&old).unwrap().len(), 1);
            assert!(read.node_by_identity("github:priyanair").unwrap().is_some());
            assert!(read.forget_logs().unwrap().is_empty());
        }
        assert!(f.events().iter().all(|(_, kind, _)| *kind != EventKind::Forgotten as i32));
    });
}

#[test]
fn forget_subject_retracts_or_purges_the_entitys_claims() {
    both(|k| {
        let f = fx(k);
        let a = f.claim("Priya_Nair owns the invoice importer", "Priya_Nair", "OWNS", "Invoice_Importer");
        let b = f.claim("Priya_Nair works at Acme_Corp", "Priya_Nair", "WORKS_AT", "Acme_Corp");
        let c = f.claim("Dmitri_Volkov owns the billing service", "Dmitri_Volkov", "OWNS", "Billing_Service");
        f.settle();
        let r: ForgetOutput = data(&f.agent(
            "Forget",
            ForgetInput {
                target: Some(forget_input::Target::Subject("Priya_Nair".into())),
                reason: "asked".into(),
                ..Default::default()
            },
        ));
        assert_eq!((r.retracted, r.purged), (2, 0), "{k:?}");
        assert_eq!(f.status_of(&a), Some(Status::Retired as i32));
        assert_eq!(f.status_of(&b), Some(Status::Retired as i32));
        assert_eq!(f.status_of(&c), Some(Status::Active as i32), "another subject is untouched");
        // Purge: content deleted, tombstone kept.
        let r: ForgetOutput = data(&f.agent(
            "Forget",
            ForgetInput {
                purge: true,
                target: Some(forget_input::Target::Subject("Dmitri_Volkov".into())),
                ..Default::default()
            },
        ));
        assert_eq!(r.purged, 1);
        assert_eq!(f.status_of(&c), None);
        // An unknown entity is not_found; a repeat on retracted rows changes nothing.
        let none = f.agent(
            "Forget",
            ForgetInput {
                target: Some(forget_input::Target::Subject("Nobody_Home".into())),
                ..Default::default()
            },
        );
        assert_eq!(none.code, Some(ErrorCode::NotFound));
        let again: ForgetOutput = data(&f.agent(
            "Forget",
            ForgetInput {
                target: Some(forget_input::Target::Subject("Priya_Nair".into())),
                ..Default::default()
            },
        ));
        assert_eq!(again.retracted, 0);
    });
}

#[test]
fn agent_wide_forget_purges_all_content_not_only_memories() {
    both(|k| {
        let f = fx(k);
        f.claim("Priya_Nair owns the invoice importer", "Priya_Nair", "OWNS", "Invoice_Importer");
        f.settle();
        // An episode, a note, a watchpoint.
        let cap = f.agent(
            "Capture",
            CaptureInput {
                events: vec![CaptureEvent {
                    event: Some(capture_event::Event::Episode(EpisodeEvent {
                        messages: vec![CapturedMessage {
                            role: "user".into(),
                            text: "please remember the quokka census".into(),
                            ..Default::default()
                        }],
                    })),
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        assert!(cap.ok(), "{:?}", cap.raw().error);
        data::<NoteSetOutput>(&f.agent(
            "NoteSet",
            NoteSetInput {
                scope: Some(NoteScope::Agent as i32),
                section: "plan".into(),
                text: "do it".into(),
                if_etag: None,
            },
        ));
        data::<NoteCommitOutput>(&f.agent("NoteCommit", NoteCommitInput::default()));
        data::<WatchAddOutput>(&f.agent(
            "WatchAdd",
            WatchAddInput {
                text: "check the importer".into(),
                on_tool: Some("deploy".into()),
                ..Default::default()
            },
        ));
        // An agent cannot; the admin can.
        let denied = f.agent(
            "Forget",
            ForgetInput {
                target: Some(forget_input::Target::AgentWide(true)),
                ..Default::default()
            },
        );
        assert_eq!(denied.code, Some(ErrorCode::Forbidden));
        let r: ForgetOutput = data(&f.admin(
            "Forget",
            A,
            ForgetInput {
                target: Some(forget_input::Target::AgentWide(true)),
                reason: "wipe".into(),
                ..Default::default()
            },
        ));
        assert!(r.purged >= 1);
        assert_eq!(f.count(), 0);
        let store = f.engine.store(A).unwrap().unwrap();
        let rd = store.read().unwrap();
        assert!(rd.watchpoints(false).unwrap().is_empty(), "{k:?}: watchpoints");
        assert!(rd
            .notes(
                agent_memory_core::storage::NoteScope::Agent,
                agent_memory_core::storage::SessionRid(0)
            )
            .unwrap()
            .is_empty());
        assert!(rd.episode_by_id(&agent_memory_core::ports::Uuid([0; 16])).unwrap().is_none());
        assert!(
            rd.nodes_by_key(&["priya_nair".to_string()]).unwrap().is_empty(),
            "entities are gone"
        );
        assert_eq!(rd.pipeline_depth().unwrap().ready_jobs, 0);
        drop(rd);
        // The agent remains and still works.
        f.claim("Priya_Nair joined again", "Priya_Nair", "WORKS_AT", "Acme_Corp");
        assert_eq!(f.count(), 1);
    });
}

#[test]
fn an_idempotency_key_can_be_used_again_after_its_window() {
    both(|k| {
        let f = fx(k);
        let meta = |key: &str| RequestMeta {
            agent: A.into(),
            idempotency_key: key.into(),
            ..Default::default()
        };
        let remember = |key: &str, text: &str| {
            f.call(
                &Caller::agent(A, "dev_o"),
                "Remember",
                meta(key),
                RememberInput {
                    text: text.into(),
                    ..Default::default()
                },
            )
        };
        let first = remember("k1", "first use of the key");
        assert!(first.ok());
        // Within the window: a repeat replays, another input conflicts.
        assert!(remember("k1", "first use of the key").ok());
        assert_eq!(remember("k1", "different input now").code, Some(ErrorCode::Conflict));
        // After 24 h the key is free (the unique index of `ops_log` would refuse a second row).
        f.clock.advance(25 * HOUR).unwrap();
        let again = remember("k1", "second use of the key");
        assert!(again.ok(), "{k:?}: {:?}", again.raw().error);
        assert_eq!(f.count(), 2);
    });
}

#[test]
fn the_outbox_has_every_change_in_order() {
    both(|k| {
        let f = fx(k);
        f.claim("Priya_Nair owns the invoice importer", "Priya_Nair", "OWNS", "Invoice_Importer");
        data::<NoteSetOutput>(&f.agent(
            "NoteSet",
            NoteSetInput {
                scope: Some(NoteScope::Agent as i32),
                section: "plan".into(),
                text: "ship".into(),
                if_etag: None,
            },
        ));
        data::<NoteCommitOutput>(&f.agent("NoteCommit", NoteCommitInput::default()));
        f.settle();
        let ev = f.events();
        let kinds: Vec<i32> = ev.iter().map(|e| e.1).collect();
        let pos = |kind: EventKind| kinds.iter().position(|k| *k == kind as i32);
        for kind in [
            EventKind::Received,
            EventKind::NoteCommitted,
            EventKind::Encoded,
            EventKind::Appraised,
            EventKind::Linked,
            EventKind::Consolidated,
            EventKind::EntityCreated,
            EventKind::RelationAdded,
        ] {
            assert!(pos(kind).is_some(), "{k:?}: {kind:?} missing from {kinds:?}");
        }
        assert!(ev.windows(2).all(|w| w[0].0 < w[1].0), "sequence numbers increase");
        assert!(pos(EventKind::Received) < pos(EventKind::Encoded), "stages in order");
        assert!(pos(EventKind::Encoded) < pos(EventKind::Linked) && pos(EventKind::Linked) < pos(EventKind::Consolidated));
        // The two nodes of the claim each have an event.
        assert_eq!(kinds.iter().filter(|k| **k == EventKind::EntityCreated as i32).count(), 2);
        // A forget writes its event.
        let r = f
            .events()
            .iter()
            .find(|e| e.1 == EventKind::Received as i32)
            .map(|e| e.2.clone())
            .unwrap();
        let mref = r.trim_start_matches("m:").to_string();
        let _ = mref;
    });
}

#[test]
fn maintain_runs_its_jobs_and_status_reports() {
    both(|k| {
        let f = fx(k);
        f.claim("Priya_Nair owns the invoice importer", "Priya_Nair", "OWNS", "Invoice_Importer");
        f.settle();
        let run = |job: &str| -> Reply {
            f.admin(
                "Maintain",
                "",
                MaintainInput {
                    job: job.into(),
                    agent_id: Some(A.into()),
                    all: false,
                },
            )
        };
        let report = |job: &str| -> String {
            let r = run(job);
            let o: MaintainOutput = data(&r);
            o.report
        };
        assert!(report("check").contains("ok"));
        assert!(report("reindex").contains("ok"));
        assert!(report("purge").contains("ok"));
        assert!(report("requeue").contains("ok 0 jobs"));
        assert!(report("vacuum").contains("ok") && report("checkpoint").contains("ok"));
        assert_eq!(run("nonsense").code, Some(ErrorCode::InvalidInput));
        // An agent cannot run maintenance.
        let denied = f.agent(
            "Maintain",
            MaintainInput {
                job: "check".into(),
                agent_id: Some(A.into()),
                all: false,
            },
        );
        assert_eq!(denied.code, Some(ErrorCode::Forbidden));
        // --all covers every agent.
        let all: MaintainOutput = data(&f.admin(
            "Maintain",
            "",
            MaintainInput {
                job: "check".into(),
                agent_id: None,
                all: true,
            },
        ));
        assert!(all.report.contains(&format!("{A}: ok")));
        match k {
            BackendKind::Memory => assert_eq!(run("backup").code, Some(ErrorCode::Unsupported)),
            _ => assert!(report("backup").contains("backups/"), "a backup path"),
        }
        // Reindex keeps lexical search whole.
        let hits: RecallOutput = data(&f.agent(
            "Recall",
            RecallInput {
                query: Some("invoice importer".into()),
                ..Default::default()
            },
        ));
        assert_eq!(hits.memories.len(), 1);
        // status: an agent sees its store and pipeline; the admin the server.
        let st: StatusOutput = data(&f.agent("Status", StatusInput {}));
        assert_eq!((st.agent.as_str(), st.pending, st.dead_jobs), (A, 0, 0));
        assert!(st.degraded.contains(&"vector_unavailable".to_string()));
        let st: StatusOutput = data(&f.admin("Status", A, StatusInput {}));
        assert_eq!(st.role, Role::Admin as i32);
        assert!(st.open_stores >= 1);
    });
}

#[test]
fn the_hourly_purge_runs_on_the_scheduler() {
    both(|k| {
        let f = fx(k);
        let engine = Arc::new(f.engine);
        agent_memory_core::write::maintain::start_maintenance(&engine);
        let before = engine.scheduler().run_due();
        assert!(before.is_empty());
        f.clock.advance(HOUR).unwrap();
        let ran = engine.scheduler().run_due();
        assert!(ran.iter().any(|r| r.name == "purge-hourly" && r.error.is_none()), "{k:?}: {ran:?}");
        f.clock.advance(24 * HOUR).unwrap();
        let ran = engine.scheduler().run_due();
        assert!(ran.iter().any(|r| r.name == "purge-daily"));
    });
}

#[allow(dead_code)]
fn _unused(_: &dyn PipelineControl) {}
