//! What a distilled memory cites, and what forgetting a person in the same conversation does to it.
#![forbid(unsafe_code)]

use std::result::Result;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use agent_memory_core::model::{enums::Kind, identity::Facet};
use agent_memory_core::pipeline::{distill, due::Due, PipelineControl};
use agent_memory_core::ports::{CuratorAction, ExistingMemoryView, MemoryCurator, SeqIds, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::read::inspect::{Listing, Show};
use agent_memory_core::storage::{
    AgentId, ArchiveMode, Backend, Capabilities, CheckReport, NewStore, ReadTxn, Registry, SchemaVersion, Store, StoreError,
    StoreErrorKind, StoreId, WriteOpts, WriteTxn,
};
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const A: &str = "agt_distill";
const DEPLOYS: &str = "Warehouse deploys run every Friday.";
const PERSON: &str = "Marguerite Oduya";

/// Learns `facts` from any conversation. With an engine, the person is forgotten while it reads.
struct Curator {
    facts: Vec<&'static str>,
    forget: Arc<OnceLock<Arc<Engine>>>,
}

impl MemoryCurator for Curator {
    fn reconcile(&self, _: &str, _: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        if let Some(engine) = self.forget.get() {
            forget(engine);
        }
        let add = |text: &&str| CuratorAction::Add {
            kind: Kind::Fact,
            text: text.to_string(),
            triple: None,
            about: vec![],
            valid_from_ms: None,
            salience: None,
        };
        Ok(self.facts.iter().map(add).collect())
    }
}

fn call<I: Message>(engine: &Engine, caller: &Caller, method: &str, input: I) -> Reply {
    call_for(engine, A, caller, method, input)
}

fn call_for<I: Message>(engine: &Engine, bank: &str, caller: &Caller, method: &str, input: I) -> Reply {
    let meta = RequestMeta {
        agent: bank.into(),
        session: Some(Session {
            id: "s1".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    let r = engine.handle(caller, method, &b);
    assert!(r.ok(), "{method}: {:?}", r.raw().error);
    r
}

fn agent<I: Message, O: Message + Default>(engine: &Engine, method: &str, input: I) -> O {
    let r = call(engine, &Caller::agent(A, "dev_d"), method, input);
    O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap()
}

fn forget(engine: &Engine) {
    let person = forget_input::Target::Person(ForgetPerson {
        person: PERSON.into(),
        ..Default::default()
    });
    let input = ForgetInput {
        target: Some(person),
        ..Default::default()
    };
    let _: ForgetOutput = agent(engine, "Forget", input);
    drain(engine);
}

fn drain(engine: &Engine) {
    engine
        .drain(Some(&A.to_string()), Instant::now() + Duration::from_secs(10))
        .unwrap();
}

/// An engine that has distilled one conversation into `facts`.
fn engine(curator: Arc<dyn MemoryCurator>) -> Arc<Engine> {
    engine_at(Arc::new(VirtualClock::new(1_760_000_000_000)), curator)
}

fn engine_at(clock: Arc<VirtualClock>, curator: Arc<dyn MemoryCurator>) -> Arc<Engine> {
    engine_on(Arc::new(MemoryBackend::new()), clock, curator)
}

fn engine_on(backend: Arc<dyn Backend>, clock: Arc<VirtualClock>, curator: Arc<dyn MemoryCurator>) -> Arc<Engine> {
    let cfg = EngineConfig {
        extract_jobs: true,
        ..Default::default()
    };
    let engine = Arc::new(Engine::open(cfg, backend, clock, Arc::new(SeqIds::new(1))).with_curator(curator));
    let create = AgentCreateInput {
        agent_id: Some(A.into()),
        display_name: "Distill".into(),
        ..Default::default()
    };
    call(&engine, &Caller::admin("adm"), "AgentCreate", create);
    engine
}

fn said(role: &str, text: &str) -> CapturedMessage {
    CapturedMessage {
        role: role.into(),
        text: text.into(),
        ..Default::default()
    }
}

fn capture(engine: &Engine, messages: Vec<CapturedMessage>) {
    capture_for(engine, A, messages);
}

fn capture_for(engine: &Engine, bank: &str, messages: Vec<CapturedMessage>) {
    let input = CaptureInput {
        events: vec![CaptureEvent {
            at: None,
            event: Some(capture_event::Event::Episode(EpisodeEvent { messages })),
        }],
        hook: None,
    };
    call_for(engine, bank, &Caller::agent(bank, "dev_d"), "Capture", input);
}

fn learned(facts: Vec<&'static str>, forget_meanwhile: bool) -> Arc<Engine> {
    let while_reading = Arc::new(OnceLock::new());
    let engine = engine(Arc::new(Curator {
        facts,
        forget: while_reading.clone(),
    }));
    let messages = vec![
        said("user", "Remember that the warehouse deploys run every Friday."),
        said("assistant", "Noted."),
        said("user", "Marguerite Oduya says hello."),
    ];
    capture(&engine, messages);
    // The person is known, so there is somebody to forget.
    let known = RememberInput {
        text: "Checkout is owned by Marguerite Oduya.".into(),
        triple: Some(Triple {
            subject: "Checkout".into(),
            predicate: "OWNED_BY".into(),
            object: PERSON.into(),
        }),
        ..Default::default()
    };
    let _: RememberOutput = agent(&engine, "Remember", known);
    drain(&engine);
    if forget_meanwhile {
        assert!(while_reading.set(engine.clone()).is_ok());
    }
    distill::distill_pending(&engine, &A.to_string()).unwrap();
    drain(&engine);
    engine
}

fn recalled(engine: &Engine) -> Vec<String> {
    let input = RecallInput {
        query: Some("When do the warehouse deploys run?".into()),
        ..Default::default()
    };
    let out: RecallOutput = agent(engine, "Recall", input);
    out.memories.into_iter().map(|m| m.text).collect()
}

#[test]
fn forgetting_a_person_leaves_what_the_same_conversation_taught() {
    let engine = learned(vec![DEPLOYS], false);
    assert_eq!(recalled(&engine), [DEPLOYS]);
    forget(&engine);
    assert_eq!(recalled(&engine), [DEPLOYS], "it does not rest on the turn that names them");
}

/// A curator that writes refers to the conversation itself as "NEW". That one is stored too.
struct OfTheConversation;

impl MemoryCurator for OfTheConversation {
    fn reconcile(&self, _: &str, _: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        Ok(vec![CuratorAction::UpdateRelationship {
            counterpart: PERSON.into(),
            summary: "Runs the warehouse.".into(),
            lineage_refs: vec!["NEW".into()],
        }])
    }
}

/// Counts how often it is asked, and never gives an answer that makes sense.
struct Useless {
    asked: AtomicUsize,
    repeats: bool,
}

impl MemoryCurator for Useless {
    fn repeats_itself(&self) -> bool {
        self.repeats
    }
    fn reconcile(&self, _: &str, _: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        Err("no JSON object or array in curator output".into())
    }
}

#[test]
fn a_curator_that_repeats_itself_is_asked_once() {
    for (repeats, asked) in [(true, 1), (false, 6)] {
        let curator = Arc::new(Useless {
            asked: AtomicUsize::new(0),
            repeats,
        });
        let clock = Arc::new(VirtualClock::new(1_760_000_000_000));
        let engine = engine_at(clock.clone(), curator.clone());
        capture(&engine, vec![said("user", "The warehouse deploys run every Friday.")]);
        for _ in 0..10 {
            distill::distill_pending(&engine, &A.to_string()).unwrap();
            clock.advance(2 * 3_600_000).unwrap();
        }
        assert_eq!(curator.asked.load(Ordering::Relaxed), asked);
    }
}

/// A curator that loads when it is asked, and counts how often it is asked.
#[derive(Default)]
struct Asleep {
    asked: AtomicUsize,
    awake: AtomicBool,
}

impl MemoryCurator for Asleep {
    fn state(&self) -> &'static str {
        if self.awake.load(Ordering::Relaxed) {
            "ready"
        } else {
            "unloaded"
        }
    }
    fn reconcile(&self, _: &str, _: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        self.awake.store(true, Ordering::Relaxed);
        self.asked.fetch_add(1, Ordering::Relaxed);
        Ok(vec![])
    }
}

#[test]
fn a_few_words_wait_for_a_curator_that_is_not_in_memory() {
    let curator = Arc::new(Asleep::default());
    let clock = Arc::new(VirtualClock::new(1_760_000_000_000));
    let engine = engine_at(clock.clone(), curator.clone());
    let round = || distill::distill_pending(&engine, &A.to_string()).unwrap();
    let asked = || curator.asked.load(Ordering::Relaxed);

    capture(&engine, vec![said("user", "ok, thanks!"), said("assistant", "You're welcome.")]);
    round();
    assert_eq!(asked(), 0, "not worth loading it");
    clock.advance(300_000).unwrap();
    capture(&engine, vec![said("user", "The warehouse deploys run every Friday.")]);
    round();
    assert_eq!(asked(), 1, "worth it");
    clock.advance(300_000).unwrap();
    round();
    assert_eq!(asked(), 2, "read while it is in memory anyway");

    curator.awake.store(false, Ordering::Relaxed);
    capture(&engine, vec![said("user", "I'm diabetic.")]);
    for minutes in (0..60).step_by(5) {
        round();
        assert_eq!(asked(), 2, "after {minutes} minutes");
        clock.advance(300_000).unwrap();
    }
    round();
    assert_eq!(asked(), 3, "nothing is dropped unread");
}

/// The curator takes seconds, and a caller that stopped waiting asks again.
#[test]
fn a_repeated_reconcile_gets_the_answer_without_asking_again() {
    let curator = Arc::new(Asleep::default());
    let engine = engine(curator.clone());
    let reconcile = |key: &str| {
        let meta = RequestMeta {
            agent: A.into(),
            idempotency_key: key.into(),
            ..Default::default()
        };
        let input = ReconcileInput {
            text: DEPLOYS.into(),
            ..Default::default()
        };
        let mut b = Vec::new();
        prost::encoding::message::encode(1, &meta, &mut b);
        prost::encoding::message::encode(2, &input, &mut b);
        assert!(engine.handle(&Caller::agent(A, "dev_d"), "Reconcile", &b).ok());
        curator.asked.load(Ordering::Relaxed)
    };
    assert_eq!((reconcile("k1"), reconcile("k1"), reconcile("k2")), (1, 1, 2));
}

#[test]
fn what_a_long_conversation_teaches_fits_into_a_memory() {
    let engine = engine(Arc::new(OfTheConversation));
    capture(&engine, vec![said("user", &"Marguerite Oduya runs the warehouse. ".repeat(100))]);
    distill::distill_pending(&engine, &A.to_string()).unwrap();
    let all = Listing {
        show: Show::All,
        limit: 50,
        ..Default::default()
    };
    let (rows, ..) = engine.inspect(A).unwrap().list(&all).unwrap();
    assert!(!rows.is_empty());
    for row in rows {
        assert!(row.memory.text.chars().count() <= 2_000, "{} characters", row.memory.text.len());
    }
}

#[test]
fn a_distilled_fact_reaches_the_session_brief() {
    let engine = learned(vec![DEPLOYS], false);
    let input = ContextInput {
        brief: Some(true),
        task: Some("prepare the warehouse deploys".into()),
        ..Default::default()
    };
    let out: ContextOutput = agent(&engine, "Context", input);
    let entries = out.brief.unwrap().entries;
    let entry = entries.iter().find(|e| e.text.contains("Friday")).expect("in the brief");
    assert_eq!(
        entry.support, "asserted",
        "nobody knows who the user was, so their turn is not cited"
    );
    assert_eq!(entry.sources.len(), 1, "{:?}", entry.sources);
}

#[test]
fn a_person_forgotten_while_the_curator_reads_is_not_written_back() {
    let engine = learned(vec!["Marguerite Oduya runs the warehouse deploys."], true);
    let all = Listing {
        show: Show::All,
        limit: 50,
        ..Default::default()
    };
    let (rows, ..) = engine.inspect(A).unwrap().list(&all).unwrap();
    let named: Vec<_> = rows.iter().filter(|v| v.memory.text.contains("Marguerite")).collect();
    assert!(named.is_empty(), "{:?}", named.iter().map(|v| &v.memory.text).collect::<Vec<_>>());
}

/// Reads what it hears as [`DEPLOYS`], counts how often it is asked, and then lets the next `refused` writes fail.
struct Trouble {
    kind: StoreErrorKind,
    refuse: usize,
    refused: AtomicUsize,
    asked: AtomicUsize,
}

impl MemoryCurator for Trouble {
    fn reconcile(&self, _: &str, _: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        if self.asked.fetch_add(1, Ordering::Relaxed) == 0 {
            self.refused.store(self.refuse, Ordering::Relaxed);
        }
        Ok(vec![CuratorAction::Add {
            kind: Kind::Fact,
            text: DEPLOYS.into(),
            triple: None,
            about: vec![],
            valid_from_ms: None,
            salience: None,
        }])
    }
}

struct TroubledBackend(MemoryBackend, Arc<Trouble>);
struct TroubledStore(Arc<dyn Store>, Arc<Trouble>);

impl Backend for TroubledBackend {
    fn capabilities(&self) -> Capabilities {
        self.0.capabilities()
    }
    fn registry(&self) -> &dyn Registry {
        self.0.registry()
    }
    fn open(&self, id: &StoreId) -> Result<Arc<dyn Store>, StoreError> {
        Ok(Arc::new(TroubledStore(self.0.open(id)?, self.1.clone())))
    }
    fn create(&self, spec: &NewStore) -> Result<StoreId, StoreError> {
        self.0.create(spec)
    }
    fn archive(&self, id: &StoreId, mode: ArchiveMode) -> Result<(), StoreError> {
        self.0.archive(id, mode)
    }
}

impl Store for TroubledStore {
    fn id(&self) -> &StoreId {
        self.0.id()
    }
    fn agent(&self) -> &AgentId {
        self.0.agent()
    }
    fn schema_version(&self) -> Result<SchemaVersion, StoreError> {
        self.0.schema_version()
    }
    fn read(&self) -> Result<Box<dyn ReadTxn + '_>, StoreError> {
        self.0.read()
    }
    fn write(&self, opts: WriteOpts) -> Result<Box<dyn WriteTxn + '_>, StoreError> {
        let left = |n: usize| n.checked_sub(1);
        match self.1.refused.try_update(Ordering::Relaxed, Ordering::Relaxed, left) {
            Ok(_) => Err(StoreError::new(self.1.kind, "not now")),
            Err(_) => self.0.write(opts),
        }
    }
    fn close(&self) -> Result<(), StoreError> {
        self.0.close()
    }
    fn check(&self) -> Result<CheckReport, StoreError> {
        self.0.check()
    }
    fn backup_into(&self, dest: &std::path::Path) -> Result<(), StoreError> {
        self.0.backup_into(dest)
    }
    fn vacuum(&self) -> Result<(), StoreError> {
        self.0.vacuum()
    }
    fn checkpoint(&self) -> Result<(), StoreError> {
        self.0.checkpoint()
    }
}

fn troubled(kind: StoreErrorKind, refuse: usize) -> (Arc<Trouble>, Arc<VirtualClock>, Arc<Engine>) {
    let curator = Arc::new(Trouble {
        kind,
        refuse,
        refused: AtomicUsize::new(0),
        asked: AtomicUsize::new(0),
    });
    let clock = Arc::new(VirtualClock::new(1_760_000_000_000));
    let backend = Arc::new(TroubledBackend(MemoryBackend::new(), curator.clone()));
    let engine = engine_on(backend, clock.clone(), curator.clone());
    (curator, clock, engine)
}

/// Reading takes seconds to minutes, waiting for a store that is busy takes one.
#[test]
fn what_was_read_is_saved_as_soon_as_the_store_is_free() {
    let (curator, _, engine) = troubled(StoreErrorKind::Busy, 1);
    capture(&engine, vec![said("user", "The warehouse deploys run every Friday.")]);
    let round = distill::run_round(&engine, &A.to_string(), 1).unwrap();
    assert_eq!((round.conversations, round.memories, round.failed), (1, 1, 0));
    assert!(round.broken.is_none());
    drain(&engine);
    assert_eq!(recalled(&engine), [DEPLOYS]);
    assert_eq!(curator.asked.load(Ordering::Relaxed), 1);
}

#[test]
fn a_result_that_cannot_be_saved_does_not_keep_others_waiting() {
    let (curator, clock, engine) = troubled(StoreErrorKind::Io, 1);
    let other = "agt_other";
    let create = AgentCreateInput {
        agent_id: Some(other.into()),
        display_name: "Other".into(),
        ..Default::default()
    };
    call(&engine, &Caller::admin("adm"), "AgentCreate", create);
    let both = [A.to_string(), other.to_string()];
    for agent in &both {
        let heard = vec![said("user", "The warehouse deploys run every Friday.")];
        capture_for(&engine, agent, heard.clone());
        capture_for(&engine, agent, heard);
    }
    let mut due = Due::default();
    let mut rounds = || {
        let mut out = vec![];
        distill::run_all_agents(&engine, &mut due, 2, |agent, r| {
            out.push((agent.clone(), r.conversations, r.failed, r.broken.is_some()))
        })
        .unwrap();
        out.sort();
        out
    };
    assert_eq!(rounds(), [(both[0].clone(), 2, 1, true), (both[1].clone(), 2, 0, false)]);
    assert_eq!(rounds(), [], "its lease has not ended");
    clock.advance(120_000).unwrap();
    assert_eq!(rounds(), [(both[0].clone(), 1, 0, false)]);
    assert_eq!(curator.asked.load(Ordering::Relaxed), 5);
}

/// Proposes both a relationship update and an identity trait grounded in the incoming observation.
struct CoreCurator;

impl MemoryCurator for CoreCurator {
    fn reconcile(&self, _: &str, _: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        Ok(vec![
            CuratorAction::UpdateRelationship {
                counterpart: PERSON.into(),
                summary: "Prefers short status updates.".into(),
                lineage_refs: vec!["NEW".into()],
            },
            CuratorAction::ProposeIdentity {
                facet: Facet::Style,
                text: "Checks session provenance before answering.".into(),
                lineage_refs: vec!["NEW".into()],
            },
        ])
    }
}

fn call_with_session<I: Message, O: Message + Default>(engine: &Engine, session_id: Option<&str>, method: &str, input: I) -> O {
    let meta = RequestMeta {
        agent: A.into(),
        render: Some(Render::Text as i32),
        session: session_id.map(|id| Session {
            id: id.into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    let r = engine.handle(&Caller::agent(A, "dev_d"), method, &b);
    assert!(r.ok(), "{method}: {:?}", r.raw().error);
    O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap()
}

fn memory_session(engine: &Engine, needle: &str) -> Option<String> {
    let all = Listing {
        show: Show::All,
        limit: 50,
        ..Default::default()
    };
    let (rows, ..) = engine.inspect(A).unwrap().list(&all).unwrap();
    rows.into_iter()
        .find(|row| row.memory.text.contains(needle))
        .unwrap_or_else(|| panic!("missing memory containing {needle:?}"))
        .memory
        .session
}

#[test]
fn relationship_and_identity_memories_keep_their_session() {
    const REL: &str = "Prefers short status updates.";
    const ID: &str = "Checks session provenance before answering.";

    // 1. From Reconcile with a session.
    let eng = engine(Arc::new(CoreCurator));
    let out: ReconcileOutput = call_with_session(
        &eng,
        Some("s_reconcile"),
        "Reconcile",
        ReconcileInput {
            text: "Marguerite asked for short status updates.".into(),
            ..Default::default()
        },
    );
    assert_eq!((out.relationships_updated, out.identity_proposed), (1, 1));
    assert_eq!(memory_session(&eng, REL).as_deref(), Some("s_reconcile"));
    assert_eq!(memory_session(&eng, ID).as_deref(), Some("s_reconcile"));

    // 2. From a captured conversation learned in the background.
    let eng = engine(Arc::new(CoreCurator));
    let _: CaptureOutput = call_with_session(
        &eng,
        Some("s_capture"),
        "Capture",
        CaptureInput {
            events: vec![CaptureEvent {
                at: None,
                event: Some(capture_event::Event::Episode(EpisodeEvent {
                    messages: vec![said("user", "Marguerite asked for short status updates.")],
                })),
            }],
            hook: None,
        },
    );
    distill::distill_pending(&eng, &A.to_string()).unwrap();
    assert_eq!(memory_session(&eng, REL).as_deref(), Some("s_capture"));
    assert_eq!(memory_session(&eng, ID).as_deref(), Some("s_capture"));

    // 3. Memories written without a session (as before this change) keep working.
    let eng = engine(Arc::new(CoreCurator));
    let out: ReconcileOutput = call_with_session(
        &eng,
        None,
        "Reconcile",
        ReconcileInput {
            text: "Marguerite asked for short status updates.".into(),
            ..Default::default()
        },
    );
    assert_eq!((out.relationships_updated, out.identity_proposed), (1, 1));
    assert_eq!(memory_session(&eng, REL), None);
    assert_eq!(memory_session(&eng, ID), None);
    let ctx: ContextOutput = call_with_session(&eng, None, "Context", ContextInput::default());
    let pinned = ctx.pinned.unwrap().text.unwrap_or_default();
    assert!(pinned.contains(PERSON), "{pinned}");
    assert!(pinned.contains(ID), "{pinned}");
}
