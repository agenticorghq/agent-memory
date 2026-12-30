//! A memory is judged with what stood around it: the request that a sentence of the assistant answers, what a memory
//! replaced, and the time that a question is about.
#![forbid(unsafe_code)]

use std::result::Result;
use std::sync::{Arc, Mutex};

use agent_memory_core::pipeline::{distill, run_pending};
use agent_memory_core::ports::*;
use agent_memory_core::proto::v1::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_place";
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
const START: i64 = 1_760_000_000_000; // 9 October 2025

/// Every text is as close to every other. It writes down what it was given.
struct Flat(EmbeddingSpaceSpec, Arc<Mutex<Vec<String>>>);

impl Embedder for Flat {
    fn space(&self) -> &EmbeddingSpaceSpec {
        &self.0
    }
    fn max_batch(&self) -> usize {
        32
    }
    fn state(&self) -> EmbedderState {
        EmbedderState::Ready
    }
    fn embed(&self, _: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        self.1.lock().unwrap().extend(texts.iter().map(|t| t.to_string()));
        Ok(texts.iter().map(|_| vec![0.125; 64]).collect())
    }
}

/// Keeps every sentence but thanks.
struct Keeper;

impl MemoryCurator for Keeper {
    fn reconcile(&self, _: &str, _: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        panic!("a curator that reads is not asked to write");
    }
    fn read(&self, said: &[Said]) -> Result<Option<Vec<Reading>>, String> {
        let one = |s: &Said| Reading {
            keep: !s.text.starts_with("Thank"),
            leans: false,
            quoted: false,
        };
        Ok(Some(said.iter().map(one).collect()))
    }
    fn outdated(&self, _: &str, older: &[&str]) -> Result<Option<Vec<f32>>, String> {
        Ok(Some(vec![0.0; older.len()]))
    }
}

/// Takes a text for an answer if it has all words behind the `|` of a question, and writes down what it read. A text about the
/// harbour replaces one about the hill.
#[derive(Default)]
struct Words(Mutex<Vec<(String, String)>>);

impl Verifier for Words {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        let one = |&(question, text): &(&str, &str)| {
            self.0.lock().unwrap().push((question.into(), text.into()));
            let words = question.split_once('|').map(|q| q.1.trim_end_matches('?'));
            VerifierScores {
                support: match words.is_some_and(|words| words.split_whitespace().all(|w| text.contains(w))) {
                    true => 0.9,
                    false => 0.01,
                },
                ..Default::default()
            }
        };
        Ok(pairs.iter().map(one).collect())
    }
    fn relate(&self, pairs: &[(&str, &str)]) -> Result<Option<Vec<Relation>>, EmbedError> {
        let one = |(later, earlier): &(&str, &str)| Relation {
            replaces: if later.contains("harbour") && earlier.contains("hill") {
                0.95
            } else {
                0.0
            },
            ..Default::default()
        };
        Ok(Some(pairs.iter().map(one).collect()))
    }
}

struct Bank {
    engine: Engine,
    clock: Arc<VirtualClock>,
    words: Arc<Words>,
    embedded: Arc<Mutex<Vec<String>>>,
}

struct Answer {
    out: RecallOutput,
    degraded: Vec<String>,
    /// What the verifier read, and the question that it was asked.
    read: Vec<(String, String)>,
}

impl Answer {
    fn status(&self) -> &str {
        self.out.answer_status.as_deref().unwrap_or_default()
    }

    fn read(&self, text: &str) -> bool {
        self.read.iter().any(|(_, read)| read == text)
    }
}

