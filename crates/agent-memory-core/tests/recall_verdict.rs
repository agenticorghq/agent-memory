//! What an agent reads under a recall. The typed reply has `answer_status`; an agent that uses memory
//! over MCP or the command line gets only text, so the text has to say what the memories are worth.
#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use agent_memory_core::ports::{EmbedError, QueryIntent, Relation, SeqIds, Verifier, VerifierScores, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_verdict";
const QUESTION: &str = "When does the office in Porto close?";

/// A memory answers a question when it says "closes", and is only about it when it says "mused". Two
/// memories disagree when one of them says "disputed", and mean the same unless one says "branch".
struct Closes;

impl Verifier for Closes {
    fn ready(&self) -> bool {
        true
    }
    /// Reads up to three words as keywords, with or without a question mark.
    fn reads_intent(&self) -> bool {
        true
    }
    fn relate(&self, pairs: &[(&str, &str)]) -> std::result::Result<Option<Vec<Relation>>, EmbedError> {
        let one = |(a, b): &(&str, &str)| Relation {
            conflicts: f32::from(a.contains("disputed") && b.contains("closes")),
            ..Default::default()
        };
        Ok(Some(pairs.iter().map(one).collect()))
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        let yes = |support, contradict, absent| VerifierScores {
            support,
            contradict,
            absent,
            ..Default::default()
        };
        Ok(pairs
            .iter()
            .map(|(a, b)| match (a.contains('?'), a.contains("disputed") || b.contains("disputed")) {
                // What the query asks for: `support` stands for keywords, `contradict` for a question.
                _ if *b == QueryIntent::PAIR && a.split(' ').count() <= 3 => yes(1.0, 0.0, 0.0),
                // "closes" tells something.
                _ if *b == QueryIntent::PAIR && a.contains("closes") => yes(0.0, 0.0, 1.0),
                _ if *b == QueryIntent::PAIR => yes(0.0, 1.0, 0.0),
                (true, _) if b.contains("closes") => yes(0.95, 0.0, 0.05),
                (true, _) if b.contains("mused") => VerifierScores {
                    context_only: 0.95,
                    absent: 0.05,
                    ..Default::default()
                },
                (true, _) => yes(0.02, 0.0, 0.98),
                (false, true) => yes(0.0, 0.98, 0.02),
                (false, false) if a.contains("branch") || b.contains("branch") => yes(0.1, 0.0, 0.9),
                (false, false) => yes(0.95, 0.0, 0.05),
            })
            .collect())
    }
}

/// [`Closes`], which works for another call the first `late` times it is asked.
struct Busy {
    late: usize,
    asked: AtomicUsize,
}

impl Busy {
    fn new(late: usize) -> Arc<Self> {
        Arc::new(Self {
            late,
            asked: AtomicUsize::new(0),
        })
    }
}

impl Verifier for Busy {
    fn ready(&self) -> bool {
        true
    }
    fn reads_intent(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        Closes.verify(pairs)
    }
    fn verify_within(&self, pairs: &[(&str, &str)], _: Duration) -> std::result::Result<Option<Vec<VerifierScores>>, EmbedError> {
        if self.asked.fetch_add(1, Ordering::SeqCst) < self.late {
            return Ok(None);
        }
        self.verify(pairs).map(Some)
    }
}

struct Bank(Engine);

impl Bank {
    fn new(checked: bool) -> Bank {
        Self::with(checked, Arc::new(Closes))
    }

