//! Background consolidation across a whole bank (v2.2 WP-5): the review of older memories
//! (`pipeline::rem`) and what a new memory is compared with (`pipeline::neighbors`).
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use agent_memory_core::model::enums::{Kind, Sensitivity, Trust as CoreTrust};
use agent_memory_core::pipeline::{jobs, rem};
use agent_memory_core::ports::*;
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{Direction, JobKind, LinkType, MemRid, Memory, WriteOpts};
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_rem";
const T0: i64 = 1_760_000_000_000;
const HOUR: i64 = 3_600_000;
const LONG: Duration = Duration::from_secs(60);

/// A text's first word is its topic. Two texts on one topic are close, on two topics far apart.
struct TopicEmbedder(EmbeddingSpaceSpec, Mutex<HashMap<String, usize>>);

impl TopicEmbedder {
    fn new() -> Self {
        let spec = EmbeddingSpaceSpec {
            model: "mock-topics".into(),
            weights_hash: "0011223344556677".into(),
            dims: 64,
            pooling: "mean".into(),
            query_prefix: "".into(),
            doc_prefix: "".into(),
            max_tokens: 128,
            code_center: vec![0.0; 64],
        };
        Self(spec, Mutex::default())
    }

    fn vector(&self, text: &str) -> Vec<f32> {
        let mut topics = self.1.lock().unwrap();
        let next = topics.len();
        let topic = *topics
            .entry(text.split(' ').next().unwrap_or_default().to_ascii_lowercase())
            .or_insert(next);
        let mut v = vec![0.0f32; 64];
        v[0] = 1.0; // what every text shares
        v[1 + topic % 50] = 1.0;
        v[52 + text.len() % 12] = 0.05; // wording
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        v.iter().map(|x| x / norm).collect()
    }
}

impl Embedder for TopicEmbedder {
    fn space(&self) -> &EmbeddingSpaceSpec {
        &self.0
    }
    fn max_batch(&self) -> usize {
        32
    }
    fn state(&self) -> EmbedderState {
        EmbedderState::Ready
    }
    fn embed(&self, _: Purpose, texts: &[&str]) -> std::result::Result<Vec<Vec<f32>>, EmbedError> {
        Ok(texts.iter().map(|t| self.vector(t)).collect())
    }
}

/// Answers every question with `action` for the memory it is asked about, and keeps the questions.
#[derive(Default)]
struct Curator {
    action: Option<fn(&str) -> CuratorAction>,
    asked: Mutex<Vec<(String, Vec<String>)>>,
    /// Somebody asks to forget Elena Vance while the curator thinks.
    forget_meanwhile: OnceLock<Arc<Engine>>,
    /// How many times it runs out of time before it answers.
    slow: AtomicUsize,
    /// Finds every memory surely true, after this long.
    objects: Option<Duration>,
}

impl MemoryCurator for Curator {
    fn outdated(&self, _: &str, older: &[&str]) -> std::result::Result<Option<Vec<f32>>, String> {
        Ok(self.objects.map(|time| {
            std::thread::sleep(time);
            vec![0.0; older.len()]
        }))
    }

    fn choose(&self, new: &str, existing: &[ExistingMemoryView], _: Instant) -> std::result::Result<Option<Choice>, String> {
        let one_less = |n: usize| n.checked_sub(1);
        if self.slow.try_update(Ordering::Relaxed, Ordering::Relaxed, one_less).is_ok() {
            return Ok(None);
        }
        self.reconcile(new, existing).map(|a| Some(Choice::first(&a)))
    }

