//! `forget --purge` on both stores: the conversation that a deleted memory came from does not bring it back, not to
//! Recall and not to background learning, and what else was said there stays.
#![forbid(unsafe_code)]

use std::result::Result;
use std::sync::Arc;

use agent_memory_core::pipeline::{distill, run_pending};
use agent_memory_core::ports::*;
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{EpisodeRid, JobKind, MemRid, Memory, NewJob, WriteOpts};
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
            keep: ["Hill", "door", "It "].iter().any(|w| s.text.contains(w)),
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

struct Checker;

impl Verifier for Checker {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        let one = |(a, b): &(&str, &str)| VerifierScores {
            support: if about_school(a) == about_school(b) { 0.95 } else { 0.0 },
            ..Default::default()
        };
        Ok(pairs.iter().map(one).collect())
    }
    fn relate(&self, pairs: &[(&str, &str)]) -> Result<Option<Vec<Relation>>, EmbedError> {
        let one = |(a, b): &(&str, &str)| Relation {
            same: if about_school(a) && about_school(b) { 0.95 } else { 0.0 },
            ..Default::default()
        };
        Ok(Some(pairs.iter().map(one).collect()))
    }
}

struct Bank {
    engine: Engine,
    clock: Arc<VirtualClock>,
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
            engine = engine.with_embedder(Arc::new(Topics(space))).with_verifier(Arc::new(Checker));
        }
        let b = Bank {
            engine,
            clock,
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
        let messages = messages.collect();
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
        let input = ForgetInput {
            target: Some(forget_input::Target::Refs(RefList { refs })),
            purge: true,
            ..Default::default()
        };
        let meta = RequestMeta {
            dry_run,
            ..Default::default()
        };
        let r = self.call(&Caller::agent(A, "dev"), "Forget", meta, input);
        assert!(r.ok(), "{:?}", r.raw().error);
        let raw = r.raw();
        let out = ForgetOutput::decode(raw.data.unwrap_or_default().as_slice()).unwrap();
        (out, raw.meta.unwrap_or_default().warnings)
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
        assert_eq!(warnings, ["said_elsewhere"]);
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
        b.purge(vec![saved], false);
        b.learn();
        assert_eq!(b.memories(), ["It has a blue gate."]);
        let after = b.rows().remove(0);
        assert_eq!((after.valid_from, after.created_by), (before.valid_from, before.created_by));
        let store = b.engine.store(A).unwrap().unwrap();
        assert_eq!(store.read().unwrap().evidence_of(&[after.rid]).unwrap().len(), 1);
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