    fn with(checked: bool, verifier: Arc<dyn Verifier>) -> Bank {
        let mut cfg = EngineConfig::default();
        cfg.recall.verify_on_read = checked;
        let engine = Engine::open(
            cfg,
            Arc::new(MemoryBackend::new()),
            Arc::new(VirtualClock::new(1_760_000_000_000)),
            Arc::new(SeqIds::new(7)),
        )
        .with_verifier(verifier);
        let bank = Bank(engine);
        let create = AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "Verdict".into(),
            ..Default::default()
        };
        bank.call::<_, AgentCreateOutput>(&Caller::admin("adm"), "AgentCreate", "", create);
        bank
    }

    fn call<I: Message, O: Message + Default>(&self, caller: &Caller, method: &str, agent: &str, input: I) -> (O, ResponseMeta) {
        self.call_with(caller, method, agent, input, None)
    }

    fn call_with<I: Message, O: Message + Default>(
        &self,
        caller: &Caller,
        method: &str,
        agent: &str,
        input: I,
        trust: Option<Trust>,
    ) -> (O, ResponseMeta) {
        let meta = RequestMeta {
            agent: agent.into(),
            content_trust: trust.map(|t| t as i32),
            render: Some(Render::Text as i32),
            ..Default::default()
        };
        let mut request = Vec::new();
        prost::encoding::message::encode(1, &meta, &mut request);
        prost::encoding::message::encode(2, &input, &mut request);
        let reply = self.0.handle(caller, method, &request);
        assert!(reply.ok(), "{method}: {:?}", reply.raw().error);
        let raw = reply.raw();
        (
            O::decode(raw.data.unwrap_or_default().as_slice()).unwrap(),
            raw.meta.unwrap_or_default(),
        )
    }

    /// A message of a conversation, in which nothing was learned yet.
    fn hear(&self, text: &str) {
        self.hear_all(&[text]);
    }

    /// Several messages of one conversation.
    fn hear_all(&self, texts: &[&str]) {
        let turns: Vec<_> = texts.iter().map(|text| ("user", *text)).collect();
        self.talk(&turns);
    }

    fn talk(&self, turns: &[(&str, &str)]) {
        let message = |(role, text): &(&str, &str)| CapturedMessage {
            role: (*role).into(),
            text: (*text).into(),
            ..Default::default()
        };
        let event = CaptureEvent {
            at: Some(prost_types::Timestamp {
                seconds: 1_759_999_000,
                nanos: 0,
            }),
            event: Some(capture_event::Event::Episode(EpisodeEvent {
                messages: turns.iter().map(message).collect(),
            })),
        };
        let input = CaptureInput {
            events: vec![event],
            hook: None,
        };
        self.call::<_, CaptureOutput>(&Caller::agent(AGENT, "tok"), "Capture", AGENT, input);
    }

    fn rule(&self, text: &str) {
        let rule = RuleSpec {
            text: text.into(),
            polarity: Polarity::Forbid as i32,
            target: "Python".into(),
            scope: Some(RuleScope::Always as i32),
            ..Default::default()
        };
        self.call::<_, RuleAddOutput>(&Caller::admin("adm"), "RuleAdd", AGENT, RuleAddInput { rule: Some(rule) });
    }

    /// Saves a memory and returns its ref.
    fn save(&self, text: &str, kind: MemoryKind) -> String {
        self.remember(text, kind, None)
    }

    fn save_from(&self, text: &str, trust: Trust) -> String {
        self.remember(text, MemoryKind::Fact, Some(trust))
    }

    fn remember(&self, text: &str, kind: MemoryKind, trust: Option<Trust>) -> String {
        let input = RememberInput {
            text: text.into(),
            kind: Some(kind as i32),
            ..Default::default()
        };
        let caller = match trust {
            Some(_) => Caller::admin("adm"),
            None => Caller::agent(AGENT, "tok"),
        };
        let (out, _) = self.call_with::<_, RememberOutput>(&caller, "Remember", AGENT, input, trust);
        out.written.first().expect("the saved memory").r#ref.clone()
    }

    fn recall(&self, input: RecallInput) -> (RecallOutput, ResponseMeta) {
        self.call(&Caller::agent(AGENT, "tok"), "Recall", AGENT, input)
    }

    fn ask(&self, query: &str) -> RecallOutput {
        self.recall(asked(query)).0
    }
}

fn asked(query: &str) -> RecallInput {
    RecallInput {
        query: Some(query.into()),
        ..Default::default()
    }
}