    fn reconcile(&self, new: &str, existing: &[ExistingMemoryView]) -> std::result::Result<Vec<CuratorAction>, String> {
        let texts = existing.iter().map(|e| e.text.clone()).collect();
        self.asked.lock().unwrap().push((new.into(), texts));
        if let Some(engine) = self.forget_meanwhile.get() {
            forget_elena(engine);
        }
        Ok(self.action.iter().map(|a| a(&existing[0].r#ref)).collect())
    }
}

/// Thinks that two texts with the same first word say the same, less surely when the later one has
/// "maybe" in it, and that one with "now" in it replaces an earlier one.
struct Topical;

impl Verifier for Topical {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        Ok(vec![VerifierScores::default(); pairs.len()])
    }
    fn relate(&self, pairs: &[(&str, &str)]) -> std::result::Result<Option<Vec<Relation>>, EmbedError> {
        let one = |(later, earlier): &(&str, &str)| {
            let topic = later.split(' ').next() == earlier.split(' ').next();
            let changed = later.contains(" now ");
            let sure = if later.contains(" maybe ") { 0.6 } else { 0.95 };
            Relation {
                same: if topic && !changed { sure } else { 0.0 },
                replaces: if topic && changed { 0.95 } else { 0.0 },
                conflicts: 0.0,
            }
        };
        Ok(Some(pairs.iter().map(one).collect()))
    }
}

struct Bank {
    engine: Arc<Engine>,
    clock: Arc<VirtualClock>,
    ids: Arc<SeqIds>,
    curator: Arc<Curator>,
}

fn call<I: Message, O: Message + Default>(engine: &Engine, caller: &Caller, method: &str, input: I) -> O {
    let meta = RequestMeta {
        agent: AGENT.into(),
        ..Default::default()
    };
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    let r: Reply = engine.handle(caller, method, &b);
    assert!(r.ok(), "{method} failed: {:?}", r.raw().error);
    O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap()
}

fn forget_elena(engine: &Engine) {
    let person = ForgetPerson {
        person: "Elena Vance".into(),
        ..Default::default()
    };
    let input = ForgetInput {
        reason: "privacy request".into(),
        target: Some(forget_input::Target::Person(person)),
        ..Default::default()
    };
    let _: ForgetOutput = call(engine, &Caller::admin("adm"), "Forget", input);
}

impl Bank {
    fn new(action: Option<fn(&str) -> CuratorAction>) -> Bank {
        Bank::with(Curator {
            action,
            ..Default::default()
        })
    }

    fn with(curator: Curator) -> Bank {
        let cfg = EngineConfig {
            check_saved_facts: curator.objects.is_some(),
            ..Default::default()
        };
        let curator = Arc::new(curator);
        let (clock, ids) = (Arc::new(VirtualClock::new(T0)), Arc::new(SeqIds::new(9)));
        let engine = Engine::open(cfg, Arc::new(MemoryBackend::new()), clock.clone(), ids.clone())
            .with_embedder(Arc::new(TopicEmbedder::new()))
            .with_curator(curator.clone())
            .with_verifier(Arc::new(Topical));
        let input = AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "REM".into(),
            ..Default::default()
        };
        let _: AgentCreateOutput = call(&engine, &Caller::admin("adm"), "AgentCreate", input);
        Bank {
            engine: Arc::new(engine),
            clock,
            ids,
            curator,
        }
    }

    fn settle(&self) {
        agent_memory_core::pipeline::run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
    }

    fn remember(&self, text: &str) {
        self.remember_about(text, &[]);
    }

    fn remember_about(&self, text: &str, about: &[&str]) {
        self.write(RememberInput {
            text: text.into(),
            about: about.iter().map(|a| a.to_string()).collect(),
            ..Default::default()
        });
    }

    fn write(&self, input: RememberInput) {
        self.write_only(input);
        self.settle();
    }

    /// Writes without running the pipeline, so the memory has no vector yet.
    fn write_only(&self, input: RememberInput) {
        self.clock.advance(HOUR).unwrap();
        let _: RememberOutput = call(&self.engine, &Caller::agent(AGENT, "dev"), "Remember", input);
    }

    /// Enough other topics to say what "far apart" is.
    fn unrelated(&self) {
        for t in ["Billing", "Garden", "Printer", "Holiday", "Library", "Kitchen", "Museum", "Railway"] {
            self.remember(&format!("{t} notes are kept by the front desk."));
        }
    }

    fn review(&self) -> rem::Review {
        self.clock.advance(HOUR).unwrap();
        let r = rem::run_round(&self.engine, &AGENT.to_string(), LONG).unwrap();
        self.settle();
        r
    }

    fn rows(&self) -> Vec<Memory> {
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let rids: Vec<MemRid> = (1..200).map(MemRid).collect();
        let rows = store.read().unwrap().memories(&rids).unwrap();
        rows
    }

    fn current(&self, topic: &str) -> Vec<Memory> {
        let now = self.clock.now_ms();
        let on_topic = |m: &Memory| m.text.starts_with(topic) && !m.is_rule() && m.retired_at.is_none();
        self.rows().into_iter().filter(|m| on_topic(m) && m.valid_at(now)).collect()
    }

    fn links(&self, from: MemRid, kind: LinkType) -> Vec<MemRid> {
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let links = store.read().unwrap().links(&[from], Direction::Out, Some(&[kind]), 100).unwrap();
        links.into_iter().map(|l| l.to).collect()
    }

    fn recall(&self, query: &str, as_of: Option<i64>) -> Vec<String> {
        let input = RecallInput {
            query: Some(query.into()),
            as_of: as_of.map(agent_memory_core::proto::time::ms_timestamp),
            ..Default::default()
        };
        let out: RecallOutput = call(&self.engine, &Caller::agent(AGENT, "dev"), "Recall", input);
        let topic = query.split(' ').next().unwrap();
        out.memories.into_iter().map(|m| m.text).filter(|t| t.starts_with(topic)).collect()
    }
}

/// Each names a ticket of its own, so that stage consolidate keeps them all for the review.
const FRAGMENTS: [&str; 4] = [
    "Lantern deploys need the VPN (ticket 1).",
    "Lantern can only be deployed over the VPN (ticket 2).",
    "Lantern deployments fail without a VPN connection (ticket 3).",
    "Lantern is deployed from inside the VPN, never outside (ticket 4).",
];

fn supersede(r: &str) -> CuratorAction {
    CuratorAction::Supersede {
        target_ref: r.into(),
        new_text: "Lantern text made up by the model.".into(),
        triple: None,
        reason: "same".into(),
    }
}

fn procedure(_: &str) -> CuratorAction {
    CuratorAction::UpsertProcedure {
        title: "Made up".into(),
        trigger: "by the model".into(),
        steps: vec!["guess".into()],
        about: vec![],
        supersedes_ref: None,
    }
}

fn conflict(r: &str) -> CuratorAction {
    CuratorAction::FlagConflict {
        ref_a: "NEW".into(),
        ref_b: r.into(),
        slot: "vpn".into(),
    }
}

#[test]
fn four_fragments_become_one_memory_and_history_keeps_them() {
    // The curator may answer "nothing to add" or "replace it": both mean the older one can go.
    for action in [None, Some(supersede as fn(&str) -> CuratorAction)] {
        let b = Bank::new(action);
        FRAGMENTS.iter().for_each(|f| b.remember(f));
        b.unrelated();
        let before = b.clock.now_ms();
        assert_eq!(b.current("Lantern").len(), 4);

        let r = b.review();
        assert_eq!((r.merged, r.procedures, r.more), (3, 0, false));
        let left = b.current("Lantern");
        assert_eq!(left.len(), 1, "{left:?}");
        assert_eq!(left[0].text, FRAGMENTS[3], "the newest wording stays, word for word");
        assert!(b.rows().iter().all(|m| !m.text.contains("made up")), "no model text is stored");
        assert_eq!(b.rows().len(), 12, "nothing was added or deleted");

        // One link per replaced memory, each closed when its successor began.
        let mut replaced = 0;
        for m in b.rows().iter().filter(|m| m.text.starts_with("Lantern")) {
            replaced += b.links(m.rid, LinkType::Supersedes).len();
        }
        assert_eq!(replaced, 3);

        assert_eq!(b.recall("Lantern VPN deploy", None), vec![FRAGMENTS[3]]);
        // As things stood before the fourth was written, the third was current.
        let then = b.recall("Lantern VPN deploy", Some(before - 9 * HOUR));
        assert_eq!(then, vec![FRAGMENTS[2]]);

        // The next round has nothing left to look at.
        let asked = b.curator.asked.lock().unwrap().len();
        assert_eq!(b.review(), rem::Review::default());
        assert_eq!(b.curator.asked.lock().unwrap().len(), asked);

        let s: StatusOutput = call(&b.engine, &Caller::agent(AGENT, "dev"), "Status", StatusInput::default());
        let c = s.metrics.unwrap().curator.unwrap();
        assert_eq!((c.rem_rounds, c.rem_merged, c.rem_procedures), (Some(1), Some(3), Some(0)));
    }
}

#[test]
fn unrelated_memories_are_never_put_to_the_curator() {
    let b = Bank::new(Some(supersede));
    b.unrelated();
    let r = b.review();
    assert_eq!((r.reviewed, r.merged), (8, 0));
    assert!(b.curator.asked.lock().unwrap().is_empty());
    let s: StatusOutput = call(&b.engine, &Caller::agent(AGENT, "dev"), "Status", StatusInput::default());
    assert_eq!(s.metrics.unwrap().curator.unwrap().rem_merged, Some(0));
}

#[test]
fn a_conflict_named_by_the_curator_counts_when_the_verifier_is_unsure() {
    for (later, merged, left) in [("Lantern maybe holds key 2.", 0, 2), ("Lantern holds key 2.", 1, 1)] {
        let b = Bank::new(Some(conflict));
        b.remember("Lantern keeps key 1.");
        b.remember(later);
        b.unrelated();
        let r = b.review();
        assert_eq!((r.merged, b.current("Lantern").len()), (merged, left), "{later}");
        assert_eq!(b.curator.asked.lock().unwrap().len(), 1, "a pair is asked about once");
    }
}

#[test]
fn a_repeated_fix_becomes_a_lesson_in_the_words_of_the_bank() {
    let b = Bank::new(Some(procedure));
    b.remember_about("Osprey gave 502 after a deploy; a sidecar restart fixed it.", &["Osprey gateway"]);
    // What the lesson is made of is personal, so the lesson is too.
    b.write(RememberInput {
        text: "Osprey 502 again after deploying, solved by a sidecar restart.".into(),
        about: vec!["Osprey gateway".into()],
        personal: true,
        ..Default::default()
    });
    b.unrelated();
    let newer = b.current("Osprey").pop().unwrap();
    let r = b.review();
    assert_eq!((r.merged, r.procedures), (2, 1));
    let left = b.current("Osprey");
    assert_eq!(left.len(), 1, "{left:?}");
    let lesson = &left[0];
    assert_eq!((lesson.kind(), lesson.created_by.as_str()), (Kind::Lesson, rem::ACTOR));
    assert_eq!(lesson.text, newer.text);
    assert_eq!(lesson.sensitivity, Sensitivity::Personal);
    assert_eq!(lesson.trust, newer.trust);
    assert_eq!(b.links(lesson.rid, LinkType::Supersedes).len(), 2);
    assert_eq!(b.links(lesson.rid, LinkType::DerivedFrom).len(), 2);
}

#[test]
fn rules_and_external_memories_are_left_alone() {
    let b = Bank::new(None);
    b.unrelated();
    let admin = Caller::admin("adm");
    let rule = RuleSpec {
        key: Some("zephyr-policy".into()),
        text: "Zephyr credentials must never be shared.".into(),
        polarity: Polarity::Forbid as i32,
        target: "Zephyr".into(),
        scope: Some(RuleScope::Always as i32),
        ..Default::default()
    };
    let _: RuleAddOutput = call(&b.engine, &admin, "RuleAdd", RuleAddInput { rule: Some(rule) });
    b.settle();
    // An external twin of the fact below, written the way ingestion writes one.
    b.remember("Zephyr credentials are shared by everyone.");
    let external = b.current("Zephyr").pop().unwrap();
    {
        let store = b.engine.store(AGENT).unwrap().unwrap();
        let mut w = store.write(WriteOpts::default()).unwrap();
        let mut copy = external.clone();
        copy.id = b.ids.uuid_v7(T0 + 7);
        copy.r#ref = agent_memory_core::model::short_ref(agent_memory_core::model::RefKind::Memory, &copy.id);
        copy.text = "Zephyr credentials are printed on the wall.".into();
        copy.text_hash = agent_memory_core::text::text_hash(&copy.text);
        copy.trust = CoreTrust::External;
        copy.stage = agent_memory_core::model::enums::Stage::Received;
        copy.valid_from += 1;
        let new = agent_memory_core::storage::NewMemory {
            memory: copy,
            link_hints: Default::default(),
        };
        let rid = w.insert_memories(&[new]).unwrap()[0];
        w.enqueue(&[jobs::intake_job(JobKind::Encode, rid, CoreTrust::External, T0)])
            .unwrap();
        w.commit().unwrap();
    }
    b.settle();
    let before = b.rows();
    let r = b.review();
    assert_eq!(r.merged, 0);
    assert_eq!(b.rows(), before);
    assert!(b.curator.asked.lock().unwrap().is_empty());
}

#[test]
fn a_new_memory_meets_its_old_version_and_nothing_else() {
    let b = Bank::new(None);
    // Two old phrasings on one topic, then many newer memories about the same entity.
    b.remember_about("Kestrel stores its state in MySQL.", &["Kestrel service"]);
    let topics = [
        "Cron", "Images", "Retries", "Audit", "Paging", "Quota", "Region", "Owner", "Backup", "Logging",
    ];
    for t in topics {
        b.remember_about(&format!("{t} of the scheduler was looked at."), &["Kestrel service"]);
    }
    let before = b.rows().iter().filter(|m| m.valid_to.is_none()).count();
    b.remember_about("Kestrel now stores its state in PostgreSQL.", &["Kestrel service"]);
    let left = b.current("Kestrel");
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].text.contains("PostgreSQL"));
    let after = b.rows().iter().filter(|m| m.valid_to.is_none()).count();
    assert_eq!(after, before, "one closed, one added");
}

