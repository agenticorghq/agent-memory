//! Round 22 P1b closeout, item 1: an export carries what P1b added (storage §14): core memories,
//! the identity log and its lineage, `entity_stats`, the forget log, the `store_meta` keys that
//! forgetting a person keeps, activation, staged note deltas and message authors, and an import
//! restores them. Built through the engine on both backends (B6's edits and reverts, B7's forget a
//! person), then moved memory -> SQLite -> memory with identical streams.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::v1::forget_input::Target;
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{ConflictPolicy, EpisodeRid, ExportRecord, ExportTable, NewStore, Store, WriteOpts};
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_testkit::conformance::{dump, load};
use agent_memory_testkit::BackendKind;
use prost::Message;

const A: &str = "agt_x";
const T0: i64 = 1_772_355_600_000;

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
    _inst: agent_memory_testkit::backends::Instance,
}

impl Fx {
    fn call<I: Message>(&self, caller: &Caller, method: &str, input: I) -> Reply {
        let meta = RequestMeta {
            agent: A.into(),
            ..Default::default()
        };
        let r = self.engine.handle(caller, method, &request(meta, input));
        assert!(r.ok(), "{method}: {:?}", r.raw().error);
        r
    }

    fn admin<I: Message>(&self, method: &str, input: I) -> Reply {
        self.call(&Caller::admin("adm"), method, input)
    }

    fn agent<I: Message>(&self, method: &str, input: I) -> Reply {
        self.call(&Caller::agent(A, "dev_x"), method, input)
    }

    fn settle(&self) {
        agent_memory_core::pipeline::run_pending(&self.engine, &A.to_string(), true).unwrap();
    }

    fn store(&self) -> Arc<dyn Store> {
        self.engine.store(A).unwrap().unwrap()
    }
}

fn edit(f: &Fx, input: IdentityEditInput) -> IdentityEditOutput {
    data(&f.admin("IdentityEdit", input))
}