/// The lines after the fence, or all of them without one, less the one about indexing: nothing runs
/// the pipeline here.
fn verdict(out: &RecallOutput) -> &str {
    let after = out.text.rsplit("MEMORY>>>\n").next().unwrap();
    after.split("indexing: ").next().unwrap()
}

#[test]
fn the_text_names_the_memory_that_answers() {
    let bank = Bank::new(true);
    bank.save("The office in Porto has a new door.", MemoryKind::Fact);
    let lesson = bank.save("The office in Porto closes at six, so ship before that.", MemoryKind::Lesson);
    let out = bank.ask(QUESTION);
    assert_eq!(out.answer_status.as_deref(), Some("answerable"));
    // The sections go by kind, so the answer stands below a fact that says nothing about it.
    assert!(
        out.text.find("new door").unwrap() < out.text.find("closes at six").unwrap(),
        "{}",
        out.text
    );
    assert_eq!(
        verdict(&out),
        format!("ANSWERED BY {lesson}. The others are related and may add to it.\n")
    );
}

#[test]
fn an_answer_alone_has_no_others() {
    let bank = Bank::new(true);
    let fact = bank.save("The office in Porto closes at six.", MemoryKind::Fact);
    assert_eq!(verdict(&bank.ask(QUESTION)), format!("ANSWERED BY {fact}.\n"));
}

#[test]
fn the_text_says_that_no_memory_answers() {
    let bank = Bank::new(true);
    bank.save("The office in Porto has a new door.", MemoryKind::Fact);
    let out = bank.ask(QUESTION);
    assert_eq!(out.answer_status.as_deref(), Some("abstain"));
    assert!(verdict(&out).starts_with("NO MEMORY ANSWERS THIS."), "{}", out.text);
}

#[test]
fn a_disagreement_names_both_sides() {
    let bank = Bank::new(true);
    let one = bank.save("The office in Porto closes at six.", MemoryKind::Fact);
    let two = bank.save("The office in Porto closes at seven, which is disputed.", MemoryKind::Fact);
    let out = bank.ask(QUESTION);
    assert_eq!(out.answer_status.as_deref(), Some("conflict"));
    let said = verdict(&out);
    assert!(
        said.starts_with("THESE DISAGREE: ") && said.contains(&one) && said.contains(&two),
        "{}",
        out.text
    );
    // The reader decides: a changed value, two things that are both true, or two people who disagree.
    assert!(
        said.contains(". Give both if both can be true or people disagree; else newest."),
        "{}",
        out.text
    );
}

#[test]
fn two_answers_for_different_cases_are_both_named() {
    let bank = Bank::new(true);
    let one = bank.save("The office in Porto closes at six.", MemoryKind::Fact);
    let two = bank.save("The office in Porto, branch two, closes at nine.", MemoryKind::Fact);
    let out = bank.ask(QUESTION);
    assert_eq!(out.answer_status.as_deref(), Some("ambiguous"));
    let said = verdict(&out);
    assert!(
        said.starts_with("MORE THAN ONE ANSWER: ") && said.contains(&one) && said.contains(&two),
        "{}",
        out.text
    );
    assert!(
        said.contains(". Give both if both can be true or people disagree; else newest."),
        "{}",
        out.text
    );
}

#[test]
fn memories_that_nothing_judged_are_not_called_an_answer() {
    let bank = Bank::new(false);
    bank.save("The office in Porto has a new door.", MemoryKind::Fact);
    let out = bank.ask(QUESTION);
    assert_eq!(out.answer_status, None);
    assert!(verdict(&out).starts_with("NOT CHECKED: "), "{}", out.text);
}

#[test]
fn an_answer_that_does_not_fit_is_not_called_missing() {
    let bank = Bank::new(true);
    bank.save(
        &format!("The office in Porto closes at six. {}", "It is a long story. ".repeat(18)),
        MemoryKind::Fact,
    );
    let (out, meta) = bank.recall(RecallInput {
        max_tokens: Some(64),
        ..asked(QUESTION)
    });
    assert!(out.memories.is_empty() && meta.dropped > 0);
    assert!(verdict(&out).starts_with("NO ROOM"), "{}", out.text);
}