impl Bank {
    fn new() -> Bank {
        let clock = Arc::new(VirtualClock::new(START));
        let space = EmbeddingSpaceSpec {
            model: "mock-flat".into(),
            weights_hash: "0011223344556677".into(),
            dims: 64,
            pooling: "mean".into(),
            query_prefix: "".into(),
            doc_prefix: "".into(),
            max_tokens: 128,
            code_center: vec![0.0; 64],
        };
        let cfg = EngineConfig {
            extract_jobs: true,
            ..Default::default()
        };
        let (words, embedded) = (Arc::new(Words::default()), Arc::new(Mutex::default()));
        let engine = Engine::open(cfg, Arc::new(MemoryBackend::new()), clock.clone(), Arc::new(SeqIds::new(3)))
            .with_embedder(Arc::new(Flat(space, Arc::clone(&embedded))))
            .with_curator(Arc::new(Keeper))
            .with_verifier(words.clone());
        let bank = Bank {
            engine,
            clock,
            words,
            embedded,
        };
        let create = AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "Place".into(),
            ..Default::default()
        };
        let _: AgentCreateOutput = bank.call(&Caller::admin("adm"), "AgentCreate", create).0;
        bank
    }

    fn call<I: Message, O: Message + Default>(&self, caller: &Caller, method: &str, input: I) -> (O, Vec<String>) {
        let meta = RequestMeta {
            agent: AGENT.into(),
            render: Some(Render::Text as i32),
            ..Default::default()
        };
        let mut request = Vec::new();
        prost::encoding::message::encode(1, &meta, &mut request);
        prost::encoding::message::encode(2, &input, &mut request);
        let raw = self.engine.handle(caller, method, &request).raw();
        assert!(raw.error.is_none(), "{method} failed: {:?}", raw.error);
        let out = O::decode(raw.data.unwrap_or_default().as_slice()).unwrap();
        (out, raw.meta.unwrap_or_default().degraded)
    }

    fn agent<I: Message, O: Message + Default>(&self, method: &str, input: I) -> O {
        self.call(&Caller::agent(AGENT, "dev"), method, input).0
    }

    fn settle(&self) {
        self.clock.advance(HOUR).unwrap();
        run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
    }

    fn remember(&self, text: &str) {
        let input = RememberInput {
            text: text.into(),
            ..Default::default()
        };
        let _: RememberOutput = self.agent("Remember", input);
        self.settle();
    }

    fn hear(&self, turns: &[(&str, &str)]) {
        let messages = turns.iter().map(|(role, text)| CapturedMessage {
            role: role.to_string(),
            text: text.to_string(),
            ..Default::default()
        });
        let episode = EpisodeEvent {
            messages: messages.collect(),
        };
        let input = CaptureInput {
            events: vec![CaptureEvent {
                at: None,
                event: Some(capture_event::Event::Episode(episode)),
            }],
            hook: None,
        };
        let _: CaptureOutput = self.agent("Capture", input);
        self.settle();
        distill::distill_pending(&self.engine, &AGENT.to_string()).unwrap();
        self.settle();
    }

    /// Asks for memories only.
    fn ask(&self, input: RecallInput) -> Answer {
        self.words.0.lock().unwrap().clear();
        let input = RecallInput {
            include: Some(RecallInclude {
                episodes: Some(false),
                ..Default::default()
            }),
            ..input
        };
        let (out, degraded) = self.call(&Caller::agent(AGENT, "dev"), "Recall", input);
        let read = self.words.0.lock().unwrap().clone();
        Answer { out, degraded, read }
    }

    fn answer(&self, question: &str) -> Answer {
        self.ask(RecallInput {
            query: Some(question.into()),
            ..Default::default()
        })
    }
}

const REQUEST: &str = "The export takes ten minutes.";
const LOOKED: &str = "I read the log first.";
const FIX: &str = "I added an index on the date.";

#[test]
fn what_the_assistant_did_is_judged_with_the_request_that_it_answers() {
    let bank = Bank::new();
    bank.hear(&[("user", REQUEST), ("assistant", &format!("{LOOKED} {FIX}")), ("user", "Thank you.")]);
    let answer = bank.answer("What made the export faster |export index?");
    assert_eq!(answer.status(), "answerable", "{}", answer.out.text);
    assert_eq!(answer.out.memories[0].text, FIX);
    assert!(answer.read(&format!("{REQUEST} {LOOKED} {FIX}")), "{:?}", answer.read);
    // Whoever gets the answer has to know what it was about, too.
    assert!(answer.out.text.contains(&format!("(asked: \"{REQUEST}\")")), "{}", answer.out.text);
    // The words of a person stand alone, also after something that the assistant said.
    assert!(answer.read(REQUEST), "{:?}", answer.read);
}

