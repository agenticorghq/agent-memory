//! A deeper verifier reads the best memories again (`Verifier::deeper`), and its verdict counts.
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_memory_core::ports::{EmbedError, QueryIntent, SecondStageChecker, SeqIds, Verifier, VerifierScores, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_second";
const ABOUT: &str = "The spare keys of the workshop: ";

type Scored<T> = std::result::Result<T, EmbedError>;

/// Each text names its two scores: "first 0.9, second 0.1". Two memories contradict each other, unless one of them is "beside" the point.
#[derive(Default)]
struct First {
    deeper: Option<Second>,
    takes: Duration,
    /// Whether the question compares two dates or gives keywords.
    intent: Option<QueryIntent>,
    /// How many texts it read each time.
    read: Mutex<Vec<usize>>,
}

/// The deeper model, and how many texts it read each time. It is busy with "second busy" and fails on "second broken".
#[derive(Default)]
struct Second {
    read: Mutex<Vec<usize>>,
}

fn named<'t>(text: &'t str, reading: &str) -> &'t str {
    let after = text.split_once(reading).map_or("", |(_, after)| after.trim());
    after.split([',', ' ']).next().unwrap_or_default()
}

fn score(support: f32) -> VerifierScores {
    VerifierScores {
        support,
        absent: 1.0 - support,
        ..Default::default()
    }
}

impl Verifier for First {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> Scored<Vec<VerifierScores>> {
        std::thread::sleep(self.takes);
        self.read.lock().unwrap().push(pairs.len());
        let one = |&(question, text): &(&str, &str)| match question.starts_with(ABOUT) {
            _ if text == QueryIntent::PAIR => VerifierScores {
                context_only: f32::from(self.intent == Some(QueryIntent::Comparison)),
                support: f32::from(self.intent == Some(QueryIntent::Label)),
                ..Default::default()
            },
            true => VerifierScores {
                contradict: if question.contains("beside") || text.contains("beside") {
                    0.0
                } else {
                    0.9
                },
                ..Default::default()
            },
            false => score(named(text, "first").parse().unwrap()),
        };
        Ok(pairs.iter().map(one).collect())
    }
    fn reads_intent(&self) -> bool {
        self.intent.is_some()
    }
    fn deeper(&self) -> Option<&dyn Verifier> {
        self.deeper.as_ref().map(|v| v as &dyn Verifier)
    }
}

impl Verifier for Second {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, _: &[(&str, &str)]) -> Scored<Vec<VerifierScores>> {
        unreachable!("a recall never waits without a limit")
    }
    fn verify_within(&self, pairs: &[(&str, &str)], _: Duration) -> Scored<Option<Vec<VerifierScores>>> {
        self.read.lock().unwrap().push(pairs.len());
        let named: Vec<&str> = pairs.iter().map(|(_, text)| named(text, "second")).collect();
        match () {
            () if named.contains(&"busy") => Ok(None),
            () if named.contains(&"broken") => Err(EmbedError("broken".into())),
            () => Ok(Some(named.iter().map(|n| score(n.parse().unwrap())).collect())),
        }
    }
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

fn call<I: Message>(engine: &Engine, caller: &Caller, method: &str, input: I, deadline_ms: Option<u32>) -> Reply {
    let meta = RequestMeta {
        agent: if method == "AgentCreate" { String::new() } else { AGENT.into() },
        deadline_ms,
        render: Some(Render::Text as i32),
        ..Default::default()
    };
    let mut request = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut request);
    prost::encoding::message::encode(2, &input, &mut request);
    let reply = engine.handle(caller, method, &request);
    assert!(reply.ok(), "{method}: {:?}", reply.raw().error);
    reply
}

/// A bank of memories and of messages that were captured, and how it is asked.
struct Bank {
    question: &'static str,
    intent: Option<QueryIntent>,
    kind: MemoryKind,
    memories: &'static [&'static str],
    messages: &'static [&'static str],
    deeper: bool,
    adapter: bool,
    /// How long the first model takes, of the 500 ms that the call has.
    first_takes: u64,
}