#[test]
fn a_round_keeps_to_its_budget_and_resumes_where_it_stopped() {
    let b = Bank::new(None);
    FRAGMENTS.iter().for_each(|f| b.remember(f));
    b.unrelated();
    let agent = AGENT.to_string();
    let r = rem::run_round(&b.engine, &agent, Duration::ZERO).unwrap();
    assert_eq!((r.reviewed, r.more), (0, true));
    assert_eq!(b.current("Lantern").len(), 4);
    assert_eq!(b.review().merged, 3);
}

#[test]
fn a_review_that_ran_out_of_time_is_finished_by_a_later_round() {
    let b = Bank::new(None);
    FRAGMENTS.iter().for_each(|f| b.remember(f));
    b.unrelated();
    b.curator.slow.store(2, Ordering::Relaxed);
    for _ in 0..2 {
        let r = rem::run_round(&b.engine, &AGENT.to_string(), LONG).unwrap();
        assert_eq!((r.merged, r.more, r.unfinished), (0, true, true));
        assert_eq!(b.current("Lantern").len(), 4, "nothing is decided without an answer");
    }
    assert_eq!(b.review().merged, 3);
}

#[test]
fn an_unfinished_review_goes_before_the_other_agents() {
    let b = Bank::new(None);
    let input = AgentCreateInput {
        agent_id: Some("agt_aaa_other".into()),
        display_name: "Other".into(),
        ..Default::default()
    };
    let _: AgentCreateOutput = call(&b.engine, &Caller::admin("adm"), "AgentCreate", input);
    FRAGMENTS.iter().for_each(|f| b.remember(f));
    b.unrelated();
    b.curator.slow.store(1, Ordering::Relaxed);
    let go = |first: Option<&String>| {
        rem::run_all_agents(&b.engine, LONG, first, &AtomicBool::new(false))
            .unwrap()
            .unfinished
    };
    let left = go(None);
    assert_eq!(left.as_deref(), Some(AGENT));
    assert_eq!(b.current("Lantern").len(), 4);
    assert_eq!(go(left.as_ref()), None);
    assert_eq!(b.current("Lantern").len(), 1);
}