#[test]
fn a_request_and_the_parts_of_the_reply_are_one_answer() {
    let bank = Bank::new();
    bank.hear(&[("user", REQUEST), ("assistant", &format!("{LOOKED} {FIX}"))]);
    let answer = bank.answer("What happened to the export |export?");
    assert_eq!(answer.status(), "answerable", "{}", answer.out.text);
    // Two people's words on the same subject stay two answers to choose from.
    let bank = Bank::new();
    bank.remember("The export takes ten minutes.");
    bank.remember("The export is written in Go.");
    assert_eq!(bank.answer("What is known about the export |export?").status(), "ambiguous");
}

#[test]
fn the_assistants_words_are_also_found_by_what_they_were_about() {
    let bank = Bank::new();
    bank.hear(&[("user", REQUEST), ("assistant", FIX)]);
    let embedded = bank.embedded.lock().unwrap().clone();
    for text in [REQUEST, FIX, &format!("{REQUEST} {FIX}")] {
        assert!(embedded.iter().any(|t| t == text), "{text}: {embedded:?}");
    }
}

#[test]
fn a_deleted_request_leaves_nothing_in_the_vectors_of_the_reply() {
    let bank = Bank::new();
    bank.hear(&[("user", REQUEST), ("assistant", FIX)]);
    let request = bank.answer("Which one is it |ten minutes?").out.memories[0].r#ref.clone();
    let input = ForgetInput {
        target: Some(forget_input::Target::Refs(RefList { refs: vec![request] })),
        purge: true,
        ..Default::default()
    };
    let _: ForgetOutput = bank.agent("Forget", input);
    bank.embedded.lock().unwrap().clear();
    bank.settle();
    let embedded = bank.embedded.lock().unwrap().clone();
    assert!(embedded.contains(&format!("[…] {FIX}")), "{embedded:?}");
    assert!(!embedded.iter().any(|t| t.contains("minutes")), "{embedded:?}");
}

const HILL: &str = "The office is on the hill.";
const HARBOUR: &str = "The office is at the harbour.";

fn moved() -> Bank {
    let bank = Bank::new();
    bank.remember(HILL);
    bank.clock.advance(60 * DAY).unwrap();
    bank.remember(HARBOUR);
    bank
}

#[test]
fn a_question_about_what_came_before_is_answered_from_what_a_memory_replaced() {
    let bank = moved();
    let before = format!("(before 2025-12-08: {HILL})");
    let answer = bank.answer("Where was the office before the harbour |harbour hill?");
    assert_eq!(answer.status(), "answerable", "{}", answer.out.text);
    assert!(
        answer.out.text.contains(&format!("{HARBOUR} ")) && answer.out.text.contains(&before),
        "{}",
        answer.out.text
    );
    // Who asks about today neither waits for it nor gets it.
    let answer = bank.answer("Where is the office |harbour?");
    assert_eq!(answer.status(), "answerable");
    assert!(!answer.out.text.contains("hill"), "{}", answer.out.text);
    assert!(!answer.read.iter().any(|(_, text)| text.contains("hill")), "{:?}", answer.read);
    // Nor does it answer what neither of them says.
    assert_eq!(bank.answer("Who owns the office |owner?").status(), "abstain");
}

#[test]
fn a_question_with_a_time_is_judged_by_what_held_then() {
    let bank = moved();
    let at = |ms: i64| {
        Some(prost_types::Timestamp {
            seconds: ms / 1000,
            nanos: 0,
        })
    };
    let question = "Where was the office |hill?";
    let answer = bank.ask(RecallInput {
        query: Some(question.into()),
        as_of: at(START + 10 * DAY),
        ..Default::default()
    });
    assert_eq!(answer.status(), "answerable", "{}", answer.out.text);
    assert_eq!(answer.out.memories[0].text, HILL);
    let told = (format!("In October 2025: {question}"), format!("In October 2025: {HILL}"));
    assert!(answer.read.contains(&told), "{:?}", answer.read);
    // The vectors of closed memories are still there, so the search by meaning takes part.
    assert!(!answer.degraded.contains(&"vector_as_of".to_string()), "{:?}", answer.degraded);
    // Now is no earlier time.
    let answer = bank.ask(RecallInput {
        query: Some("Where is the office |harbour?".into()),
        as_of: at(bank.clock.now_ms()),
        ..Default::default()
    });
    assert!(answer.read(HARBOUR), "{:?}", answer.read);
}
