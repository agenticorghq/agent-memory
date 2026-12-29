//! A deeper verifier reads the best memories again (`Verifier::read_again`), and its verdict counts.
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_memory_core::ports::{EmbedError, SecondStageChecker, SeqIds, Verifier, VerifierScores, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_second";

type Scored<T> = std::result::Result<T, EmbedError>;

/// Each memory names its two scores: "first 0.9, second 0.1". Without the second one there is no deeper model.
#[derive(Default)]
struct Twice {
    read_again: Mutex<Vec<usize>>,
}

fn support(text: &str, reading: &str) -> Option<f32> {
    let (_, after) = text.split_once(reading)?;
    after.trim().split([',', ' ']).next()?.parse().ok()
}

fn scores(pairs: &[(&str, &str)], reading: &str) -> Option<Vec<VerifierScores>> {
    let score = |&(_, text): &(&str, &str)| {
        support(text, reading).map(|support| VerifierScores {
            support,
            absent: 1.0 - support,
            ..Default::default()
        })
    };
    pairs.iter().map(score).collect()
}

impl Verifier for Twice {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> Scored<Vec<VerifierScores>> {
        Ok(scores(pairs, "first").unwrap())
    }
    fn read_again(&self, pairs: &[(&str, &str)], _max_wait: Duration) -> Scored<Option<Vec<VerifierScores>>> {
        self.read_again.lock().unwrap().push(pairs.len());
        Ok(scores(pairs, "second"))
    }
}

fn call<I: Message>(engine: &Engine, caller: &Caller, method: &str, input: I) -> Reply {
    let meta = RequestMeta {
        agent: if method == "AgentCreate" { String::new() } else { AGENT.into() },
        ..Default::default()
    };
    let mut request = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut request);
    prost::encoding::message::encode(2, &input, &mut request);
    let reply = engine.handle(caller, method, &request);
    assert!(reply.ok(), "{method}: {:?}", reply.raw().error);
    reply
}

/// The opt-in adapter over the search encoder, which agrees with everything.
struct Adapter;

impl SecondStageChecker for Adapter {
    fn ready(&self) -> bool {
        true
    }
    fn check(&self, pairs: &[(&str, &str)]) -> Scored<Vec<f32>> {
        Ok(vec![0.9; pairs.len()])
    }
}

/// The status of the answer, the memory that comes first, and how many were read again each time.
fn ask(readings: &[&str]) -> (String, Option<String>, Vec<usize>) {
    ask_with(readings, false)
}

fn ask_with(readings: &[&str], second_stage_check: bool) -> (String, Option<String>, Vec<usize>) {
    let verifier = Arc::new(Twice::default());
    let mut config = EngineConfig::default();
    config.recall.second_stage_check = second_stage_check;
    let engine = Engine::open(
        config,
        Arc::new(MemoryBackend::new()),
        Arc::new(VirtualClock::new(1_760_000_000_000)),
        Arc::new(SeqIds::new(7)),
    )
    .with_verifier(verifier.clone())
    .with_second_stage(Arc::new(Adapter));
    let create = AgentCreateInput {
        agent_id: Some(AGENT.into()),
        display_name: "Second".into(),
        ..Default::default()
    };
    call(&engine, &Caller::admin("adm"), "AgentCreate", create);
    let agent = Caller::agent(AGENT, "dev");
    for reading in readings {
        let input = RememberInput {
            kind: Some(MemoryKind::Fact as i32),
            text: format!("The spare keys of the workshop: {reading}"),
            ..Default::default()
        };
        call(&engine, &agent, "Remember", input);
    }
    let input = RecallInput {
        query: Some("Where are the spare keys of the workshop kept?".into()),
        ..Default::default()
    };
    let reply = call(&engine, &agent, "Recall", input);
    let out = RecallOutput::decode(reply.raw().data.unwrap_or_default().as_slice()).unwrap();
    let first = out.memories.first().and_then(|m| m.text.split(": ").last().map(str::to_string));
    let read_again = verifier.read_again.lock().unwrap().clone();
    (out.answer_status.unwrap_or_default(), first, read_again)
}

#[test]
fn the_second_reading_replaces_the_first() {
    let (status, first, read) = ask(&["first 0.9, second 0.1"]);
    assert_eq!((status.as_str(), first, read), ("abstain", None, vec![1]));
    let (status, first, _) = ask(&["first 0.9, second 0.3", "first 0.4, second 0.8"]);
    assert_eq!((status.as_str(), first.as_deref()), ("answerable", Some("first 0.4, second 0.8")));
}

#[test]
fn without_a_second_model_the_first_reading_stays() {
    let (status, first, _) = ask(&["first 0.9"]);
    assert_eq!((status.as_str(), first.as_deref()), ("answerable", Some("first 0.9")));
}

#[test]
fn only_the_two_best_are_read_again_and_nothing_hopeless() {
    let (status, first, read) = ask(&["first 0.9, second 0.1", "first 0.8, second 0.1", "first 0.7, second 0.9"]);
    assert_eq!((status.as_str(), first, read), ("abstain", None, vec![2]));
    let (status, first, read) = ask(&["first 0.01, second 0.9"]);
    assert_eq!((status.as_str(), first, read), ("abstain", None, vec![]));
}

#[test]
fn a_doubtful_one_is_read_only_when_no_better_one_stays_an_answer() {
    let (status, first, read) = ask(&["first 0.9, second 0.8", "first 0.2, second 0.9"]);
    assert_eq!((status.as_str(), first.as_deref()), ("answerable", Some("first 0.9, second 0.8")));
    assert_eq!(read, vec![1]);
    let (status, first, read) = ask(&["first 0.9, second 0.1", "first 0.2, second 0.9"]);
    assert_eq!((status.as_str(), first.as_deref()), ("answerable", Some("first 0.2, second 0.9")));
    assert_eq!(read, vec![1, 1]);
}

#[test]
fn who_turns_on_the_second_stage_adapter_gets_that_alone() {
    let (status, first, read) = ask_with(&["first 0.9, second 0.1"], true);
    assert_eq!((status.as_str(), first.as_deref()), ("answerable", Some("first 0.9, second 0.1")));
    assert!(read.is_empty(), "{read:?}");
}