#[test]
fn a_review_gets_past_a_memory_whose_news_the_curator_objects_to() {
    let budget = Duration::from_millis(100);
    let b = Bank::with(Curator {
        objects: Some(budget),
        ..Default::default()
    });
    b.unrelated();
    // Each of them ends all before it, says the verifier.
    (1..=4).for_each(|port| b.remember(&format!("Lantern now runs on port {port}.")));
    let mut rounds = 0;
    while rem::run_round(&b.engine, &AGENT.to_string(), budget).unwrap().more {
        rounds += 1;
        assert!(rounds < 50, "the review stands still");
    }
    assert_eq!(b.current("Lantern").len(), 4);
}

#[test]
fn a_memory_still_in_the_pipeline_waits_for_the_next_round() {
    let b = Bank::new(None);
    b.unrelated();
    b.remember(FRAGMENTS[0]);
    b.write_only(RememberInput {
        text: FRAGMENTS[1].into(),
        ..Default::default()
    });
    let agent = AGENT.to_string();
    let r = rem::run_round(&b.engine, &agent, LONG).unwrap();
    assert_eq!((r.reviewed, r.merged), (9, 0));
    b.settle();
    let r = rem::run_round(&b.engine, &agent, LONG).unwrap();
    assert_eq!((r.reviewed, r.merged), (1, 1));
}