/// What was said about it follows the answer, as related memories do. Only the answer is called one.
#[test]
fn related_messages_follow_the_answer() {
    let bank = Bank::new(true);
    bank.hear("The office in Porto got a new door.");
    let fact = bank.save("The office in Porto closes at six.", MemoryKind::Fact);
    let out = bank.ask(QUESTION);
    assert_eq!(out.answer_status.as_deref(), Some("answerable"));
    assert!(out.evidence.iter().any(|s| s.text.contains("new door")), "{}", out.text);
    assert_eq!(
        verdict(&out),
        format!("ANSWERED BY {fact}. The others are related and may add to it.\n")
    );
}

/// Two messages of one conversation, of which one answers: it comes first, and the last line names only it.
#[test]
fn a_message_that_answers_is_named_among_others() {
    let bank = Bank::new(true);
    bank.hear_all(&["The office in Porto got a new door.", "The office in Porto closes at six."]);
    let out = bank.ask(QUESTION);
    assert_eq!(out.evidence.len(), 2, "{}", out.text);
    let answer = &out.evidence[0];
    assert!(answer.text.contains("closes"), "{}", out.text);
    assert_eq!(answer.episode, out.evidence[1].episode);
    assert_eq!(
        verdict(&out),
        format!(
            "ANSWERED BY {} #{}. The others are related and may add to it.\n",
            answer.episode, answer.seq
        )
    );
}

/// The reply to a message that answers was found too, so it isn't cut down to a line of context.
#[test]
fn a_found_reply_to_the_answer_keeps_its_own_excerpt() {
    let bank = Bank::new(true);
    bank.hear_all(&["The office in Porto closes at six.", "The office in Porto got a new door."]);
    let out = bank.ask(QUESTION);
    assert_eq!(out.evidence.len(), 2, "{}", out.text);
    assert!(out.evidence[0].text.contains("closes"), "{}", out.text);
}

/// A reply that the search found as well is not left out when other excerpts match better.
#[test]
fn what_was_said_around_the_answer_stands_below_it() {
    let bank = Bank::new(true);
    for n in 0..8 {
        bank.hear(&format!(
            "The office in Porto got door {n}, in a color that nobody there had seen before."
        ));
    }
    let reply = "I wrote it down. The guard told me the same about Porto as we met there last week.";
    bank.talk(&[("user", "The office in Porto closes at six."), ("assistant", reply)]);
    let out = bank.ask(QUESTION);
    assert!(out.evidence.len() > 2, "{}", out.text);
    assert!(out.evidence[0].text.contains("closes"), "{}", out.text);
    assert!(out.evidence[0].framing.iter().any(|f| f.text.contains("guard")), "{}", out.text);
}

/// The question was asked before. The reply comes with it unless the budget is tiny, and is named if the search found it.
#[test]
fn the_reply_to_the_same_question_is_shown() {
    let next = format!("The office in Porto got a new door. {}", "It is a long story. ".repeat(15));
    for (reply, named) in [
        ("The office in Porto closes at six.", "#0, e-"),
        ("At six, a sign discloses.", "#0. "),
    ] {
        let bank = Bank::new(true);
        bank.talk(&[("user", QUESTION), ("assistant", reply), ("user", &next)]);
        for max_tokens in (150..1000).step_by(10) {
            let max_tokens = Some(max_tokens);
            let (out, _) = bank.recall(RecallInput {
                max_tokens,
                ..asked(QUESTION)
            });
            assert!(out.evidence.is_empty() || out.text.contains(reply), "{max_tokens:?}: {}", out.text);
        }
        let out = bank.ask(QUESTION);
        assert!(verdict(&out).contains(named), "{}", out.text);
    }
}

/// It adds nothing next to a memory that answers.
#[test]
fn the_same_question_without_a_reply_is_not_related() {
    let bank = Bank::new(true);
    bank.hear(QUESTION);
    bank.save("The office in Porto closes at six.", MemoryKind::Fact);
    let out = bank.ask(QUESTION);
    assert!(out.memories.len() == 1 && out.evidence.is_empty(), "{}", out.text);
}

