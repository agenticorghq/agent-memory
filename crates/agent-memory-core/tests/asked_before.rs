//! A stored question is no answer to the same question. The reply to it can be.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::Duration;

use agent_memory_core::ports::{EmbedError, QueryIntent, SeqIds, Verifier, VerifierScores, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_asked";

/// Takes every text about the gym for an answer, as the real one does with the question itself. It tells what a text is as the
/// real one does with these.
#[derive(Default)]
struct Words {
    busy: bool,
}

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
            match text == QueryIntent::PAIR {
                true if query.to_lowercase().starts_with("when does") => score.contradict = 0.9,
                true if query.contains("opens at") => score.absent = 0.9,
                true => score.support = 0.9,
                false if query.starts_with("What does the assistant") => {
                    score.support = if text.contains("don't know") { 0.4 } else { 0.01 };
                }
                false if text.contains(QUESTION) && text.contains("stored") && !text.contains("seven") => score.support = 0.1,
                false if text.contains("haiku") => score.support = 0.1,
                false if text.contains("gym") => score.support = if text.contains("calendar") { 0.7 } else { 0.9 },
                false => score.support = if text.contains("seven") { 0.05 } else { 0.005 },
            }
            score
        };
        Ok(pairs.iter().map(one).collect())
    }
    fn verify_within(&self, pairs: &[(&str, &str)], _: Duration) -> std::result::Result<Option<Vec<VerifierScores>>, EmbedError> {
        // Busy for what it is asked about the message, and free again for the rest.
        match self.busy && pairs.iter().all(|(_, text)| *text == QueryIntent::PAIR) {
            true => Ok(None),
            false => self.verify(pairs).map(Some),
        }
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

/// The status of a recall after one talk, how many messages it returns, and what `meta` says about the check.
fn recall(query: &str, talk: &[(&str, &str)], verifier: Option<Words>) -> (String, usize, Vec<String>) {
    let mut engine = Engine::open(
        EngineConfig::default(),
        Arc::new(MemoryBackend::new()),
        Arc::new(VirtualClock::new(1_760_000_000_000)),
        Arc::new(SeqIds::new(7)),
    );
    if let Some(verifier) = verifier {
        engine = engine.with_verifier(Arc::new(verifier));
    }
    let create = AgentCreateInput {
        agent_id: Some(AGENT.into()),
        display_name: "Asked".into(),
        ..Default::default()
    };
    call(&engine, &Caller::admin("adm"), "AgentCreate", create);
    let agent = Caller::agent(AGENT, "dev");
    let messages = talk.iter().map(|(role, text)| CapturedMessage {
        role: role.to_string(),
        text: text.to_string(),
        ..Default::default()
    });
    let event = CaptureEvent {
        at: Some(prost_types::Timestamp {
            seconds: 1_759_999_000,
            nanos: 0,
        }),
        event: Some(capture_event::Event::Episode(EpisodeEvent {
            messages: messages.collect(),
        })),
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
    let raw = call(&engine, &agent, "Recall", input).raw();
    let out = RecallOutput::decode(raw.data.unwrap_or_default().as_slice()).unwrap();
    let framed = |e: &EvidenceSnippet| e.framing.iter().map(|f| f.seq).collect::<Vec<_>>();
    let mut places: Vec<_> = out.evidence.iter().flat_map(|e| [vec![e.seq], framed(e)].concat()).collect();
    places.sort_unstable();
    assert!(places.windows(2).all(|two| two[0] != two[1]), "a message comes twice: {places:?}");
    let meta = raw.meta.map(|m| [m.degraded, m.warnings].concat()).unwrap_or_default();
    (out.answer_status.unwrap_or_default(), out.evidence.len(), meta)
}

/// Whether a talk with this message, and maybe this reply, answers the query.
fn answers(query: &str, said: &str, reply: Option<&str>) -> bool {
    let mut talk = vec![("user", said)];
    talk.extend(reply.map(|reply| ("assistant", reply)));
    let (status, messages, _) = recall(query, &talk, Some(Words::default()));
    match (status.as_str(), messages) {
        ("answerable", 1) => true,
        ("abstain", 0) => false,
        other => panic!("{said}: {other:?}"),
    }
}

const QUESTION: &str = "When does the gym open?";
const KEYWORDS: &str = "gym opening hours";
const UNKNOWN: Option<&str> = Some("I don't know, sorry.");

#[test]
fn a_question_without_a_reply_answers_nothing() {
    for (query, said) in [(QUESTION, QUESTION), (QUESTION, "when does the gym open"), (KEYWORDS, KEYWORDS)] {
        assert!(!answers(query, said, None), "{said}");
    }
}

#[test]
fn a_reply_answers_unless_it_says_that_nobody_knows() {
    for (query, said) in [(QUESTION, QUESTION), (QUESTION, "when does the gym open"), (KEYWORDS, KEYWORDS)] {
        assert!(answers(query, said, Some("At seven.")), "{said}");
        assert!(answers(query, said, Some("At seven, but I don't know about Sundays.")), "{said}");
        assert!(!answers(query, said, UNKNOWN), "{said}");
    }
}

#[test]
fn what_tells_something_is_no_question() {
    // The last ones look like search words, but with a word that wasn't searched for.
    for said in [
        "The gym opens at seven.",
        "The gym opens at seven, right?",
        "gym opens seven",
        "gym: seven",
    ] {
        assert!(answers(QUESTION, said, UNKNOWN), "{said}");
    }
    assert!(answers(KEYWORDS, "gym opening hours 7 to 22", UNKNOWN));
    // One of two that the query names, in the words of the query.
    assert!(answers("Does the gym open at six or seven?", "gym opens seven", UNKNOWN));
    // Too long to do nothing but ask, though it has no other words.
    let long = format!("{QUESTION} {}", "gym open ".repeat(30));
    assert!(answers(QUESTION, &long, UNKNOWN));
}

#[test]
fn everything_that_the_assistant_said_is_the_reply() {
    let talk = [
        ("user", QUESTION),
        ("assistant", "At seven."),
        ("assistant", "I don't know about Sundays."),
    ];
    let (status, messages, _) = recall(QUESTION, &talk, Some(Words::default()));
    assert_eq!((status.as_str(), messages), ("answerable", 1));
}

#[test]
fn what_the_user_tells_later_is_not_lost() {
    let mut talk = vec![
        ("user", QUESTION),
        ("assistant", UNKNOWN.unwrap()),
        ("user", "At seven, I just checked."),
    ];
    let (status, messages, _) = recall(QUESTION, &talk, Some(Words::default()));
    assert_eq!((status.as_str(), messages), ("answerable", 1));
    // Also if the reply looked like an answer. It isn't one without what the user said.
    // The search finds it, too, so it comes with its own excerpt.
    talk[1].1 = "No gym hours are stored.";
    let (status, messages, _) = recall(QUESTION, &talk, Some(Words::default()));
    assert_eq!((status.as_str(), messages), ("answerable", 2));
    let (status, messages, _) = recall(QUESTION, &talk[..2], Some(Words::default()));
    assert_eq!((status.as_str(), messages), ("abstain", 0));
    talk[1].1 = UNKNOWN.unwrap();
    // The reply had it, and what the user asked for next doesn't hide it.
    let gone_on = [("user", QUESTION), ("assistant", "At seven."), ("user", "Now write me a haiku.")];
    let (status, messages, _) = recall(QUESTION, &gone_on, Some(Words::default()));
    assert_eq!((status.as_str(), messages), ("answerable", 1));
    // The talk went on about something that the search finds, too.
    let gone_on = [
        ("user", QUESTION),
        ("assistant", "At seven."),
        ("user", "Now write me a haiku about the gym."),
        ("assistant", "A haiku: the gym at dawn."),
    ];
    let (status, messages, _) = recall(QUESTION, &gone_on, Some(Words::default()));
    assert_eq!((status.as_str(), messages), ("answerable", 3));
    // It was about something else.
    talk[2].1 = "What's on my calendar?";
    let (status, messages, _) = recall(QUESTION, &talk, Some(Words::default()));
    assert_eq!((status.as_str(), messages), ("abstain", 0));
    // For search words this is not judged.
    talk[0].1 = KEYWORDS;
    let (status, messages, _) = recall(KEYWORDS, &talk, Some(Words::default()));
    assert_eq!((status.as_str(), messages), ("answerable", 1));
    // The assistant asked, and keywords find it.
    talk = vec![("assistant", "What are the gym opening hours?"), ("user", "7 to 22.")];
    let (status, messages, _) = recall(KEYWORDS, &talk, Some(Words::default()));
    assert_eq!((status.as_str(), messages), ("answerable", 1));
}

#[test]
fn without_a_verifier_only_the_question_itself_is_left_out() {
    let found = |said: &str| recall(KEYWORDS, &[("user", said)], None).1;
    assert_eq!((found(KEYWORDS), found("gym opening hours?")), (1, 0));
}

#[test]
fn a_busy_verifier_leaves_the_answer_unchecked() {
    let said = "when does the gym open";
    let (status, _, meta) = recall(QUESTION, &[("user", said)], Some(Words { busy: true }));
    assert_eq!(status, "");
    assert!(
        meta.contains(&"verifier_late".to_string()) && meta.contains(&"answer_unchecked".to_string()),
        "{meta:?}"
    );
}
