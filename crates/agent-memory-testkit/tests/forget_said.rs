//! `forget --purge` on both stores: the conversation that a deleted memory came from does not bring it back, not to
//! Recall and not to background learning, and what else was said there stays.
#![forbid(unsafe_code)]

use std::result::Result;
use std::sync::{Arc, Mutex};

use agent_memory_core::pipeline::{distill, run_pending};
use agent_memory_core::ports::*;
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{
    CoreRid, CoreStatus, EpisodeRid, Facet, JobKind, MemRid, Memory, MemoryChange, NewCore, NewEpisode, NewJob, NewMemory, RawTriple,
    Store, WriteOpts,
};
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_testkit::BackendKind;
use prost::Message;

const A: &str = "agt_school";
const KINDS: [BackendKind; 2] = [BackendKind::Memory, BackendKind::Sqlite];
const MINUTE: i64 = 60_000;
const SAID: &str = "My daughter Livia goes to Hill School. The door code is 4711.";
const NOTED: &str = "Noted: Livia goes to Hill School.";
const GONE: &str = "[…]";
/// The same in other words.
const REWORDED: &str = "Livia is a pupil at Hill.";
const QUESTION: &str = "Which school does Livia go to, and what is the door code?";

/// Quotes what is said about schools and doors. "It" leans on what was said before.
struct Reader;

impl MemoryCurator for Reader {
    fn writes(&self) -> bool {
        false
    }
    fn reconcile(&self, _: &str, _: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        panic!("it only reads");
    }
    fn read(&self, said: &[Said]) -> Result<Option<Vec<Reading>>, String> {
        let one = |s: &Said| Reading {
            keep: ["Hill", "door", "It ", "meeting"].iter().any(|w| s.text.contains(w)),
            leans: s.text.starts_with("It "),
            ..Default::default()
        };
        Ok(Some(said.iter().map(one).collect()))
    }
}

fn about_school(text: &str) -> bool {
    text.contains("Livia") && text.contains("Hill")
}

/// One direction for the school, one for everything else.
struct Topics(EmbeddingSpaceSpec);

impl Embedder for Topics {
    fn space(&self) -> &EmbeddingSpaceSpec {
        &self.0
    }
    fn max_batch(&self) -> usize {
        4
    }
    fn state(&self) -> EmbedderState {
        EmbedderState::Ready
    }
    fn embed(&self, _: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let one = |t: &&str| {
            let mut v = vec![0.0; 8];
            v[usize::from(!about_school(t))] = 1.0;
            v
        };
        Ok(texts.iter().map(one).collect())
    }
}

/// Compares by topic. What is said about a school "maybe" is less certain, and two days for a meeting are two values. Runs
/// `meanwhile` once, as if it happened while it reads.
#[derive(Default)]
struct Checker {
    meanwhile: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

fn about_days(a: &str, b: &str) -> bool {
    a.contains("meeting") && b.contains("meeting")
}

impl Verifier for Checker {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        let one = |(a, b): &(&str, &str)| VerifierScores {
            support: match about_school(a) == about_school(b) {
                true if a.contains("maybe") || b.contains("maybe") => 0.3,
                true => 0.95,
                false => 0.0,
            },
            ..Default::default()
        };
        Ok(pairs.iter().map(one).collect())
    }
    fn relate(&self, pairs: &[(&str, &str)]) -> Result<Option<Vec<Relation>>, EmbedError> {
        if let Some(meanwhile) = self.meanwhile.lock().unwrap().take() {
            meanwhile();
        }
        let one = |(a, b): &(&str, &str)| Relation {
            same: match about_school(a) && about_school(b) {
                true if a.contains("maybe") || b.contains("maybe") => 0.01,
                true => 0.95,
                false => 0.0,
            },
            conflicts: if about_days(a, b) { 0.98 } else { 0.0 },
            ..Default::default()
        };
        Ok(Some(pairs.iter().map(one).collect()))
    }
}

struct Bank {
    engine: Engine,
    clock: Arc<VirtualClock>,
    checker: Arc<Checker>,
    _inst: agent_memory_testkit::backends::Instance,
}