#[test]
fn recall_never_waits_for_a_review() {
    let b = Bank::new(None);
    FRAGMENTS.iter().for_each(|f| b.remember(f));
    b.unrelated();
    b.recall("Lantern VPN deploy", None);
    assert!(b.curator.asked.lock().unwrap().is_empty(), "reads do not call the curator");
}

#[test]
fn memories_about_a_forgotten_person_are_not_read_or_merged() {
    for forgotten in [false, true] {
        let b = Bank::new(None);
        b.unrelated();
        b.remember_about("Elena keeps spare key 1 in the shed.", &["Elena Vance"]);
        b.remember_about("Elena has her spare key 2 in the shed.", &["Elena Vance"]);
        if forgotten {
            forget_elena(&b.engine);
        }
        b.clock.advance(HOUR).unwrap();
        let r = rem::run_round(&b.engine, &AGENT.to_string(), LONG).unwrap();
        let expected = if forgotten { (0, 0) } else { (1, 1) };
        assert_eq!((r.merged, b.curator.asked.lock().unwrap().len()), expected);
    }
}

#[test]
fn a_person_forgotten_during_a_review_is_not_copied_into_a_lesson() {
    let b = Bank::new(Some(procedure));
    b.unrelated();
    b.remember_about("Elena reset the router and the office came back.", &["Elena Vance"]);
    b.remember_about("Elena reset the router again and the office came back.", &["Elena Vance"]);
    let before = b.rows().len();
    assert!(b.curator.forget_meanwhile.set(b.engine.clone()).is_ok());
    b.clock.advance(HOUR).unwrap();
    let r = rem::run_round(&b.engine, &AGENT.to_string(), LONG).unwrap();
    assert_eq!(b.curator.asked.lock().unwrap().len(), 1);
    assert_eq!((r.merged, r.procedures, b.rows().len()), (0, 0, before));
}