impl Default for Bank {
    fn default() -> Self {
        Self {
            question: "Where are the spare keys of the workshop kept?",
            intent: None,
            kind: MemoryKind::Fact,
            memories: &[],
            messages: &[],
            deeper: true,
            adapter: false,
            first_takes: 0,
        }
    }
}

#[derive(Debug)]
struct Answer {
    status: String,
    /// The memory that comes first.
    first: Option<String>,
    memories: usize,
    /// How many of them the reply names as the answer.
    answers: usize,
    messages: usize,
    /// How many texts the deeper model read each time, and the first one.
    read: Vec<usize>,
    first_read: Vec<usize>,
    degraded: Vec<String>,
}

fn ask(bank: Bank) -> Answer {
    let verifier = Arc::new(First {
        deeper: bank.deeper.then(Second::default),
        takes: Duration::from_millis(bank.first_takes),
        intent: bank.intent,
        read: Mutex::default(),
    });
    let mut config = EngineConfig::default();
    config.recall.second_stage_check = bank.adapter;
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
    call(&engine, &Caller::admin("adm"), "AgentCreate", create, None);
    let agent = Caller::agent(AGENT, "dev");
    for reading in bank.memories {
        let input = RememberInput {
            kind: Some(bank.kind as i32),
            text: format!("{ABOUT}{reading}"),
            ..Default::default()
        };
        call(&engine, &agent, "Remember", input, None);
    }
    for reading in bank.messages {
        let message = CapturedMessage {
            role: "user".into(),
            text: format!("By the way, the spare keys of the workshop: {reading}"),
            ..Default::default()
        };
        let event = CaptureEvent {
            at: Some(prost_types::Timestamp {
                seconds: 1_759_999_000,
                nanos: 0,
            }),
            event: Some(capture_event::Event::Episode(EpisodeEvent { messages: vec![message] })),
        };
        let input = CaptureInput {
            events: vec![event],
            hook: None,
        };
        call(&engine, &agent, "Capture", input, None);
    }
    let input = RecallInput {
        query: Some(bank.question.into()),
        ..Default::default()
    };
    let reply = call(&engine, &agent, "Recall", input, Some(500));
    let raw = reply.raw();
    let out = RecallOutput::decode(raw.data.unwrap_or_default().as_slice()).unwrap();
    let read = verifier.deeper.as_ref().map(|v| v.read.lock().unwrap().clone());
    let first_read = verifier.read.lock().unwrap().clone();
    Answer {
        status: out.answer_status.unwrap_or_default(),
        first: out.memories.first().and_then(|m| m.text.strip_prefix(ABOUT).map(str::to_string)),
        memories: out.memories.len(),
        answers: out
            .text
            .lines()
            .find(|l| l.starts_with("ANSWERED BY"))
            .map_or(0, |l| l.matches("m-").count()),
        messages: out.evidence.len(),
        read: read.unwrap_or_default(),
        first_read,
        degraded: raw.meta.map(|m| m.degraded).unwrap_or_default(),
    }
}

/// [`ask`] with memories alone: the status, the memory that comes first, and how many were read again each time.
fn of(memories: &'static [&'static str]) -> (String, Option<String>, Vec<usize>) {
    let a = ask(Bank {
        memories,
        ..Default::default()
    });
    assert!(a.degraded.iter().all(|d| !d.starts_with("second")), "{a:?}");
    (a.status, a.first, a.read)
}

#[test]
fn the_second_reading_replaces_the_first() {
    let (status, first, read) = of(&["first 0.9, second 0.1"]);
    assert_eq!((status.as_str(), first, read), ("abstain", None, vec![1]));
    let (status, first, _) = of(&["first 0.9, second 0.3", "first 0.4, second 0.8"]);
    assert_eq!((status.as_str(), first.as_deref()), ("answerable", Some("first 0.4, second 0.8")));
}