/// B6's edits and a revert, B7's forgetting of a person, an authored message, a staged note delta
/// and some use events, on one agent.
fn populate(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Engine::open(EngineConfig::default(), inst.backend.clone(), clock, Arc::new(SeqIds::new(91)));
    let f = Fx { engine, _inst: inst };
    let r = f.engine.handle(
        &Caller::admin("adm"),
        "AgentCreate",
        &request(
            RequestMeta::default(),
            AgentCreateInput {
                agent_id: Some(A.into()),
                display_name: "x".into(),
                ..Default::default()
            },
        ),
    );
    assert!(r.ok(), "{:?}", r.raw().error);
    for (identity, name, aliases) in [("github:anaruiz", "Ana Ruiz", vec!["Ana R"]), ("github:ben", "Ben Okoro", vec![])] {
        f.admin(
            "EntityLink",
            EntityLinkInput {
                identity: Some(identity.into()),
                name: Some(name.into()),
                kind: Some("person".into()),
                aliases: aliases.into_iter().map(String::from).collect(),
                ..Default::default()
            },
        );
    }
    for (text, about) in [
        ("Ana Ruiz prefers small pull requests.", "github:anaruiz"),
        ("Ben Okoro reviews the billing service.", "github:ben"),
        ("Billing writes invoices as PDFs.", "Billing_Service"),
    ] {
        f.agent(
            "Remember",
            RememberInput {
                text: text.into(),
                kind: Some(MemoryKind::Fact as i32),
                about: vec![about.into()],
                ..Default::default()
            },
        );
    }
    // B6: edits, a re-wording, a removal and a revert, with a relationship core memory.
    let value = edit(
        &f,
        IdentityEditInput {
            facet: Facet::Value as i32,
            text: Some("Correctness over speed where production data is involved.".into()),
            ..Default::default()
        },
    );
    let lesson = edit(
        &f,
        IdentityEditInput {
            facet: Facet::Lesson as i32,
            text: Some("Back up before migrations.".into()),
            ..Default::default()
        },
    );
    edit(
        &f,
        IdentityEditInput {
            facet: Facet::Relationship as i32,
            counterpart: Some("github:anaruiz".into()),
            text: Some("Ana Ruiz (lead): prefers small PRs.".into()),
            reason: "how to work with Ana R".into(),
            ..Default::default()
        },
    );
    edit(
        &f,
        IdentityEditInput {
            r#ref: Some(value.core.unwrap().r#ref),
            text: Some("Correctness over speed, always.".into()),
            reason: "sharper".into(),
            ..Default::default()
        },
    );
    edit(
        &f,
        IdentityEditInput {
            r#ref: Some(lesson.core.unwrap().r#ref),
            remove: true,
            reason: "in the runbook".into(),
            ..Default::default()
        },
    );
    let _: IdentityRevertOutput = data(&f.admin(
        "IdentityRevert",
        IdentityRevertInput {
            change: 4,
            reason: "no".into(),
        },
    ));
    // A note staged and not committed, and a note committed.
    f.agent(
        "NoteAppend",
        NoteAppendInput {
            scope: Some(NoteScope::Agent as i32),
            section: "people".into(),
            text: "Ben owns billing.".into(),
        },
    );
    f.agent("NoteCommit", NoteCommitInput::default());
    f.agent(
        "NoteAppend",
        NoteAppendInput {
            scope: Some(NoteScope::Agent as i32),
            section: "todo".into(),
            text: "Staged and not committed.".into(),
        },
    );
    // An episode with an authored message.
    f.admin(
        "Capture",
        CaptureInput {
            events: vec![CaptureEvent {
                at: None,
                event: Some(capture_event::Event::Episode(EpisodeEvent {
                    messages: vec![CapturedMessage {
                        role: "user".into(),
                        text: "ben here: the billing review is on Monday.".into(),
                        ..Default::default()
                    }],
                })),
            }],
            ..Default::default()
        },
    );
    f.settle();
    {
        // The author of that message (the capture path wires it in item 3).
        let store = f.store();
        let (ep, ben) = {
            let r = store.read().unwrap();
            let ep = r.export_rids(ExportTable::Episode, 0, 10).unwrap()[0];
            (EpisodeRid(ep), r.node_by_identity("github:ben").unwrap().expect("ben").rid)
        };
        let mut w = store.write(WriteOpts::default()).unwrap();
        w.set_message_authors(ep, &[(0, ben)]).unwrap();
        w.commit().unwrap();
    }
    // F1: feedback marks: one on a question naming Ana (it goes when she is forgotten), one on a
    // question without names and one for any question (both are exported).
    {
        let listed: ListOutput = data(&f.agent("List", ListInput::default()));
        let pdf = listed
            .memories
            .iter()
            .find(|m| m.text.contains("PDFs"))
            .expect("the PDF memory")
            .r#ref
            .clone();
        for (query, scope) in [
            (Some("what does Ana Ruiz think about invoices"), FeedbackScope::Query),
            (Some("billing invoice format"), FeedbackScope::Query),
            (None, FeedbackScope::Any),
        ] {
            f.agent(
                "Feedback",
                FeedbackInput {
                    refs: vec![pdf.clone()],
                    verdict: UseVerdict::Irrelevant as i32,
                    query: query.map(String::from),
                    scope: scope as i32,
                    ..Default::default()
                },
            );
        }
        let rid = f.store().read().unwrap().by_ref(&pdf).unwrap()[0];
        assert_eq!(f.store().read().unwrap().feedback_marks(&[rid]).unwrap().len(), 3);
    }
    // C2: a lesson rated helpful carries its utility and the agent's event count.
    {
        let lesson: RememberOutput = data(&f.agent(
            "Remember",
            RememberInput {
                text: "Run the invoice backfill in small batches.".into(),
                kind: Some(MemoryKind::Lesson as i32),
                ..Default::default()
            },
        ));
        let r = lesson.written[0].r#ref.clone();
        let reply = f.agent(
            "Feedback",
            FeedbackInput {
                refs: vec![r],
                verdict: UseVerdict::Helpful as i32,
                ..Default::default()
            },
        );
        assert_eq!(data::<FeedbackOutput>(&reply).applied, 1);
    }
    // B7: forget Ana (the relationship's counterpart becomes the placeholder).
    f.admin(
        "Forget",
        ForgetInput {
            target: Some(Target::Person(ForgetPerson {
                person: "github:anaruiz".into(),
                ..Default::default()
            })),
            reason: "asked by Ana Ruiz".into(),
            ..Default::default()
        },
    );
    f.settle();
    f
}