#[test]
fn a_pinned_memory_is_not_closed() {
    let b = Bank::new(None);
    b.write(RememberInput {
        text: FRAGMENTS[0].into(),
        tags: vec![agent_memory_core::model::memory::PINNED_TAG.into()],
        ..Default::default()
    });
    b.remember(FRAGMENTS[1]);
    b.unrelated();
    assert_eq!(b.current("Lantern")[0].tags, ["pinned"]);
    assert_eq!(b.review().merged, 0);
    assert_eq!(b.current("Lantern").len(), 2);
}

#[test]
fn a_review_keeps_a_memory_open_that_later_news_ends_or_repeats_in_part() {
    const LIST: &str = "Depot Alpha runs v1. Depot Beta runs v1.";
    for news in ["Depot Beta now runs v2.", "Depot Beta runs v1."] {
        let bank = Bank::new(None);
        bank.unrelated();
        bank.remember(LIST);
        bank.remember(news);
        bank.review();

        let current: Vec<String> = bank.current("Depot").into_iter().map(|m| m.text).collect();
        assert!(current.iter().any(|t| t == LIST) && current.len() == 2, "{news}: {current:?}");
    }
}

#[test]
fn the_same_words_in_another_order_are_not_the_same_again() {
    for (first, second, both) in [
        ("Debt: Ada owes Ivar 40 euros.", "Debt: Ivar owes Ada 40 euros.", true),
        ("Debt: Ada owes Ivar 40 euros.", "Debt: ada owes ivar 40 euros", false),
    ] {
        let bank = Bank::new(None);
        bank.unrelated();
        bank.remember(first);
        bank.remember(second);
        bank.review();

        let current = bank.current("Debt");
        assert_eq!(current.len(), 1 + usize::from(both), "{second}: {current:?}");
        let linked = current.iter().any(|m| !bank.links(m.rid, LinkType::Supports).is_empty());
        assert!(!both || !linked, "{second}");
    }
}