#[test]
fn without_a_second_model_the_first_reading_stays() {
    let a = ask(Bank {
        memories: &["first 0.9"],
        deeper: false,
        ..Default::default()
    });
    assert_eq!((a.status.as_str(), a.first.as_deref()), ("answerable", Some("first 0.9")));
    assert!(a.degraded.iter().all(|d| !d.starts_with("second")), "{a:?}");
}

#[test]
fn only_the_four_best_are_read_again_and_nothing_hopeless() {
    let (status, first, read) = of(&[
        "first 0.9, second 0.1",
        "first 0.8, second 0.1",
        "first 0.7, second 0.1",
        "first 0.6, second 0.1",
        "first 0.5, second 0.9",
    ]);
    assert_eq!((status.as_str(), first, read), ("abstain", None, vec![4]));
    let (status, first, read) = of(&["first 0.02, second 0.9"]);
    assert_eq!((status.as_str(), first.as_deref()), ("answerable", Some("first 0.02, second 0.9")));
    assert_eq!(read, vec![1]);
    let (status, first, read) = of(&["first 0.005, second 0.9"]);
    assert_eq!((status.as_str(), first, read), ("abstain", None, vec![]));
}

#[test]
fn a_doubtful_one_is_read_only_when_no_better_one_stays_an_answer() {
    let (status, first, read) = of(&["first 0.9, second 0.8", "first 0.2, second 0.9"]);
    assert_eq!((status.as_str(), first.as_deref()), ("answerable", Some("first 0.9, second 0.8")));
    assert_eq!(read, vec![1]);
    let (status, first, read) = of(&["first 0.9, second 0.1", "first 0.2, second 0.9"]);
    assert_eq!((status.as_str(), first.as_deref()), ("answerable", Some("first 0.2, second 0.9")));
    assert_eq!(read, vec![1, 1]);
}

/// In a large memory the right one is often not among the first, because many are about the same kind of fact.
#[test]
fn before_recall_says_no_it_reads_the_memories_behind_the_first() {
    const LAST: &str = "first 0.9, second 0.9, as somebody said on the phone a long time ago when the old tenant moved out";
    let (status, first, read) = of(&[
        LAST,
        "first 0.91, second 0.1",
        "first 0.92, second 0.1",
        "first 0.93, second 0.1",
        "first 0.94, second 0.1",
        "first 0.95, second 0.1",
        "first 0.96, second 0.1",
    ]);
    assert_eq!((status.as_str(), first.as_deref()), ("answerable", Some(LAST)));
    assert_eq!(read, vec![4, 1], "the best of the first six, then the rest");
    // One of the first answers, so nothing else is read.
    let (status, first, read) = of(&[
        LAST,
        "first 0.91, second 0.1",
        "first 0.92, second 0.1",
        "first 0.93, second 0.1",
        "first 0.94, second 0.1",
        "first 0.95, second 0.1",
        "first 0.96, second 0.8",
    ]);
    assert_eq!((status.as_str(), first.as_deref()), ("answerable", Some("first 0.96, second 0.8")));
    assert_eq!(read, vec![4]);
    // The first verifier alone says yes too easily for that.
    let a = ask(Bank {
        memories: &[
            "first 0.9, as somebody said on the phone a long time ago when the old tenant moved out",
            "first 0.11",
            "first 0.12",
            "first 0.13",
            "first 0.14",
            "first 0.15",
            "first 0.16",
        ],
        deeper: false,
        ..Default::default()
    });
    assert_eq!(a.status, "abstain", "{a:?}");
}