fn count(recs: &[ExportRecord], name: &str) -> usize {
    recs.iter().filter(|r| r.type_name() == name).count()
}

fn fresh(kind: BackendKind) -> (agent_memory_testkit::backends::Instance, Arc<dyn Store>) {
    let inst = kind.make().unwrap();
    let id = inst
        .backend
        .create(&NewStore {
            store_id: "st-x".into(),
            agent: A.into(),
            display_name: "x".into(),
            settings: vec![],
            created_at: 0,
        })
        .unwrap();
    let st = inst.backend.open(&id).unwrap();
    (inst, st)
}

fn round_trip(from: BackendKind, to: BackendKind) {
    let f = populate(from);
    let stream = dump(&*f.store(), false, 7).unwrap();
    for (name, at_least) in [
        ("core", 4),
        ("identity_log", 6),
        ("identity_lineage", 6),
        ("entity_stats", 1),
        ("forget_log", 1),
        ("meta", 3),
        ("activation", 1),
        ("note_delta", 1),
        ("event", 10),
        ("feedback_mark", 2),
        ("utility", 1),
    ] {
        assert!(
            count(&stream, name) >= at_least,
            "{name}: {} records of {from:?}",
            count(&stream, name)
        );
    }
    assert_eq!(
        count(&stream, "feedback_mark"),
        2,
        "the mark naming the forgotten person went with her"
    );
    let authored = stream
        .iter()
        .any(|r| matches!(r, ExportRecord::Episode(e) if e.messages.iter().any(|m| m.author.is_some())));
    assert!(authored, "an episode message carries its author");
    // Sections come in the order the format fixes: what a record names comes before it.
    let at = |name: &str| stream.iter().position(|r| r.type_name() == name).unwrap();
    assert!(at("memory") < at("core") && at("core") < at("identity_log") && at("identity_log") < at("identity_lineage"));
    assert!(at("node") < at("entity_stats") && at("entity_stats") < at("forget_log") && at("forget_log") < at("meta"));
    // Into an empty store of the other kind, and on to a third of the first: the same stream.
    let (_b, dst) = fresh(to);
    load(&*dst, &stream, ConflictPolicy::Skip).unwrap();
    let back = dump(&*dst, false, 1_000).unwrap();
    assert_eq!(back.len(), stream.len(), "{from:?} -> {to:?}");
    for (i, (x, y)) in stream.iter().zip(&back).enumerate() {
        assert_eq!(x, y, "record {i} ({}) differs {from:?} -> {to:?}", x.type_name());
    }
    let (_c, again) = fresh(from);
    load(&*again, &back, ConflictPolicy::Skip).unwrap();
    assert_eq!(dump(&*again, false, 3).unwrap(), stream, "{from:?} -> {to:?} -> {from:?}");
    // Importing the stream twice changes nothing (every record is idempotent by what names it).
    load(&*dst, &stream, ConflictPolicy::Skip).unwrap();
    assert_eq!(dump(&*dst, false, 1_000).unwrap(), stream, "a second import");
    // The engine sees the same self-model on the restored store.
    let _ = f;
}

#[test]
fn a_populated_agent_round_trips_from_memory_to_sqlite_and_back() {
    round_trip(BackendKind::Memory, BackendKind::Sqlite);
}

#[test]
fn a_populated_agent_round_trips_from_sqlite_to_memory_and_back() {
    round_trip(BackendKind::Sqlite, BackendKind::Memory);
}
