//! A stored question is no answer to the same question. The reply to it can be.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{EmbedError, QueryIntent, SeqIds, Verifier, VerifierScores, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_asked";

/// Takes every text about the gym for an answer, as the real one does with the question itself.
struct Words;

impl Verifier for Words {
    fn ready(&self) -> bool {
        true
    }
    fn reads_intent(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        let one = |&(query, text): &(&str, &str)| {
            let mut score = VerifierScores::default();
            let asks = query.contains("hen does") || query.starts_with("tell me");
            match text == QueryIntent::PAIR {
                true if asks => score.contradict = 0.9,
                true if query.contains(" at ") => score.absent = 0.9,
                true => score.support = 0.9,
                false if query.starts_with("What does the assistant") => {
                    score.support = if text.contains("don't know") { 0.4 } else { 0.01 }
                }
                false => score.support = if text.contains("gym") { 0.9 } else { 0.05 },
            }
            score
        };
        Ok(pairs.iter().map(one).collect())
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

/// The status of a recall after one exchange, and how many messages it returns.
fn ask(query: &str, said: &str, reply: Option<&str>, verifier: bool) -> (String, usize) {
    let engine = Engine::open(
        EngineConfig::default(),
        Arc::new(MemoryBackend::new()),
        Arc::new(VirtualClock::new(1_760_000_000_000)),
        Arc::new(SeqIds::new(7)),
    );
    let engine = if verifier { engine.with_verifier(Arc::new(Words)) } else { engine };
    let create = AgentCreateInput {
        agent_id: Some(AGENT.into()),
        display_name: "Asked".into(),
        ..Default::default()
    };
    call(&engine, &Caller::admin("adm"), "AgentCreate", create);
    let agent = Caller::agent(AGENT, "dev");
    let message = |role: &str, text: &str| CapturedMessage {
        role: role.into(),
        text: text.into(),
        ..Default::default()
    };
    let mut messages = vec![message("user", said)];
    messages.extend(reply.map(|text| message("assistant", text)));
    let event = CaptureEvent {
        at: Some(prost_types::Timestamp {
            seconds: 1_759_999_000,
            nanos: 0,
        }),
        event: Some(capture_event::Event::Episode(EpisodeEvent { messages })),
    };
    let input = CaptureInput {
        events: vec![event],
        hook: None,
    };
    call(&engine, &agent, "Capture", input);
    let input = RecallInput {
        query: Some(query.into()),
        ..Default::default()
    };
    let data = call(&engine, &agent, "Recall", input).raw().data.unwrap_or_default();
    let out = RecallOutput::decode(data.as_slice()).unwrap();
    (out.answer_status.unwrap_or_default(), out.evidence.len())
}

const QUESTION: &str = "When does the gym open?";

#[test]
fn a_question_without_a_reply_answers_nothing() {
    for said in [QUESTION, "when does the gym open", "tell me when the gym opens"] {
        assert_eq!(ask(QUESTION, said, None, true), ("abstain".into(), 0), "{said}");
    }
    assert_eq!(ask("gym opening hours", "gym opening hours", None, true), ("abstain".into(), 0));
}

#[test]
fn a_reply_answers_unless_it_says_that_nobody_knows() {
    for (query, said) in [
        (QUESTION, QUESTION),
        (QUESTION, "tell me when the gym opens"),
        ("gym opening hours", "gym opening hours"),
    ] {
        assert_eq!(ask(query, said, Some("At seven."), true), ("answerable".into(), 1), "{said}");
        assert_eq!(
            ask(query, said, Some("I don't know, sorry."), true),
            ("abstain".into(), 0),
            "{said}"
        );
    }
}

#[test]
fn what_tells_something_is_no_question() {
    for said in ["The gym opens at seven.", "The gym opens at seven, right?"] {
        assert_eq!(
            ask(QUESTION, said, Some("I don't know, sorry."), true),
            ("answerable".into(), 1),
            "{said}"
        );
    }
}

#[test]
fn without_a_verifier_messages_come_back_unless_they_are_the_question() {
    assert_eq!(ask("gym opening hours", "gym opening hours", Some("At seven."), false).1, 1);
    assert_eq!(ask("gym opening hours", "gym opening hours?", None, false).1, 0);
}