/// Behind the first six only what the deeper model read counts. A busy server says no as it did before it read on.
#[test]
fn what_is_read_on_counts_only_if_the_deeper_model_read_it() {
    // The last of seven, by its length, and what the deeper model says to it.
    let ask = |last: &'static str, first_takes| {
        let mut memories = vec![last];
        memories.extend([
            "first 0.91, second 0.1",
            "first 0.92, second 0.1",
            "first 0.93, second 0.1",
            "first 0.94, second 0.1",
            "first 0.95, second 0.1",
            "first 0.96, second 0.1",
        ]);
        ask(Bank {
            memories: memories.leak(),
            first_takes,
            ..Default::default()
        })
    };
    for (last, first_takes, read) in [
        (
            "first 0.9, second busy, as somebody said on the phone a long time ago",
            0,
            &[4, 1][..],
        ),
        (
            "first 0.9, second broken, as somebody said on the phone a long time ago",
            0,
            &[4, 1],
        ),
        // The first model takes most of the time for the first six, and the rest for the last one.
        ("first 0.9, second 0.9, as somebody said on the phone a long time ago", 238, &[4]),
    ] {
        let a = ask(last, first_takes);
        assert_eq!((a.status.as_str(), a.memories, a.read.as_slice()), ("abstain", 0, read), "{a:?}");
        assert!(
            a.degraded.iter().all(|d| !d.starts_with("second")),
            "the first six were read twice: {a:?}"
        );
    }
}

/// Reading on is left out when it can't change anything or would be cut short.
#[test]
fn nothing_is_read_on_in_vain() {
    let seven = |question, intent, first_takes| {
        ask(Bank {
            question,
            intent,
            memories: &[
                "first 0.11, second 0.1",
                "first 0.12, second 0.1",
                "first 0.13, second 0.1",
                "first 0.14, second 0.1",
                "first 0.15, second 0.1",
                "first 0.16, second 0.1",
                "first 0.17, second 0.1",
            ],
            first_takes,
            ..Default::default()
        })
    };
    let question = "Where are the spare keys of the workshop kept?";
    for (question, intent, first_takes, first_read) in [
        (question, None, 0, &[6, 1][..]),
        // Less time is left than both models need.
        (question, None, 455, &[6]),
        // Keywords of which no memory has two. That is only known when the first six and the question's kind are read.
        ("Porto keys?", Some(QueryIntent::Label), 0, &[7]),
    ] {
        let a = seven(question, intent, first_takes);
        assert_eq!(
            (a.status.as_str(), a.first_read.as_slice()),
            ("abstain", first_read),
            "{question}: {a:?}"
        );
    }
}

/// When the deeper model didn't read the first six, its first verdict on them stands and nothing else is read.
#[test]
fn nothing_is_read_on_while_the_deeper_model_is_busy() {
    let a = ask(Bank {
        memories: &[
            "first 0.9, second 0.9, as somebody said on the phone a long time ago",
            "first 0.11, second busy",
            "first 0.12, second busy",
            "first 0.13, second busy",
            "first 0.14, second busy",
            "first 0.15, second busy",
            "first 0.16, second busy",
        ],
        ..Default::default()
    });
    assert_eq!((a.status.as_str(), a.read.as_slice()), ("abstain", &[4][..]), "{a:?}");
    assert_eq!(a.degraded.iter().filter(|d| *d == "second_stage_late").count(), 1, "{a:?}");
}

/// The first model alone judges two dates together, so that is done for the first six only.
#[test]
fn dates_behind_the_first_six_are_not_compared() {
    let compared = |memories: &'static [&'static str]| {
        ask(Bank {
            question: "How many days passed between the first and the second change of the spare keys of the workshop?",
            intent: Some(QueryIntent::Comparison),
            kind: MemoryKind::Event,
            memories,
            ..Default::default()
        })
    };
    let a = compared(&["first 0.9, second 0.1", "first 0.8, second 0.1"]);
    assert_eq!((a.status.as_str(), a.memories), ("answerable", 2), "among the first six: {a:?}");
    let a = compared(&[
        "first 0.9, second 0.1, as somebody said on the phone a long time ago",
        "first 0.8, second 0.1, as somebody else said on the phone a long time ago",
        "first 0.11, second 0.1",
        "first 0.12, second 0.1",
        "first 0.13, second 0.1",
        "first 0.14, second 0.1",
        "first 0.15, second 0.1",
        "first 0.16, second 0.1",
    ]);
    assert_eq!((a.status.as_str(), a.memories), ("abstain", 0), "{a:?}");
}