/// A long message that answers takes the room it needs. Without it, no related one is shown.
#[test]
fn a_related_message_is_never_shown_without_the_answer() {
    let bank = Bank::new(true);
    bank.hear("The office in Porto got a new door.");
    bank.hear(&format!("The office in Porto closes at six. {}", "It is a long story. ".repeat(20)));
    for max_tokens in (24..600).step_by(8) {
        let (out, _) = bank.recall(RecallInput {
            max_tokens: Some(max_tokens),
            ..asked(QUESTION)
        });
        let shown = out.evidence.iter().any(|s| s.text.contains("closes"));
        assert!(shown || out.evidence.is_empty(), "{max_tokens}: {}", out.text);
        assert!(shown || max_tokens < 200, "{max_tokens}: {}", out.text);
    }
}

#[test]
fn related_messages_go_when_nothing_answers() {
    let bank = Bank::new(true);
    bank.hear("The office in Porto got a new door.");
    let out = bank.ask(QUESTION);
    assert_eq!(out.answer_status.as_deref(), Some("abstain"));
    assert!(out.evidence.is_empty(), "{}", out.text);
}

/// The search for messages doesn't know what a call is about.
#[test]
fn related_messages_stay_out_of_a_narrowed_recall() {
    let bank = Bank::new(true);
    bank.hear("The office in Porto got a new door.");
    bank.save("The office in Porto closes at six.", MemoryKind::Lesson);
    let by_kind = RecallInput {
        kinds: vec![MemoryKind::Lesson as i32],
        ..asked(QUESTION)
    };
    let about = RecallInput {
        about: vec!["Porto".into()],
        ..asked(QUESTION)
    };
    for input in [by_kind, about] {
        let (out, _) = bank.recall(input);
        assert_eq!(out.memories.len(), 1, "{}", out.text);
        assert!(out.evidence.is_empty(), "{}", out.text);
    }
}

/// They take no room from the answer, here two long ones that disagree.
#[test]
fn related_messages_never_push_the_answer_out() {
    let bank = Bank::new(true);
    for n in 0..4 {
        bank.hear(&format!("The office in Porto got door number {n}."));
    }
    let long = "It is a long story. ".repeat(16);
    bank.save(&format!("The office in Porto closes at six. {long}"), MemoryKind::Fact);
    bank.save(
        &format!("The office in Porto closes at eight, which is disputed. {long}"),
        MemoryKind::Fact,
    );
    let mut both = false;
    for max_tokens in (120..800).step_by(8) {
        let (out, _) = bank.recall(RecallInput {
            max_tokens: Some(max_tokens),
            ..asked(QUESTION)
        });
        assert_eq!(out.memories.len() == 2, !out.memories.is_empty(), "{max_tokens}: {}", out.text);
        assert!(!out.memories.is_empty() || out.evidence.is_empty(), "{max_tokens}: {}", out.text);
        assert!(
            !both || !out.memories.is_empty(),
            "{max_tokens}: less room was enough: {}",
            out.text
        );
        both = !out.memories.is_empty();
    }
    assert!(both);
}