impl Bank {
    fn open(kind: BackendKind, models: bool) -> Bank {
        let inst = kind.make().unwrap();
        let clock = Arc::new(VirtualClock::new(1_772_355_600_000));
        let cfg = EngineConfig {
            extract_jobs: true,
            ..Default::default()
        };
        let mut engine = Engine::open(cfg, inst.backend.clone(), clock.clone(), Arc::new(SeqIds::new(9))).with_curator(Arc::new(Reader));
        let checker = Arc::new(Checker::default());
        if models {
            let space = EmbeddingSpaceSpec {
                model: "topics".into(),
                weights_hash: "0".repeat(64),
                dims: 8,
                pooling: "cls".into(),
                query_prefix: String::new(),
                doc_prefix: String::new(),
                max_tokens: 512,
                code_center: vec![0.0; 8],
            };
            engine = engine.with_embedder(Arc::new(Topics(space))).with_verifier(checker.clone());
        }
        let b = Bank {
            engine,
            clock,
            checker,
            _inst: inst,
        };
        let create = AgentCreateInput {
            agent_id: Some(A.into()),
            display_name: "School".into(),
            ..Default::default()
        };
        assert!(b.call(&Caller::admin("adm"), "AgentCreate", RequestMeta::default(), create).ok());
        b
    }

    fn call<I: Message>(&self, caller: &Caller, method: &str, mut meta: RequestMeta, input: I) -> Reply {
        meta.agent = A.into();
        let mut b = Vec::new();
        prost::encoding::message::encode(1, &meta, &mut b);
        prost::encoding::message::encode(2, &input, &mut b);
        self.engine.handle(caller, method, &b)
    }

    fn agent<I: Message, O: Message + Default>(&self, method: &str, meta: RequestMeta, input: I) -> O {
        let r = self.call(&Caller::agent(A, "dev"), method, meta, input);
        assert!(r.ok(), "{method} failed: {:?}", r.raw().error);
        O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap()
    }

    fn learn(&self) {
        self.clock.advance(MINUTE).unwrap();
        distill::distill_pending(&self.engine, &A.to_string()).unwrap();
        run_pending(&self.engine, &A.to_string(), true).unwrap();
        self.clock.advance(MINUTE).unwrap();
    }

    fn capture_in(&self, session: Option<Session>, turns: &[(&str, &str)]) {
        let messages = turns.iter().map(|(role, text)| CapturedMessage {
            role: role.to_string(),
            text: text.to_string(),
            ..Default::default()
        });
        self.capture_all(session, messages.collect());
    }

