//! A memory is judged with what stood around it: the request that a sentence of the assistant answers, and the time that a
//! question is about.
#![forbid(unsafe_code)]

use std::result::Result;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_memory_core::pipeline::{distill, run_pending};
use agent_memory_core::ports::*;
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::VecRid;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_place";
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
const START: i64 = 1_760_000_000_000; // 9 October 2025

/// Texts about the export are the closest to each other, and all others are too. It writes down what it was given.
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
        let place = |text: &&str| match text.contains("export") {
            true => [0.16, 0.076],
            false => [0.076, 0.16],
        };
        Ok(texts.iter().map(place).map(|v| v.repeat(32)).collect())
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
            wish: false,
        };
        Ok(Some(said.iter().map(one).collect()))
    }
    fn outdated(&self, _: &str, older: &[&str]) -> Result<Option<Vec<f32>>, String> {
        Ok(Some(vec![0.0; older.len()]))
    }
}

/// Takes a text for an answer if it has all words behind the `|` of a question and none that follows a `-`, and perhaps for one
/// if it has a word that follows a `~`. It writes down what it read. A text about the harbour replaces one about the hill.
#[derive(Default)]
struct Words(Mutex<Vec<(String, String)>>, Option<Only>);

/// The deeper verifier, for which this text is the only answer.
struct Only(&'static str);

impl Verifier for Only {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        let one = |&(_, text): &(&str, &str)| VerifierScores {
            support: if text == self.0 { 0.9 } else { 0.01 },
            ..Default::default()
        };
        Ok(pairs.iter().map(one).collect())
    }
}

