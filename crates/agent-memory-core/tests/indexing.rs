//! A run of saves: the notes are indexed ahead of being compared with the others, the answers say while
//! that is still under way, and saves that never stop still let outdated facts close.
#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::{run_pending, run_round};
use agent_memory_core::ports::{EmbedError, Relation, SeqIds, Verifier, VerifierScores, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::runtime::workers::PipelinePool;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

/// What one comparison costs here: 100 notes compared one by one take over 10 s.
const COMPARISON: Duration = Duration::from_millis(100);
/// The stated time within which 100 notes are all indexed.
const WITHIN: Duration = Duration::from_secs(10);
const SAYS_INDEXING: &str = "indexing:";

#[derive(Default)]
struct Slow(AtomicUsize);

impl Verifier for Slow {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, _: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        Err(EmbedError("reads are not verified here".into()))
    }
    fn relate(&self, pairs: &[(&str, &str)]) -> std::result::Result<Option<Vec<Relation>>, EmbedError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(COMPARISON);
        let none = Relation {
            same: 0.0,
            replaces: 0.0,
            conflicts: 0.0,
        };
        Ok(Some(vec![none; pairs.len()]))
    }
}

fn call<I: Message>(engine: &Engine, caller: &Caller, method: &str, input: I) -> Reply {
    let meta = RequestMeta {
        agent: "a".into(),
        render: Some(Render::Text as i32),
        ..Default::default()
    };
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    let reply = engine.handle(caller, method, &b);
    assert!(reply.ok(), "{method}: {:?}", reply.raw().error);
    reply
}

fn text_of(reply: &Reply) -> String {
    reply.rendered.clone().unwrap_or_default()
}