    /// What a person of this name said, and the assistant after them.
    fn told_by(&self, name: &str, said: &str, answer: &str) {
        let one = |role: &str, text: &str, name: Option<&str>| CapturedMessage {
            role: role.into(),
            text: text.into(),
            author: name.map(|name| Author {
                name: name.into(),
                kind: "person".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        self.capture_all(None, vec![one("user", said, Some(name)), one("assistant", answer, None)]);
    }

    fn capture_all(&self, session: Option<Session>, messages: Vec<CapturedMessage>) {
        let events = vec![CaptureEvent {
            at: None,
            event: Some(capture_event::Event::Episode(EpisodeEvent { messages })),
        }];
        let meta = RequestMeta {
            session,
            ..Default::default()
        };
        self.agent::<_, CaptureOutput>("Capture", meta, CaptureInput { events, hook: None });
        self.learn();
    }

    fn capture(&self, turns: &[(&str, &str)]) {
        self.capture_in(None, turns);
    }

    fn remember(&self, text: &str) -> String {
        let input = RememberInput {
            text: text.into(),
            ..Default::default()
        };
        let out: RememberOutput = self.agent("Remember", RequestMeta::default(), input);
        self.learn();
        out.written[0].r#ref.clone()
    }

    fn rows(&self) -> Vec<Memory> {
        let store = self.engine.store(A).unwrap().unwrap();
        let rows = store.read().unwrap().memories(&(1..50).map(MemRid).collect::<Vec<_>>());
        rows.unwrap()
    }

    /// The texts of the memories, sorted.
    fn memories(&self) -> Vec<String> {
        let mut texts: Vec<String> = self.rows().into_iter().map(|m| m.text).collect();
        texts.sort();
        texts
    }

    fn messages(&self) -> Vec<String> {
        let store = self.engine.store(A).unwrap().unwrap();
        let txn = store.read().unwrap();
        let episodes = (1..20).filter_map(|rid| txn.episode(EpisodeRid(rid)).unwrap());
        episodes.flat_map(|e| e.1).map(|m| m.text).collect()
    }

    fn refs_of(&self, text: &str) -> Vec<String> {
        let rows = self.rows().into_iter().filter(|m| m.text == text);
        rows.map(|m| m.r#ref).collect()
    }

    fn purge(&self, refs: Vec<String>, dry_run: bool) -> (ForgetOutput, Vec<String>) {
        let (out, warnings, _) = self.purge_of(forget_input::Target::Refs(RefList { refs }), dry_run, "");
        (out, warnings)
    }

    /// What was counted, the warnings and the text.
    fn purge_of(&self, target: forget_input::Target, dry_run: bool, key: &str) -> (ForgetOutput, Vec<String>, String) {
        let input = ForgetInput {
            target: Some(target),
            purge: true,
            ..Default::default()
        };
        let meta = RequestMeta {
            dry_run,
            idempotency_key: key.into(),
            render: Some(Render::Text as i32),
            ..Default::default()
        };
        let r = self.call(&Caller::agent(A, "dev"), "Forget", meta, input);
        assert!(r.ok(), "{:?}", r.raw().error);
        let raw = r.raw();
        let out = ForgetOutput::decode(raw.data.unwrap_or_default().as_slice()).unwrap();
        (out, raw.meta.unwrap_or_default().warnings, r.rendered.unwrap_or_default())
    }

    fn store(&self) -> Arc<dyn Store> {
        self.engine.store(A).unwrap().unwrap()
    }

    /// Everything that Recall hands over.
    fn recall(&self) -> String {
        let input = RecallInput {
            query: Some(QUESTION.into()),
            ..Default::default()
        };
        let out: RecallOutput = self.agent("Recall", RequestMeta::default(), input);
        let texts = out.memories.iter().map(|m| m.text.clone());
        texts
            .chain(out.evidence.iter().map(|e| e.text.clone()))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Has every conversation read again, as `maintain relearn` does.
    fn read_again(&self) {
        let store = self.engine.store(A).unwrap().unwrap();
        let mut txn = store.write(WriteOpts::default()).unwrap();
        for rid in 1..20 {
            if txn.episode(EpisodeRid(rid)).unwrap().is_some() {
                let job = NewJob {
                    kind: JobKind::Extract,
                    target: format!("e:{rid}"),
                    priority: 50,
                    next_attempt_at: 0,
                };
                txn.enqueue(&[job]).unwrap();
            }
        }
        txn.commit().unwrap();
        self.learn();
    }
}

#[test]
fn a_deleted_fact_does_not_come_back_from_its_conversation() {
    for kind in KINDS {
        for models in [false, true] {
            let b = Bank::open(kind, models);
            b.capture(&[("user", SAID), ("assistant", NOTED)]);
            let learned = b.refs_of("My daughter Livia goes to Hill School.");
            assert_eq!(learned.len(), 1, "{:?}", b.memories());
            assert!(b.recall().contains("Hill"));

            let (dry, _) = b.purge(learned.clone(), true);
            assert_eq!(b.messages(), [SAID, NOTED], "a dry run only counts");
            let (out, _) = b.purge(learned, false);
            assert_eq!(out, dry);
            assert_eq!(b.messages()[0], "[…] The door code is 4711.");
            if models {
                // "Noted: …" was a memory of its own, and it goes too.
                assert_eq!(out.purged, 2);
                assert_eq!(b.messages()[1], GONE);
                assert_eq!(b.memories(), ["The door code is 4711."]);
                assert!(!b.recall().contains("Hill"), "{}", b.recall());
            } else {
                // Words alone don't tell: the note says nothing of a daughter.
                assert_eq!(b.messages()[1], NOTED);
            }
            assert!(b.recall().contains("4711"));
            b.read_again();
            assert_eq!(b.memories().iter().any(|m| m.contains("Hill")), !models, "{:?}", b.memories());
        }
    }
}

#[test]
fn other_words_are_taken_out_where_a_model_can_tell() {
    for kind in KINDS {
        let b = Bank::open(kind, true);
        b.capture(&[("user", REWORDED), ("assistant", "Is Livia in the garden?")]);
        b.capture(&[(
            "tool",
            r#"{"saved":"Livia goes to \"Hill School\".","door":"The door code is 4711."}"#,
        )]);
        let saved = b.remember("Livia goes to Hill School.");
        let own = b.remember("Hill is where Livia learns.");
        let (out, warnings) = b.purge(vec![saved], false);
        assert_eq!(out.purged, 2, "with the one that was learned: {:?}", b.memories());
        let tool = r#"{"saved":"[…]\".","door":"The door code is 4711."}"#;
        assert_eq!(b.messages(), [GONE, "Is Livia in the garden?", tool]);
        // Somebody saved this one, so it is for them to delete.
        assert_eq!(b.memories(), ["Hill is where Livia learns."]);
        assert_eq!(warnings, ["reworded_deleted", "said_elsewhere"]);
        b.purge(vec![own], false);
        assert!(b.memories().is_empty() && !b.recall().contains("Hill"));
    }
}

#[test]
fn what_a_learned_memory_says_besides_is_kept() {
    for kind in KINDS {
        let b = Bank::open(kind, true);
        b.capture(&[("user", "Livia goes to Hill School. It has a blue gate.")]);
        assert_eq!(b.memories(), ["Livia goes to Hill School. It has a blue gate."]);
        let before = b.rows().remove(0);
        let saved = b.remember("Livia goes to Hill School.");
        let (out, _) = b.purge(vec![saved], false);
        assert_eq!(out.purged, 1);
        b.learn();
        // The same memory with fewer words: what else is known about it stays.
        let after = b.rows().remove(0);
        assert_eq!(b.memories(), ["It has a blue gate."]);
        assert_eq!((after.rid, &after.r#ref, after.trust), (before.rid, &before.r#ref, before.trust));
        assert_eq!(
            (after.sensitivity, after.valid_from, after.recorded_at),
            (before.sensitivity, before.valid_from, before.recorded_at)
        );
        assert_eq!(after.search_extra, "");
        let store = b.store();
        let txn = store.read().unwrap();
        assert_eq!(txn.evidence_of(&[after.rid]).unwrap().len(), 1);
        let space = txn.spaces().unwrap()[0].id;
        assert_eq!(txn.codes_of(space, &[after.rid]).unwrap().len(), 1, "it has a vector again");
    }
}

#[test]
fn another_value_for_the_same_thing_stays() {
    for kind in KINDS {
        let b = Bank::open(kind, true);
        b.capture(&[("user", "The meeting is on Thursdays at ten.")]);
        b.capture(&[("user", "The meeting is on Mondays at ten.")]);
        let old = b.refs_of("The meeting is on Thursdays at ten.");
        let new = b.refs_of("The meeting is on Mondays at ten.").remove(0);
        let (out, warnings, text) = b.purge_of(forget_input::Target::Refs(RefList { refs: old }), false, "");
        assert_eq!((out.purged, warnings), (1, vec!["said_elsewhere".to_string()]));
        assert!(text.contains(&format!("if they still say it: {new}")), "{text}");
        assert_eq!(b.memories(), ["The meeting is on Mondays at ten."]);
        assert_eq!(b.messages(), [GONE, "The meeting is on Mondays at ten."]);
    }
}

#[test]
fn the_answer_quotes_what_went_in_other_words() {
    let maybe = "Livia is maybe at Hill.";
    for kind in KINDS {
        let b = Bank::open(kind, true);
        b.capture(&[("user", maybe), ("tool", "Livia maybe likes Hill.")]);
        let kept = b.refs_of(maybe).remove(0);
        let saved = b.remember("Livia goes to Hill School.");
        let refs = || forget_input::Target::Refs(RefList { refs: vec![saved.clone()] });
        let dry = b.purge_of(refs(), true, "");
        let (out, warnings, text) = b.purge_of(refs(), false, "once");
        assert_eq!((&out, &warnings), (&dry.0, &dry.1), "a dry run says all of it");
        assert!(
            dry.2.contains("would go too") && dry.2.contains(&text[text.find("\n- ").unwrap()..]),
            "{}",
            dry.2
        );
        // Not certain enough for a memory. So that stays, with the sentence that it was made of, and is named.
        assert_eq!(b.memories(), [maybe]);
        assert_eq!(b.messages(), [maybe, GONE]);
        assert_eq!(warnings, ["reworded_deleted", "said_elsewhere"]);
        let quote = |by: &str, said: &str| text.contains(&format!("save it again:\n- {by}, 2026-03-01, e-")) && text.contains(said);
        assert!(quote("tool", ": Livia maybe likes Hill.\n"), "{text}");
        assert!(text.contains(&format!("if they still say it: {kept}\n")), "{text}");
        // The same call again changes nothing and gives the same answer, in case the first one got lost.
        assert_eq!(b.purge_of(refs(), false, "once"), (out, warnings, text));
        b.purge(vec![kept], false);
        assert_eq!(b.messages(), [GONE, GONE]);
        // The answer was part of the conversation, too.
        b.capture(&[("tool", "- Livia maybe likes Hill.")]);
        assert_eq!(b.messages().last().unwrap(), GONE);
        // It was another fact, so the agent saves it again. From then on it can be said.
        b.remember("Livia maybe likes Hill.");
        b.capture(&[("user", "No, keep that: Livia maybe likes Hill.")]);
        assert_eq!(b.messages().last().unwrap(), "No, keep that: Livia maybe likes Hill.");
    }
}

#[test]
fn what_another_person_says_about_themselves_stays() {
    const DESK: &str = "I sit next to the door.";
    const NOTED: &str = "Noted, I sit next to the door.";
    for kind in KINDS {
        let b = Bank::open(kind, false);
        b.told_by("Marta", DESK, NOTED);
        b.told_by("Henrik", DESK, "Ok.");
        let [marta, henrik] = &b.refs_of(DESK)[..] else {
            panic!("{:?}", b.memories())
        };
        let purge = |m: &String, dry_run| b.purge_of(forget_input::Target::Refs(RefList { refs: vec![m.clone()] }), dry_run, "");
        for dry_run in [true, false] {
            let (_, warnings, text) = purge(marta, dry_run);
            assert_eq!(warnings, ["said_elsewhere"], "{text}");
            assert!(text.contains(&format!("still say it: {henrik}\n")), "{text}");
            assert!(
                text.contains("\n- Henrik, 2026-03-01, e-") && text.contains(&format!(": {DESK}\n")),
                "{text}"
            );
        }
        assert_eq!(b.messages(), [GONE, "Noted, […].", DESK, "Ok."]);
        b.read_again();
        assert!(b.refs_of(DESK).contains(henrik));
        let store = b.store();
        let txn = store.read().unwrap();
        let rids: Vec<MemRid> = b.rows().iter().map(|m| m.rid).collect();
        let nodes: Vec<_> = txn.mentions_in(&rids).unwrap().iter().map(|m| m.node).collect();
        let names: Vec<String> = txn.nodes(&nodes).unwrap().into_iter().map(|n| n.name).collect();
        assert!(
            names.iter().all(|n| n == "Henrik"),
            "nothing is learned from Marta's again: {names:?}"
        );
        drop(txn);
        // Whoever said it says it again, and so does the other.
        b.told_by("Marta", DESK, "Ok.");
        b.told_by("Henrik", DESK, "Ok.");
        assert_eq!(b.messages()[4..], [GONE, "Ok.", DESK, "Ok."]);
        // A memory without a speaker is about everybody.
        let saved = b.remember(DESK);
        purge(&saved, false);
        assert!(!b.messages().contains(&DESK.to_string()), "{:?}", b.messages());
        assert!(b.refs_of(DESK).is_empty());
    }
}

#[test]
fn a_caller_without_text_gets_the_quotes_and_refs_as_warnings() {
    for kind in KINDS {
        let b = Bank::open(kind, true);
        let many: Vec<String> = (0..30).map(|i| format!("Livia maybe likes Hill {i}.")).collect();
        let turns: Vec<(&str, &str)> = many.iter().map(|t| ("tool", t.as_str())).collect();
        b.capture(&turns);
        let own = b.remember("Hill is where Livia learns.");
        let saved = b.remember("Livia goes to Hill School.");
        let input = ForgetInput {
            target: Some(forget_input::Target::Refs(RefList { refs: vec![saved] })),
            purge: true,
            ..Default::default()
        };
        let r = b.call(&Caller::agent(A, "dev"), "Forget", RequestMeta::default(), input);
        let warnings = r.raw().meta.unwrap().warnings;
        assert!(warnings.contains(&format!("said_elsewhere: {own}")), "{warnings:?}");
        for said in &many {
            let quoted = |w: &String| w.starts_with("reworded_deleted: tool, 2026-03-01, e-") && w.ends_with(said);
            assert_eq!(warnings.iter().filter(|w| quoted(w)).count(), 1, "{warnings:?}");
        }
        let messages = ["Livia goes to Hill School.", "Milk."].map(|text| CapturedMessage {
            role: "user".into(),
            text: text.into(),
            ..Default::default()
        });
        let events = vec![CaptureEvent {
            at: None,
            event: Some(capture_event::Event::Episode(EpisodeEvent { messages: messages.into() })),
        }];
        let input = CaptureInput { events, hook: None };
        let r = b.call(&Caller::agent(A, "dev"), "Capture", RequestMeta::default(), input);
        assert_eq!(r.raw().meta.unwrap().warnings, ["deleted_said_again: 1 messages"]);
    }
}

#[test]
fn a_short_sentence_or_a_triple_does_not_go_unseen() {
    for kind in KINDS {
        let b = Bank::open(kind, false);
        b.capture(&[("user", "Livia goes to Hill School. It is 学校.")]);
        assert_eq!(b.memories(), ["Livia goes to Hill School. It is 学校."]);
        let refs = |text: &str| {
            forget_input::Target::Refs(RefList {
                refs: vec![b.remember(text)],
            })
        };
        b.purge_of(refs("Livia goes to Hill School."), false, "");
        assert_eq!(b.memories(), ["It is 学校."]);

        // An extractor also gives a triple, which would go on saying it. So this one goes as a whole.
        let b = Bank::open(kind, false);
        b.capture(&[("user", "Livia goes to Hill School and rides a bike there. It has a blue gate.")]);
        let mut learned = b.rows().remove(0);
        let store = b.store();
        let mut txn = store.write(WriteOpts::default()).unwrap();
        (learned.id, learned.r#ref) = (uuid_v7_from(1, [7; 16]), "m-7777777777".into());
        learned.triple = Some(RawTriple {
            subject: "Livia".into(),
            predicate: "GOES_TO".into(),
            object: "Hill School".into(),
        });
        let evidence = txn.evidence_of(&[learned.rid]).unwrap();
        let new = NewMemory {
            memory: learned,
            link_hints: Default::default(),
        };
        let rid = txn.insert_memories(&[new]).unwrap()[0];
        txn.put_evidence(rid, evidence[0].episode, &[0]).unwrap();
        txn.commit().unwrap();
        drop(store);
        let refs = |text: &str| {
            forget_input::Target::Refs(RefList {
                refs: vec![b.remember(text)],
            })
        };
        let (out, _, text) = b.purge_of(refs("Livia goes to Hill School."), false, "");
        assert_eq!(
            (out.purged, b.memories()),
            (2, vec!["and rides a bike there. It has a blue gate.".to_string()])
        );
        let first = "- a learned memory: Livia goes to Hill School and rides a bike there.\n";
        assert!(
            text.contains(first) && text.contains("- a learned memory: It has a blue gate.\n"),
            "{text}"
        );
    }
}

#[test]
fn what_is_pinned_or_of_a_more_trusted_source_stays() {
    let said = "Livia goes to Hill School.";
    for kind in KINDS {
        let b = Bank::open(kind, false);
        b.capture(&[("user", said)]);
        let pinned = b.rows().remove(0);
        let store = b.store();
        let mut txn = store.write(WriteOpts::default()).unwrap();
        let tags = Some(vec!["pinned".to_string()]);
        txn.update_memories(&[MemoryChange {
            rid: pinned.rid,
            tags,
            ..Default::default()
        }])
        .unwrap();
        txn.commit().unwrap();
        let messages = vec![CapturedMessage {
            role: "user".into(),
            text: said.into(),
            ..Default::default()
        }];
        let events = vec![CaptureEvent {
            at: None,
            event: Some(capture_event::Event::Episode(EpisodeEvent { messages })),
        }];
        let input = CaptureInput { events, hook: None };
        assert!(b.call(&Caller::admin("adm"), "Capture", RequestMeta::default(), input).ok());
        let saved = b.remember("Livia goes to Hill School. The gate is blue.");
        let target = forget_input::Target::Refs(RefList { refs: vec![saved] });
        let (_, warnings, text) = b.purge_of(target, false, "");
        assert_eq!(b.memories(), [said]);
        assert_eq!(b.messages(), [GONE, said]);
        assert_eq!(warnings, ["said_elsewhere", "reworded_unchecked"][..warnings.len()]);
        assert!(text.contains("1 messages of a more trusted source stay"), "{text}");
        assert!(text.contains(&pinned.r#ref), "{text}");
    }
}

#[test]
fn what_is_part_of_the_identity_stays() {
    for kind in KINDS {
        let b = Bank::open(kind, false);
        b.capture(&[("user", "Livia goes to Hill School.")]);
        let m = b.rows().remove(0);
        let store = b.store();
        let mut txn = store.write(WriteOpts::default()).unwrap();
        let core = NewCore {
            rid: CoreRid(0),
            id: uuid_v7_from(1, [5; 16]),
            r#ref: "c-0505050505".into(),
            memory: m.rid,
            facet: Facet::SelfKnowledge,
            counterpart: None,
            status: CoreStatus::Active,
            strength: 1.0,
            evidence_count: 1,
            supersedes: None,
            last_change: None,
            proposed_at: 0,
            activated_at: Some(0),
            probation_until: None,
            ended_at: None,
        };
        txn.put_core(&core).unwrap();
        txn.commit().unwrap();
        let saved = b.remember("Livia goes to Hill School. The gate is blue.");
        let (out, warnings, text) = b.purge_of(forget_input::Target::Refs(RefList { refs: vec![saved] }), false, "");
        assert_eq!((out.purged, b.memories()), (1, vec![m.text]));
        assert!(
            warnings.contains(&"said_elsewhere".to_string()) && text.contains(&m.r#ref),
            "{text}"
        );
    }
}

#[test]
fn what_is_stored_while_the_models_read_is_caught_up_with() {
    for kind in KINDS {
        let b = Bank::open(kind, true);
        b.capture(&[("user", SAID), ("tool", NOTED)]);
        let mut learned = b.rows().into_iter().find(|m| m.text.contains("Hill")).unwrap();
        let purged = vec![learned.r#ref.clone()];
        let store = b.store();
        // A capture that was checked just before, and a memory learned just before.
        let meanwhile = move || {
            let mut txn = store.write(WriteOpts::default()).unwrap();
            let (mut episode, mut messages) = txn.episode(EpisodeRid(1)).unwrap().unwrap();
            let id = |n: u8| uuid_v7_from(1, [n; 16]);
            (episode.id, episode.r#ref) = (id(77), "e-7777777777".into());
            messages.truncate(1);
            txn.put_episode(&NewEpisode { episode, messages }).unwrap();
            let evidence = txn.evidence_of(&[learned.rid]).unwrap();
            (learned.id, learned.r#ref) = (id(78), "m-7878787878".into());
            learned.text = "So my daughter Livia goes to Hill School.".into();
            let new = NewMemory {
                memory: learned,
                link_hints: Default::default(),
            };
            let rid = txn.insert_memories(&[new]).unwrap()[0];
            txn.put_evidence(rid, evidence[0].episode, &[evidence[0].seq]).unwrap();
            txn.commit().unwrap();
        };
        *b.checker.meanwhile.lock().unwrap() = Some(Box::new(meanwhile));
        let (out, _) = b.purge(purged, false);
        assert_eq!(out.purged, 2);
        assert_eq!(b.memories(), ["The door code is 4711."]);
        let rest = "[…] The door code is 4711.";
        assert_eq!(b.messages(), [rest, GONE, rest]);
    }
}

#[test]
fn a_subject_takes_its_conversations_along() {
    for kind in KINDS {
        let b = Bank::open(kind, false);
        let said = "Лена живёт в Омске, и ей там нравится.";
        b.capture(&[("user", &format!("Да! {said} Ок."))]);
        let input = RememberInput {
            text: said.into(),
            about: vec!["Лена".into()],
            triple: Some(Triple {
                subject: "Лена".into(),
                predicate: "LIVES_IN".into(),
                object: "Омск".into(),
            }),
            ..Default::default()
        };
        let _: RememberOutput = b.agent("Remember", RequestMeta::default(), input);
        b.learn();
        let (out, _, _) = b.purge_of(forget_input::Target::Subject("Лена".into()), false, "");
        assert_eq!(out.purged, 1);
        assert_eq!(b.messages(), ["Да! […] Ок."]);
    }
}

#[test]
fn asking_to_forget_does_not_say_it_again() {
    for kind in KINDS {
        let b = Bank::open(kind, false);
        let saved = b.remember("Livia goes to Hill School.");
        b.purge(vec![saved.clone()], false);
        let ask = "Please forget that Livia goes to Hill School! And buy milk.";
        let session = |id: &str, fork: Option<&str>| {
            Some(Session {
                id: id.into(),
                fork_of: fork.map(|s| ForkPoint {
                    session: s.into(),
                    ..Default::default()
                }),
                ..Default::default()
            })
        };
        b.capture_in(session("s1", None), &[("user", ask)]);
        assert_eq!(b.messages(), ["Please forget that […]! And buy milk."]);
        assert!(b.memories().is_empty());
        // An hour later nothing is left of it, so it can be learned again.
        b.clock.advance(60 * MINUTE).unwrap();
        b.capture(&[("user", SAID)]);
        assert_eq!(b.messages().last().unwrap(), SAID);
        // A copy of the first conversation is still known as one.
        if kind != BackendKind::Memory {
            b.capture_in(session("s2", Some("s1")), &[("user", ask), ("assistant", "Milk it is.")]);
            assert_eq!(b.messages().last().unwrap(), "Milk it is.");
            assert_eq!(b.messages().len(), 3);
        }
    }
}

#[test]
fn a_refused_delete_changes_nothing() {
    for kind in KINDS {
        let b = Bank::open(kind, false);
        b.capture(&[("user", SAID)]);
        let input = ForgetInput {
            target: Some(forget_input::Target::Refs(RefList {
                refs: vec![b.refs_of("My daughter Livia goes to Hill School.").remove(0), "m-0000000000".into()],
            })),
            purge: true,
            ..Default::default()
        };
        let r = b.call(&Caller::agent(A, "dev"), "Forget", RequestMeta::default(), input);
        assert!(!r.ok());
        assert_eq!(b.messages(), [SAID]);
        assert_eq!(b.memories().len(), 2);
        b.capture(&[("user", "Livia goes to Hill School.")]);
        assert_eq!(b.messages().last().unwrap(), "Livia goes to Hill School.");
    }
}