/// A memory of which the deeper model is much less sure can disagree with the best one, but it is no part of the answer.
#[test]
fn a_much_weaker_memory_is_not_called_an_answer() {
    for (memories, answers) in [
        (&["first 0.9, second 0.9", "first 0.8, second 0.6, beside"], 1),
        (&["first 0.9, second 0.9", "first 0.8, second 0.7, beside"], 2),
    ] {
        let a = ask(Bank {
            memories,
            ..Default::default()
        });
        assert_eq!((a.status.as_str(), a.memories, a.answers), ("answerable", 2, answers), "{a:?}");
    }
    // Without the deeper model a memory that is so much weaker is no rival either.
    let a = ask(Bank {
        memories: &["first 0.9", "first 0.6"],
        deeper: false,
        ..Default::default()
    });
    assert_eq!((a.status.as_str(), a.answers), ("answerable", 1), "{a:?}");
}

/// The message that a fact came from says the same, but it must not take the place of a memory that says otherwise.
#[test]
fn a_message_does_not_hide_a_conflict_between_two_memories() {
    // The deeper model can be much surer of one side than of the other.
    let memories: &[&str] = &["first 0.9, second 0.9", "first 0.8, second 0.5"];
    for messages in [
        &[][..],
        &["first 0.95, second 0.9"],
        &["first 0.95, second 0.9", "first 0.93, second 0.9"],
    ] {
        let a = ask(Bank {
            memories,
            messages,
            ..Default::default()
        });
        assert_eq!((a.status.as_str(), a.memories), ("conflict", 2), "{a:?}");
        assert_eq!(a.read, vec![2], "only the memories: {a:?}");
    }
}

#[test]
fn messages_are_read_when_no_memory_stays_an_answer() {
    let a = ask(Bank {
        memories: &["first 0.9, second 0.1"],
        messages: &["first 0.8, second 0.9"],
        ..Default::default()
    });
    assert_eq!(
        (a.status.as_str(), a.messages, a.read.as_slice()),
        ("answerable", 1, &[1, 1][..]),
        "{a:?}"
    );
    let a = ask(Bank {
        memories: &["first 0.9, second 0.1"],
        messages: &["first 0.8, second 0.1"],
        ..Default::default()
    });
    assert_eq!((a.status.as_str(), a.messages), ("abstain", 0), "{a:?}");
}

/// The first verdict stays, and the reply says that nothing was read again.
#[test]
fn a_model_that_is_busy_or_broken_changes_nothing() {
    for (memories, why) in [
        (&["first 0.9, second busy"], "second_stage_late"),
        (&["first 0.9, second broken"], "second_stage_unavailable"),
    ] {
        let a = ask(Bank {
            memories,
            ..Default::default()
        });
        assert_eq!(
            (a.status.as_str(), a.memories, a.read.as_slice()),
            ("answerable", 1, &[1][..]),
            "{a:?}"
        );
        assert!(a.degraded.iter().any(|d| d == why), "{a:?}");
    }
}

#[test]
fn a_call_that_is_nearly_over_is_answered_from_the_first_reading() {
    let a = ask(Bank {
        memories: &["first 0.9, second 0.1"],
        first_takes: 480,
        ..Default::default()
    });
    assert_eq!((a.status.as_str(), a.read.as_slice()), ("answerable", &[][..]), "{a:?}");
    assert!(a.degraded.iter().any(|d| d == "second_stage_late"), "{a:?}");
}

#[test]
fn who_turns_on_the_second_stage_adapter_gets_that_alone() {
    let a = ask(Bank {
        memories: &["first 0.9, second 0.1"],
        adapter: true,
        ..Default::default()
    });
    assert_eq!(
        (a.status.as_str(), a.first.as_deref()),
        ("answerable", Some("first 0.9, second 0.1"))
    );
    assert!(a.read.is_empty(), "{a:?}");
}