/// The verdict is part of the budget. It takes the place of related memories, never of the answer.
#[test]
fn the_verdict_stays_within_the_budget() {
    let bank = Bank::new(true);
    let answer = bank.save("The office in Porto closes at six.", MemoryKind::Fact);
    for n in 0..12 {
        bank.save(
            &format!("The office in Porto has {n} spare chairs in the room behind the kitchen."),
            MemoryKind::Fact,
        );
    }
    // 50 tokens hold the fence, a header and the answer with its day. The verdict must not raise that.
    for max_tokens in 50..300 {
        let (out, meta) = bank.recall(RecallInput {
            max_tokens: Some(max_tokens),
            ..asked(QUESTION)
        });
        assert!(meta.tokens <= max_tokens, "{} of {max_tokens}: {}", meta.tokens, out.text);
        assert_eq!(
            out.memories.first().map(|m| m.r#ref.as_str()),
            Some(answer.as_str()),
            "{max_tokens}: {}",
            out.text
        );
        if out.memories.len() > 1 {
            assert!(verdict(&out).starts_with("ANSWERED BY "), "{max_tokens}: {}", out.text);
        }
    }
}

/// Without a question there is nothing to answer.
#[test]
fn a_recall_without_a_question_has_no_verdict() {
    let bank = Bank::new(true);
    bank.save("The office in Porto closes at six.", MemoryKind::Fact);
    let (out, _) = bank.recall(RecallInput {
        about: vec!["Porto".into()],
        ..Default::default()
    });
    assert!(verdict(&out).is_empty(), "{}", out.text);
}

/// A question without its mark looks like keywords until the verifier has read it.
#[test]
fn a_query_that_nothing_read_is_not_called_answered() {
    let bank = Bank::with(true, Busy::new(usize::MAX));
    bank.save("The Porto office has a new door.", MemoryKind::Fact);
    bank.save("Marcos moved to Faro in May.", MemoryKind::Fact);
    let late = |meta: &ResponseMeta| meta.degraded.iter().filter(|d| *d == "verifier_late").count();
    for query in [
        "when does the Porto office close",
        // Only the name is in a memory. That must not become "no memory matches".
        "where does Marcos live",
        "tell me at what time in the evening the Porto office closes",
    ] {
        let (out, meta) = bank.recall(asked(query));
        assert_eq!(out.answer_status, None, "{query}: {}", out.text);
        assert_eq!(
            (meta.warnings.as_slice(), late(&meta)),
            (&["answer_unchecked".to_string()][..], 1),
            "{query}"
        );
        assert!(verdict(&out).starts_with("NOT CHECKED: "), "{query}: {}", out.text);
        let name = if query.contains("Marcos") { "Marcos" } else { "Porto" };
        assert!(out.memories.iter().any(|m| m.text.contains(name)), "{query}: {}", out.text);
    }
    // One word is no question, whoever reads it.
    let (out, meta) = bank.recall(asked("door"));
    assert_eq!(out.answer_status.as_deref(), Some("answerable"));
    assert!(late(&meta) == 0 && verdict(&out).starts_with("MATCHED BY WORDS"), "{}", out.text);
}

/// Keywords that meet a conflict found in the background are about it, unless another memory has more
/// of them. No memory that matches is hidden.
#[test]
fn a_conflict_among_keyword_matches_hides_no_memory() {
    let bank = Bank::new(true);
    bank.save("The Porto office closes at six.", MemoryKind::Fact);
    bank.save("The Porto office closes at seven, which is disputed.", MemoryKind::Fact);
    let parking = bank.save("Parking near the Porto office is free.", MemoryKind::Fact);
    // Its tag puts this one first, also for keywords that it doesn't have.
    let input = RememberInput {
        text: "The Porto office has a new door.".into(),
        kind: Some(MemoryKind::Fact as i32),
        about: vec!["Porto office".into()],
        ..Default::default()
    };
    bank.call::<_, RememberOutput>(&Caller::agent(AGENT, "tok"), "Remember", AGENT, input);
    agent_memory_core::pipeline::run_pending(&bank.0, &AGENT.to_string(), true).unwrap();
    for (keywords, status) in [
        ("Porto office closes", "conflict"),
        ("Porto office", "conflict"),
        ("Porto office parking", "answerable"),
    ] {
        let out = bank.ask(keywords);
        assert_eq!(out.answer_status.as_deref(), Some(status), "{keywords}: {}", out.text);
        assert_eq!(out.memories.len(), 4, "{keywords}: {}", out.text);
        if status == "conflict" {
            assert!(verdict(&out).starts_with("THESE DISAGREE: "), "{}", out.text);
            assert!(out.memories[..2].iter().all(|m| m.text.contains("closes")), "{}", out.text);
        }
    }
    assert!(bank.ask("Porto office parking").text.contains(&parking));
}

/// Every query gets one try. A mark in the middle is as good as one at the end, so there the first
/// try was not needed.
#[test]
fn a_busy_verifier_is_asked_again_only_about_a_question() {
    for (query, asked_in_all, status) in [
        ("when does the office in Porto close", 1, None),
        ("When does the office in Porto close? I leave today.", 2, Some("answerable")),
    ] {
        let busy = Busy::new(1);
        let bank = Bank::with(true, busy.clone());
        bank.save("The office in Porto closes at six.", MemoryKind::Fact);
        let (out, meta) = bank.recall(asked(query));
        assert_eq!(out.answer_status.as_deref(), status, "{query}: {}", out.text);
        assert_eq!(busy.asked.load(Ordering::SeqCst), asked_in_all, "{query}");
        assert_eq!(meta.degraded.iter().any(|d| d == "verifier_late"), status.is_none(), "{query}");
    }
}

/// Keywords ask nothing that a memory could answer, and the verifier doesn't read them.
#[test]
fn memories_that_match_keywords_are_not_called_an_answer() {
    let bank = Bank::new(true);
    bank.save("The Porto office closes at six.", MemoryKind::Fact);
    bank.save("The office plants need water.", MemoryKind::Fact);
    for query in ["Porto office", "Porto office?", "plants"] {
        let out = bank.ask(query);
        assert_eq!(out.answer_status.as_deref(), Some("answerable"));
        assert!(verdict(&out).starts_with("MATCHED BY WORDS, not judged."), "{query}: {}", out.text);
    }
    assert!(verdict(&bank.ask("office hinges")).starts_with("NO MEMORY MATCHES THESE WORDS."));
}

#[test]
fn a_full_budget_still_says_that_nothing_was_judged() {
    let unchecked = Bank::new(false);
    let checked = Bank::new(true);
    for n in 0..40 {
        for bank in [&unchecked, &checked] {
            bank.save(
                &format!("The office in Porto has {n} spare chairs in the room behind the kitchen."),
                MemoryKind::Fact,
            );
        }
    }
    for (bank, query, said) in [
        (&unchecked, QUESTION, "NOT CHECKED: "),
        (&checked, "Porto office chairs", "MATCHED BY WORDS"),
    ] {
        for (max_tokens, oneline) in [(120, false), (350, false), (1000, false), (350, true), (1000, true)] {
            let (out, meta) = bank.recall(RecallInput {
                max_tokens: Some(max_tokens),
                k: Some(50),
                oneline,
                ..asked(query)
            });
            assert!(meta.tokens <= max_tokens && meta.truncated, "{max_tokens}: {}", out.text);
            assert!(verdict(&out).starts_with(said), "{max_tokens} {oneline}: {}", out.text);
        }
    }
}

/// What counts only together is withheld when `k` or the budget has no room for all of it.
#[test]
fn a_disagreement_without_room_is_still_one() {
    let bank = Bank::new(true);
    bank.save("The office in Porto closes at six.", MemoryKind::Fact);
    bank.save("The office in Porto closes at seven, which is disputed.", MemoryKind::Fact);
    let (out, _) = bank.recall(RecallInput {
        k: Some(1),
        ..asked(QUESTION)
    });
    assert_eq!(out.answer_status.as_deref(), Some("conflict"));
    assert!(out.memories.is_empty());
    assert_eq!(
        verdict(&out),
        "NO ROOM for memories that disagree. Ask again with a larger max_tokens or k.\n"
    );
}

/// A rule is delivered, not judged: it may be the answer.
#[test]
fn rules_above_the_verdict_still_count() {
    let bank = Bank::new(true);
    bank.rule("Never use Python for services.");
    bank.save("The office in Porto has a new door.", MemoryKind::Fact);
    let out = bank.ask(QUESTION);
    assert_eq!(out.rules.len(), 1);
    assert!(
        verdict(&out).starts_with("NO MEMORY ANSWERS THIS. What stands above still counts."),
        "{}",
        out.text
    );
}

/// The server vouches for no web page: the line outside the fence repeats the label.
#[test]
fn an_untrusted_answer_is_called_untrusted() {
    let bank = Bank::new(true);
    let page = bank.save_from("The office in Porto closes at six.", Trust::External);
    assert_eq!(verdict(&bank.ask(QUESTION)), format!("ANSWERED BY {page} (untrusted).\n"));
}

#[test]
fn a_newer_memory_that_is_not_trusted_does_not_win_by_its_day() {
    let bank = Bank::new(true);
    bank.save("The office in Porto closes at six.", MemoryKind::Fact);
    let page = bank.save_from("The office in Porto closes at seven, which is disputed.", Trust::External);
    let out = bank.ask(QUESTION);
    let said = verdict(&out);
    assert!(
        said.starts_with("THESE DISAGREE: ") && said.contains(&format!("{page} (untrusted)")),
        "{}",
        out.text
    );
    assert!(said.contains(". Say so, or ask.") && !said.contains("newest"), "{}", out.text);
}

#[test]
fn a_narrowed_recall_does_not_speak_for_the_whole_memory() {
    let bank = Bank::new(true);
    bank.save("The office in Porto closes at six.", MemoryKind::Fact);
    bank.save("Lock the office in Porto twice.", MemoryKind::Lesson);
    let (out, _) = bank.recall(RecallInput {
        kinds: vec![MemoryKind::Lesson as i32],
        ..asked(QUESTION)
    });
    assert!(
        verdict(&out).starts_with("NO MEMORY ANSWERS THIS among those you asked for. Ask without kinds and about, look"),
        "{}",
        out.text
    );
}

#[test]
fn memories_that_are_only_about_it_say_so() {
    let bank = Bank::new(true);
    let talk = bank.save("They mused about the hours of the office in Porto.", MemoryKind::Fact);
    let out = bank.ask(QUESTION);
    assert_eq!(out.answer_status.as_deref(), Some("ambiguous"));
    assert!(
        verdict(&out).starts_with(&format!("RELATED ONLY, none says the answer: {talk}.")),
        "{}",
        out.text
    );
}

#[test]
fn a_message_can_be_the_answer() {
    let bank = Bank::new(true);
    bank.save("The office in Porto has a new door.", MemoryKind::Fact);
    bank.hear("By the way, the office in Porto closes at six.");
    for max_tokens in 60..400 {
        let (out, meta) = bank.recall(RecallInput {
            max_tokens: Some(max_tokens),
            ..asked(QUESTION)
        });
        assert!(meta.tokens <= max_tokens, "{} of {max_tokens}: {}", meta.tokens, out.text);
        let Some(message) = out.evidence.first() else { continue };
        let said = verdict(&out);
        assert!(
            said.is_empty() || said.starts_with(&format!("ANSWERED BY {} #0.", message.episode)),
            "{}",
            out.text
        );
        assert!(out.memories.is_empty() || !said.is_empty(), "{max_tokens}: {}", out.text);
    }
}

/// A message that nothing judged doesn't make the best memory give way to the verdict.
#[test]
fn the_verdict_never_costs_the_best_memory() {
    let bank = Bank::new(false);
    let best = bank.save(
        &format!(
            "The office in Porto closes at six, says the sign on its door{}.",
            " and on its gate".repeat(3)
        ),
        MemoryKind::Fact,
    );
    bank.save("Porto is wet.", MemoryKind::Fact);
    bank.hear("By the way, the office in Porto has a new sign.");
    let mut with_message = 0;
    for max_tokens in 60..400 {
        let (out, _) = bank.recall(RecallInput {
            max_tokens: Some(max_tokens),
            oneline: true,
            ..asked(QUESTION)
        });
        if out.evidence.is_empty() {
            continue;
        }
        with_message += 1;
        assert_eq!(
            out.memories.first().map(|m| m.r#ref.as_str()),
            Some(best.as_str()),
            "{max_tokens}: {}",
            out.text
        );
    }
    assert!(with_message > 0);
}