impl Verifier for Words {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        let one = |&(question, text): &(&str, &str)| {
            self.0.lock().unwrap().push((question.into(), text.into()));
            let words = question.split_once('|').map_or("", |q| q.1.trim_end_matches('?'));
            let (doubtful, sure): (Vec<&str>, Vec<&str>) = words.split_whitespace().partition(|w| w.starts_with('~'));
            let fits = |w: &str| w.strip_prefix('-').map_or(text.contains(w), |w| !text.contains(w));
            VerifierScores {
                support: match () {
                    () if !sure.is_empty() && sure.into_iter().all(fits) => 0.9,
                    () if doubtful.iter().any(|w| text.contains(&w[1..])) => 0.3,
                    () => 0.01,
                },
                contradict: if question.contains("in Go") && text.contains("in Rust")
                    || question.contains("in Rust") && text.contains("in Go")
                {
                    0.9
                } else {
                    0.0
                },
                ..Default::default()
            }
        };
        Ok(pairs.iter().map(one).collect())
    }
    fn deeper(&self) -> Option<&dyn Verifier> {
        self.1.as_ref().map(|v| v as &dyn Verifier)
    }
    /// Too busy for anything that a request stands before, if the question starts with "Busy".
    fn verify_within(&self, pairs: &[(&str, &str)], _: Duration) -> Result<Option<Vec<VerifierScores>>, EmbedError> {
        let late =
            |(question, text): &(&str, &str)| question.starts_with("Busy") && text.strip_prefix(REQUEST).is_some_and(|t| !t.is_empty());
        if pairs.iter().any(late) {
            return Ok(None);
        }
        self.verify(pairs).map(Some)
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
        Self::with(Words::default())
    }

    fn with(words: Words) -> Bank {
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
        let (words, embedded) = (Arc::new(words), Arc::new(Mutex::default()));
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

    /// What is embedded from now on until all is done.
    fn made_again(&self) -> Vec<String> {
        self.embedded.lock().unwrap().clear();
        self.settle();
        self.embedded.lock().unwrap().clone()
    }

    fn vectors(&self) -> usize {
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let txn = store.read().unwrap();
        let spaces = txn.spaces().unwrap();
        spaces.iter().map(|s| txn.vector_rows(s.id, VecRid(0), 100).unwrap().len()).sum()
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
        let message = |(role, text): &(&str, &str)| CapturedMessage {
            role: role.to_string(),
            text: text.to_string(),
            ..Default::default()
        };
        self.capture(turns.iter().map(message).collect());
    }

    fn capture(&self, messages: Vec<CapturedMessage>) {
        let episode = EpisodeEvent { messages };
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
fn what_was_said_around_a_memory_does_not_hide_its_answer() {
    let bank = Bank::new();
    bank.hear(&[("user", REQUEST), ("assistant", &format!("{LOOKED} {FIX}"))]);
    let around = format!("{REQUEST} {LOOKED} {FIX}");
    // The verifier finds the answer only in few words.
    let answer = bank.answer("Where is there an index |index date -minutes?");
    assert_eq!(answer.status(), "answerable", "{}", answer.out.text);
    assert_eq!(answer.out.memories[0].text, FIX);
    assert!(
        !answer.read(&around),
        "nothing is read twice if something answers: {:?}",
        answer.read
    );
    // If nothing answers, what was said before is read along where that is about what the question is about.
    let times = |answer: &Answer, text: &str| answer.read.iter().filter(|(_, read)| read == text).count();
    for (question, again) in [("What does the export cost |euros?", 1), ("What does the train cost |euros?", 0)] {
        let answer = bank.answer(question);
        assert_eq!(answer.status(), "abstain", "{}", answer.out.text);
        assert_eq!((times(&answer, FIX), times(&answer, &around)), (1, again), "{:?}", answer.read);
    }
}

/// The deeper verifier reads the best two only. Replies to a request that sounds like the question took both places from a
/// person's own words.
#[test]
fn replies_do_not_push_out_a_note_that_answers_alone() {
    const NOTE: &str = "It hangs on Tuesdays.";
    let bank = Bank::with(Words(Mutex::default(), Some(Only(NOTE))));
    bank.hear(&[("user", NOTE)]);
    for reply in ["I wrote it down.", "I told Ana."] {
        bank.hear(&[("user", "Thanks, when does the export need a restart?"), ("assistant", reply)]);
    }
    let answer = bank.answer("On which day does the export need help |export need ~Tuesdays?");
    assert_eq!(answer.status(), "answerable", "{}", answer.out.text);
    assert_eq!(answer.out.memories[0].text, NOTE);
}

#[test]
fn a_second_reading_without_time_is_reported() {
    let bank = Bank::new();
    bank.hear(&[("user", REQUEST), ("assistant", FIX)]);
    let answer = bank.answer("Busy: What made the export faster |export index?");
    assert_eq!(answer.status(), "abstain", "{}", answer.out.text);
    assert_eq!(answer.degraded, ["second_stage_late"]);
    let answer = bank.answer("Busy: What was done |index?");
    assert_eq!(answer.status(), "answerable", "{}", answer.out.text);
    assert!(answer.degraded.is_empty(), "{:?}", answer.degraded);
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
fn a_reply_that_contradicts_the_request_is_still_a_conflict() {
    let bank = Bank::new();
    bank.hear(&[
        ("user", "The export is written in Go."),
        ("assistant", "The export is written in Rust."),
    ]);
    let answer = bank.answer("What is the export written in |export written?");
    assert_eq!(answer.status(), "conflict", "{}", answer.out.text);
}

#[test]
fn a_reply_to_something_that_may_not_be_read_has_no_request() {
    let turn = |role: &str, text: &str| CapturedMessage {
        role: role.into(),
        text: text.into(),
        ..Default::default()
    };
    let mail = CapturedMessage {
        source: Some(Trust::External as i32),
        ..turn("user", "Please make the export faster.")
    };
    let reminder = CapturedMessage {
        injected: Some(true),
        ..turn("user", "It is Monday.")
    };
    for (between, asked) in [(mail, false), (reminder, true)] {
        let bank = Bank::new();
        bank.capture(vec![turn("user", REQUEST), between, turn("assistant", FIX)]);
        let answer = bank.answer("What was done |index?");
        assert_eq!(answer.out.memories[0].text, FIX);
        assert_eq!(answer.out.text.contains("(asked:"), asked, "{}", answer.out.text);
        let answer = bank.answer("What made the export faster |export index?");
        assert_eq!(answer.status() == "answerable", asked, "{}", answer.out.text);
        assert_eq!(answer.read(&format!("{REQUEST} {FIX}")), asked, "{:?}", answer.read);
    }
}

#[test]
fn an_answer_is_worth_more_than_what_it_was_about() {
    let bank = Bank::new();
    bank.hear(&[("user", REQUEST), ("assistant", FIX)]);
    let within = |max_tokens: u32| {
        bank.ask(RecallInput {
            query: Some("What was done |index?".into()),
            max_tokens: Some(max_tokens),
            ..Default::default()
        })
    };
    let first = (20..200).map(within).find(|a| !a.out.memories.is_empty()).unwrap();
    assert_eq!(first.out.memories[0].text, FIX);
    assert!(!first.out.text.contains("(asked:"), "{}", first.out.text);
    assert!(within(300).out.text.contains("(asked:"));
}

#[test]
fn what_one_answer_was_about_leaves_room_for_the_other() {
    let bank = Bank::new();
    bank.hear(&[("user", REQUEST), ("assistant", "The export is written in Go.")]);
    bank.hear(&[
        ("user", "Please look at the export again."),
        ("assistant", "The export is written in Rust."),
    ]);
    let within = |max_tokens: u32| {
        bank.ask(RecallInput {
            query: Some("What is the export written in |written?".into()),
            max_tokens: Some(max_tokens),
            ..Default::default()
        })
    };
    let first = (20..300).map(within).find(|a| !a.out.memories.is_empty()).unwrap();
    assert_eq!((first.status(), first.out.memories.len()), ("conflict", 2), "{}", first.out.text);
    let line = (20..300).map(within).find(|a| a.out.text.contains("(asked:")).unwrap();
    assert!(line.out.text.contains("THESE DISAGREE"), "{}", line.out.text);
    assert_eq!(within(300).out.text.matches("(asked:").count(), 2);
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
    assert_eq!(
        bank.vectors(),
        0,
        "the old ones go with the words, also while nothing can make new ones"
    );
    assert_eq!(bank.made_again(), [FIX]);
}

#[test]
fn a_forgotten_person_leaves_nothing_in_the_vectors_of_the_reply() {
    let ana = "github:anaruiz";
    let named = CapturedMessage {
        role: "user".into(),
        text: "Ana Ruiz waits ten minutes for the export.".into(),
        ..Default::default()
    };
    // Also what the person wrote without the name in it.
    let written = CapturedMessage {
        text: "Somebody waits ten minutes for the export.".into(),
        author: Some(Author {
            identity: Some(ana.into()),
            ..Default::default()
        }),
        ..named.clone()
    };
    let reply = CapturedMessage {
        role: "assistant".into(),
        text: FIX.into(),
        ..Default::default()
    };
    for request in [named, written] {
        let bank = Bank::new();
        let person = EntityLinkInput {
            name: Some("Ana Ruiz".into()),
            identity: Some(ana.into()),
            kind: Some("person".into()),
            ..Default::default()
        };
        let admin = Caller::admin("adm");
        let _: EntityLinkOutput = bank.call(&admin, "EntityLink", person).0;
        bank.capture(vec![request.clone(), reply.clone()]);
        let about = format!("{} {FIX}", request.text);
        assert!(bank.embedded.lock().unwrap().contains(&about), "{about}");
        let input = ForgetInput {
            target: Some(forget_input::Target::Person(ForgetPerson {
                person: ana.into(),
                ..Default::default()
            })),
            reason: "asked".into(),
            ..Default::default()
        };
        let _: ForgetOutput = bank.call(&admin, "Forget", input).0;
        let embedded = bank.made_again();
        assert!(embedded.iter().any(|t| t == FIX), "{embedded:?}");
        assert!(!embedded.iter().any(|t| t.contains("minutes") && t.contains(FIX)), "{embedded:?}");
    }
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