fn recall(engine: &Engine, agent: &Caller, word: &str) -> (Option<String>, String) {
    let reply = call(
        engine,
        agent,
        "Recall",
        RecallInput {
            query: Some(word.into()),
            ..Default::default()
        },
    );
    let out = RecallOutput::decode(reply.raw().data.unwrap_or_default().as_slice()).expect("a recall answer");
    assert_eq!(out.text, text_of(&reply));
    if out.text.contains(SAYS_INDEXING) {
        let counted = reply.raw().meta.unwrap_or_default().tokens;
        assert_eq!(counted, agent_memory_core::text::estimate_tokens(&out.text));
    }
    (out.memories.first().map(|m| m.r#ref.clone()), out.text)
}

/// The text of an `about` answer, the same in the reply and in its data.
fn about(engine: &Engine, agent: &Caller, entity: &str) -> String {
    let reply = call(
        engine,
        agent,
        "About",
        AboutInput {
            entity: entity.into(),
            ..Default::default()
        },
    );
    let out = AboutOutput::decode(reply.raw().data.unwrap_or_default().as_slice()).expect("an about answer");
    assert_eq!(out.text, text_of(&reply));
    out.text
}

fn setup(verifier: Arc<dyn Verifier>) -> (Arc<Engine>, Arc<VirtualClock>, Caller) {
    let clock = Arc::new(VirtualClock::new(1_772_355_600_000));
    let engine = Engine::open(
        EngineConfig::default(),
        Arc::new(MemoryBackend::new()),
        clock.clone(),
        Arc::new(SeqIds::new(3)),
    )
    .with_verifier(verifier);
    call(
        &engine,
        &Caller::admin("adm"),
        "AgentCreate",
        AgentCreateInput {
            agent_id: Some("a".into()),
            display_name: "a".into(),
            ..Default::default()
        },
    );
    (Arc::new(engine), clock, Caller::agent("a", "dev_a".to_string()))
}

/// Saves a note and returns its reference.
fn remember(engine: &Engine, agent: &Caller, text: &str) -> String {
    let saved = call(
        engine,
        agent,
        "Remember",
        RememberInput {
            text: text.into(),
            ..Default::default()
        },
    );
    text_of(&saved).split_whitespace().nth(1).expect("ok m-...").to_string()
}

fn found(engine: &Engine, agent: &Caller, query: &str) -> Vec<String> {
    let reply = call(
        engine,
        agent,
        "Recall",
        RecallInput {
            query: Some(query.into()),
            ..Default::default()
        },
    );
    let out = RecallOutput::decode(reply.raw().data.unwrap_or_default().as_slice()).expect("a recall answer");
    out.memories.into_iter().map(|m| m.r#ref).collect()
}

#[test]
fn a_hundred_saves_in_a_row_are_indexed_ahead_of_the_comparisons() {
    let verifier = Arc::new(Slow::default());
    let (engine, _, agent) = setup(verifier.clone());
    let notes: Vec<(String, String)> = (0..100)
        .map(|i| {
            let word = format!("zorvex{i}q");
            let saved = call(
                &engine,
                &agent,
                "Remember",
                RememberInput {
                    text: format!("The release note about {word} belongs to the billing service"),
                    ..Default::default()
                },
            );
            let said = text_of(&saved);
            assert!(said.contains(SAYS_INDEXING), "{said:?}");
            let reference = said.split_whitespace().nth(1).expect("ok m-...").to_string();
            (word, reference)
        })
        .collect();

    let started = Instant::now();
    let pool = PipelinePool::start(engine.clone(), 1, |a, e| panic!("round of {a} failed: {e}"));
    pool.notify("a");
    while recall(&engine, &agent, &notes[99].0).1.contains(SAYS_INDEXING) {
        assert!(started.elapsed() < WITHIN, "still indexing after {WITHIN:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
    // One comparison a round while notes waited, not one for every note.
    let compared = verifier.0.load(Ordering::SeqCst);
    assert!(compared <= 20, "{compared} notes were compared while others waited to be indexed");
    for (word, reference) in &notes {
        assert_eq!(recall(&engine, &agent, word).0.as_ref(), Some(reference), "{word}");
    }
    pool.stop();
}

/// The newer of two fees replaces the older.
struct NewFee;

impl Verifier for NewFee {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, _: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        Err(EmbedError("reads are not verified here".into()))
    }
    fn relate(&self, pairs: &[(&str, &str)]) -> std::result::Result<Option<Vec<Relation>>, EmbedError> {
        let one = |(newer, older): &(&str, &str)| Relation {
            same: 0.0,
            replaces: if newer.contains("240 euros") && older.contains("315 euros") {
                0.96
            } else {
                0.0
            },
            conflicts: 0.0,
        };
        Ok(Some(pairs.iter().map(one).collect()))
    }
}

#[test]
fn about_says_that_notes_wait_until_they_are_indexed() {
    let (engine, _, agent) = setup(Arc::new(NewFee));
    remember(&engine, &agent, "The release train leaves on Fridays");
    assert!(about(&engine, &agent, "self").contains(SAYS_INDEXING));
    run_pending(&engine, &"a".into(), false).unwrap();
    assert!(!about(&engine, &agent, "self").contains(SAYS_INDEXING));
}

#[test]
fn an_answer_that_is_not_text_does_not_count_the_line() {
    let (engine, _, agent) = setup(Arc::new(NewFee));
    let meta = RequestMeta {
        agent: "a".into(),
        ..Default::default()
    };
    let input = RememberInput {
        text: "The release train leaves on Fridays".into(),
        ..Default::default()
    };
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    let saved = engine.handle(&agent, "Remember", &b).raw();
    let counted = saved.meta.unwrap_or_default();
    assert_eq!(counted.pending, 1);
    let data = RememberOutput::decode(saved.data.unwrap_or_default().as_slice()).expect("a remember answer");
    let line = format!("ok {}\n", data.written[0].r#ref);
    assert_eq!(counted.tokens, agent_memory_core::text::estimate_tokens(&line));
}

#[test]
fn the_line_stays_within_the_budget_of_a_read() {
    let (engine, _, agent) = setup(Arc::new(NewFee));
    for i in 0..8 {
        remember(&engine, &agent, &format!("The release train number {i} leaves on Fridays"));
    }
    let mut said = [false; 2];
    for max_tokens in 20..200 {
        let recall = RecallInput {
            query: Some("release train".into()),
            max_tokens: Some(max_tokens),
            ..Default::default()
        };
        let about = AboutInput {
            entity: "self".into(),
            max_tokens: Some(max_tokens),
            ..Default::default()
        };
        let replies = [call(&engine, &agent, "Recall", recall), call(&engine, &agent, "About", about)];
        for (reply, said) in replies.iter().zip(&mut said) {
            if text_of(reply).contains(SAYS_INDEXING) {
                *said = true;
                let counted = reply.raw().meta.unwrap_or_default().tokens;
                assert!(counted <= max_tokens, "{counted} of {max_tokens}: {}", text_of(reply));
            }
        }
    }
    assert_eq!(said, [true, true]);
}

#[test]
fn saves_that_never_stop_still_close_an_outdated_fact() {
    let (engine, clock, agent) = setup(Arc::new(NewFee));
    let old = remember(&engine, &agent, "The yearly parking fee is 315 euros");
    clock.advance(1_000).unwrap();
    let new = remember(&engine, &agent, "The yearly parking fee is 240 euros");
    // One new note before every round: there is always an earlier stage to run.
    for i in 0..50 {
        clock.advance(1_000).unwrap();
        // More salient and more trusted than the fees: still compared after them.
        call(
            &engine,
            &Caller::admin("adm"),
            "Remember",
            RememberInput {
                text: format!("Room vexil{i}q caught fire and everything was lost"),
                felt: Some(Emotion::Fear as i32),
                intensity: Some(1.0),
                outcome: Some(Outcome::Failure as i32),
                ..Default::default()
            },
        );
        run_round(&engine, &"a".into(), false).unwrap();
        let fees = found(&engine, &agent, "yearly parking fee euros");
        if !fees.contains(&old) {
            assert!(fees.contains(&new), "{fees:?}");
            return;
        }
    }
    panic!("the outdated fee was still current after 50 rounds of saves");
}
