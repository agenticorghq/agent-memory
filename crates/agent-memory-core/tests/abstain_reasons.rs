//! Every reason that Recall can give for an empty answer (`read::recall::abstain`), each from the
//! situation it names. The reason stays off the wire, and what a person who was forgotten leaves does, too.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{
    EmbedError, Embedder, EmbedderState, EmbeddingSpaceSpec, Purpose, QueryIntent, SeqIds, Verifier, VerifierScores, VirtualClock,
};
use agent_memory_core::proto::v1::*;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_abstain";

/// Every text is near every other, so the vector generator always brings candidates.
struct OneVector(EmbeddingSpaceSpec);

impl Embedder for OneVector {
    fn space(&self) -> &EmbeddingSpaceSpec {
        &self.0
    }
    fn max_batch(&self) -> usize {
        32
    }
    fn state(&self) -> EmbedderState {
        EmbedderState::Ready
    }
    fn embed(&self, _purpose: Purpose, texts: &[&str]) -> std::result::Result<Vec<Vec<f32>>, EmbedError> {
        Ok(texts.iter().map(|_| vec![1.0, 0.0, 0.0, 0.0]).collect())
    }
}

/// Only a text that says so answers, and two words are known to open a question.
struct SaysSo;

impl Verifier for SaysSo {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        let only = |kind: fn(&mut VerifierScores) -> &mut f32| {
            let mut scores = VerifierScores::default();
            *kind(&mut scores) = 1.0;
            scores
        };
        let score = |&(query, text): &(&str, &str)| match query.split(' ').next() {
            _ if text.contains("the answer") => only(|s| &mut s.support),
            _ if text != QueryIntent::PAIR => only(|s| &mut s.absent),
            Some("dónde" | "¿Dónde" | "where" | "Where") => only(|s| &mut s.contradict),
            _ => only(|s| &mut s.support),
        };
        Ok(pairs.iter().map(score).collect())
    }
    fn reads_intent(&self) -> bool {
        true
    }
}

struct Bank {
    engine: Engine,
    agent: Caller,
}

fn call<I: Message>(engine: &Engine, caller: &Caller, method: &str, input: I) -> Reply {
    let meta = RequestMeta {
        agent: if method == "AgentCreate" { String::new() } else { AGENT.into() },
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

impl Bank {
    fn new(memories: &[(&str, &[&str])]) -> Bank {
        let engine = Engine::open(
            EngineConfig::default(),
            Arc::new(MemoryBackend::new()),
            Arc::new(VirtualClock::new(1_760_000_000_000)),
            Arc::new(SeqIds::new(11)),
        )
        .with_embedder(Arc::new(OneVector(EmbeddingSpaceSpec {
            model: "one-vector".into(),
            weights_hash: "0011223344556677".into(),
            dims: 4,
            pooling: "mean".into(),
            query_prefix: String::new(),
            doc_prefix: String::new(),
            max_tokens: 128,
            code_center: vec![0.0; 4],
        })))
        .with_verifier(Arc::new(SaysSo));
        let create = AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "Abstain".into(),
            ..Default::default()
        };
        call(&engine, &Caller::admin("adm"), "AgentCreate", create);
        let bank = Bank {
            engine,
            agent: Caller::agent(AGENT, "dev"),
        };
        for (text, about) in memories {
            let input = RememberInput {
                kind: Some(MemoryKind::Fact as i32),
                text: text.to_string(),
                about: about.iter().map(|a| a.to_string()).collect(),
                ..Default::default()
            };
            call(&bank.engine, &bank.agent, "Remember", input);
        }
        agent_memory_core::pipeline::run_pending(&bank.engine, &AGENT.to_string(), true).unwrap();
        bank
    }

    fn recall(&self, input: RecallInput) -> (String, Option<&'static str>) {
        let reply = call(&self.engine, &self.agent, "Recall", input);
        let out = RecallOutput::decode(reply.raw().data.unwrap_or_default().as_slice()).unwrap();
        if let Some(reason) = reply.abstain_reason {
            let wire = String::from_utf8_lossy(&reply.response).into_owned();
            assert!(!wire.contains(reason), "{reason} is on the wire");
        }
        (out.answer_status.unwrap_or_default(), reply.abstain_reason)
    }

    fn ask(&self, query: &str, about: &[&str]) -> (String, Option<&'static str>) {
        self.recall(RecallInput {
            query: Some(query.into()),
            about: about.iter().map(|a| a.to_string()).collect(),
            ..Default::default()
        })
    }

    /// The text of a recall of `k` memories.
    fn text(&self, query: &str, k: Option<u32>) -> String {
        let query = Some(query.into());
        self.output(RecallInput {
            query,
            k,
            ..Default::default()
        })
        .text
    }

    fn output(&self, input: RecallInput) -> RecallOutput {
        let reply = call(&self.engine, &self.agent, "Recall", input);
        RecallOutput::decode(reply.raw().data.unwrap_or_default().as_slice()).unwrap()
    }
}

fn abstained(reason: &'static str) -> (String, Option<&'static str>) {
    ("abstain".into(), Some(reason))
}

#[test]
fn an_empty_query_and_an_empty_bank() {
    let bank = Bank::new(&[]);
    assert_eq!(bank.ask("", &["Ana"]), abstained("empty_query"));
    assert_eq!(bank.ask("Where are the spare keys kept?", &[]), abstained("no_candidates"));
}

#[test]
fn a_label_that_no_memory_has_and_a_question_that_none_answers() {
    let bank = Bank::new(&[("The spare keys are in the blue tin.", &[])]);
    assert_eq!(bank.ask("kingfisher", &[]), abstained("label_lexical_miss"));
    assert_eq!(bank.ask("Where are the spare keys kept?", &[]), abstained("verifier_abstain"));
}

/// The check may be wrong, and most agents read more only when they are told how. Where no
/// check read anything, nobody is sent there.
#[test]
fn the_text_says_how_to_read_what_is_closest() {
    let question = "Where are the spare keys kept?";
    let bank = Bank::new(&[("The spare keys are in the blue tin.", &[])]);
    let text = bank.text(question, None);
    assert!(
        text.contains("NO MEMORY ANSWERS THIS. Ask once more in other words, with `k: 60, max_tokens: 3000`"),
        "{text}"
    );
    assert!(!text.contains("blue tin"), "{text}");
    let text = bank.text(question, Some(60));
    assert!(text.contains("blue tin") && text.contains("NOT CHECKED"), "{text}");

    let empty = Bank::new(&[]);
    for k in [None, Some(60)] {
        let text = empty.text(question, k);
        assert!(text.contains("NO MEMORY ANSWERS THIS. Ask in other words"), "{text}");
    }
}

/// What was found counts more than how to go on.
#[test]
fn where_the_long_advice_has_no_room_the_short_one_stands() {
    let bank = Bank::new(&[("The spare keys are in the blue tin.", &[])]);
    let advice = |max_tokens| {
        let query = Some("Where are the spare keys kept?".into());
        let text = bank
            .output(RecallInput {
                query,
                max_tokens: Some(max_tokens),
                ..Default::default()
            })
            .text;
        match () {
            _ if text.contains("NO MEMORY ANSWERS THIS. Ask once more in other words") => "long",
            _ if text.contains("NO MEMORY ANSWERS THIS. Ask in other words") => "short",
            _ => "none",
        }
    };
    let mut said: Vec<_> = (1..=100).map(advice).collect();
    said.dedup();
    assert_eq!(said, ["none", "short", "long"]);
}

/// A recall of what was known earlier is checked at any size, so a larger one brings nothing.
#[test]
fn an_earlier_revision_gets_the_short_advice() {
    let bank = Bank::new(&[("The spare keys are in the blue tin.", &[])]);
    let input = RecallInput {
        query: Some("Where are the spare keys kept?".into()),
        ..Default::default()
    };
    let known_at_revision = bank.output(input.clone()).knowledge_revision;
    assert!(known_at_revision.is_some());
    for k in [None, Some(60)] {
        let out = bank.output(RecallInput {
            known_at_revision,
            k,
            ..input.clone()
        });
        assert!(out.text.contains("NO MEMORY ANSWERS THIS. Ask in other words"), "{}", out.text);
    }
}

#[test]
fn a_question_without_a_mark_is_checked_in_any_language() {
    let bank = Bank::new(&[("Las llaves de repuesto están en la lata azul.", &[])]);
    for question in ["dónde se guardan las llaves de repuesto", "where are las llaves de repuesto"] {
        assert_eq!(bank.ask(question, &[]), abstained("verifier_abstain"), "{question}");
    }
    // The same words as a label name something that memory has, with or without a mark.
    for label in ["llaves de repuesto", "llaves de repuesto?"] {
        assert_eq!(bank.ask(label, &[]), ("answerable".into(), None), "{label}");
    }
}

#[test]
fn memories_that_are_all_about_someone_else() {
    let bank = Bank::new(&[("Ana drinks green tea.", &["Ana"]), ("Bo drinks black coffee.", &["Bo"])]);
    // Of events there is only one, and it is not about Ana.
    let input = RememberInput {
        kind: Some(MemoryKind::Event as i32),
        text: "Bo moved to Lisbon.".into(),
        about: vec!["Bo".into()],
        ..Default::default()
    };
    call(&bank.engine, &bank.agent, "Remember", input);
    agent_memory_core::pipeline::run_pending(&bank.engine, &AGENT.to_string(), true).unwrap();
    let got = bank.recall(RecallInput {
        query: Some("Where did she move?".into()),
        about: vec!["Ana".into()],
        kinds: vec![MemoryKind::Event as i32],
        ..Default::default()
    });
    assert_eq!(got, abstained("entity_scoped_empty"));
}

#[test]
fn only_a_forgotten_person_matches() {
    let bank = Bank::new(&[("Elena Vance keeps the vault code.", &["Elena Vance"])]);
    let forget = ForgetInput {
        reason: "privacy request".into(),
        purge: false,
        target: Some(forget_input::Target::Person(ForgetPerson {
            person: "Elena Vance".into(),
            agents: vec![],
            all_agents: false,
        })),
    };
    call(&bank.engine, &Caller::admin("adm"), "Forget", forget);
    assert_eq!(bank.ask("Who keeps the vault code?", &[]), abstained("privacy_filtered"));
    // The text doesn't hint that there is something.
    let text = bank.text("Who keeps the vault code?", None);
    assert!(text.contains("NO MEMORY ANSWERS THIS. Ask in other words"), "{text}");
}

/// Whoever asks can't tell a person who was forgotten from one whom nobody ever mentioned.
#[test]
fn a_forgotten_person_reads_like_one_never_known() {
    let known: &[(&str, &[&str])] = &[
        ("The spare keys are in the blue tin.", &[]),
        ("Bo drinks black coffee.", &["Bo"]),
        ("The alarm code of the office changes every May.", &[]),
    ];
    let elena: &[(&str, &[&str])] = &[
        ("Elena Vance keeps the vault code.", &["Elena Vance"]),
        ("Elena Vance is allergic to walnuts.", &["Elena Vance"]),
    ];
    let never = Bank::new(known);
    let refs = |bank: &Bank| {
        let query = Some("Elena Vance".into());
        let out = bank.output(RecallInput {
            query,
            k: Some(60),
            ..Default::default()
        });
        let elena = out.memories.into_iter().filter(|m| m.text.contains("Elena"));
        elena.map(|m| m.r#ref).collect::<Vec<_>>()
    };
    let person = |_: &Bank| {
        forget_input::Target::Person(ForgetPerson {
            person: "Elena Vance".into(),
            agents: vec![],
            all_agents: false,
        })
    };
    let memories = |bank: &Bank| forget_input::Target::Refs(RefList { refs: refs(bank) });
    let ways: [(&str, &dyn Fn(&Bank) -> forget_input::Target, bool, bool); 5] = [
        ("a person, just now", &person, false, false),
        ("a person", &person, false, true),
        ("a person, for good", &person, true, true),
        ("memories", &memories, false, true),
        ("memories, for good", &memories, true, true),
    ];
    for (way, target, purge, settled) in ways {
        let bank = Bank::new(&[known, elena].concat());
        assert_eq!(refs(&bank).len(), 2);
        let input = ForgetInput {
            reason: "privacy request".into(),
            purge,
            target: Some(target(&bank)),
            ..Default::default()
        };
        call(&bank.engine, &Caller::admin("adm"), "Forget", input);
        while settled && agent_memory_core::pipeline::run_pending(&bank.engine, &AGENT.to_string(), true).unwrap() > 0 {}
        for query in [
            "Who keeps the vault code?",
            "What is Elena Vance allergic to?",
            "Where are the walnuts and the keys?",
            "What does Bo drink with Elena?",
            "Elena Vance",
            "walnuts",
            "vault code",
            "person",
        ] {
            let today = || Some(agent_memory_core::proto::time::ms_timestamp(1_760_000_000_000));
            for (k, as_of) in [(None, None), (Some(60), None), (None, today())] {
                let ask = |bank: &Bank| {
                    let query = Some(query.into());
                    let out = bank.output(RecallInput {
                        query,
                        k,
                        as_of,
                        ..Default::default()
                    });
                    (out.unmatched_terms, out.answer_status, out.text)
                };
                assert_eq!(ask(&bank), ask(&never), "{way}: {query} {k:?} {as_of:?}");
            }
        }
    }
}

#[test]
fn memories_that_the_call_left_out() {
    let bank = Bank::new(&[("The spare keys are in the blue tin.", &[])]);
    assert_eq!(bank.ask("spare keys", &[]), ("answerable".into(), None));
    let got = bank.recall(RecallInput {
        query: Some("spare keys".into()),
        max_tokens: Some(1),
        ..Default::default()
    });
    assert_eq!(got, abstained("not_delivered"));
}

#[test]
fn a_large_recall_gets_every_candidate() {
    let teas: Vec<String> = (1..=30).map(|n| format!("Ana bought tea number {n} at the market.")).collect();
    let mut memories: Vec<(&str, &[&str])> = teas.iter().map(|t| (t.as_str(), &["Ana"][..])).collect();
    memories.push(("Bo bought coffee at the market.", &["Bo"]));
    let bank = Bank::new(&memories);
    let found = |k: u32, about: &[&str]| {
        let input = RecallInput {
            query: Some("Where did Ana buy each tea at the market?".into()),
            about: about.iter().map(|a| a.to_string()).collect(),
            k: Some(k),
            max_tokens: Some(8_000),
            ..Default::default()
        };
        let reply = call(&bank.engine, &bank.agent, "Recall", input);
        let out = RecallOutput::decode(reply.raw().data.unwrap_or_default().as_slice()).unwrap();
        out.memories.len()
    };
    // The verifier supports nothing. A small recall abstains, a large one leaves the reading to the
    // caller, also of memories about someone else, unless the caller asked about Ana by name.
    assert_eq!(found(50, &[]), 0);
    assert_eq!(found(51, &[]), 31);
    assert_eq!(found(51, &["Ana"]), 30);
    assert_eq!(found(51, &["Bo"]), 1);
}

#[test]
fn an_answer_comes_first_and_related_memories_follow() {
    let mut teas: Vec<String> = (1..=30).map(|n| format!("Ana bought tea number {n} at the market.")).collect();
    teas[0] = "Ana bought each tea at the market.".into();
    let answer = format!(
        "Ana bought each tea at the market, the answer{}.",
        " and a long story about it".repeat(12)
    );
    let mut memories: Vec<(&str, &[&str])> = teas.iter().map(|t| (t.as_str(), &["Ana"][..])).collect();
    memories.insert(3, (&answer, &["Ana"]));
    memories.push(("Bo bought coffee at the market.", &["Bo"]));
    let bank = Bank::new(&memories);
    let texts = |k: Option<u32>, max_tokens: Option<u32>| -> Vec<String> {
        let input = RecallInput {
            query: Some("Where did Ana buy each tea at the market?".into()),
            about: vec!["Ana".into()],
            k,
            max_tokens,
            ..Default::default()
        };
        let reply = call(&bank.engine, &bank.agent, "Recall", input);
        let out = RecallOutput::decode(reply.raw().data.unwrap_or_default().as_slice()).unwrap();
        out.memories.into_iter().map(|m| m.text).collect()
    };
    // By rank alone, which a large recall shows, the answer isn't first.
    let rank = texts(Some(51), Some(8_000)).iter().position(|t| *t == answer);
    assert!(rank.is_some_and(|r| (1..6).contains(&r)), "the verifier reads the top 6: {rank:?}");
    for (k, count) in [(None, 20), (Some(5), 5), (Some(40), 31)] {
        let got = texts(k, Some(8_000));
        assert_eq!((got.len(), got[0].as_str()), (count, answer.as_str()), "k = {k:?}");
        assert!(got.iter().all(|t| t.starts_with("Ana")), "someone else's memory: {got:?}");
    }
    // Room for a short memory but not for the answer: nothing is shown.
    assert_eq!(texts(None, Some(80)), Vec::<String>::new());
}

/// What else a bank knows decides alike whether a word is missing, whether or not Elena was forgotten in it.
#[test]
fn a_forgotten_person_changes_nothing_about_the_words_of_others() {
    let elena: Vec<String> = (1..=6).map(|n| format!("Elena Vance went to the cellar {n} times.")).collect();
    let elena: Vec<(&str, &[&str])> = elena.iter().map(|t| (t.as_str(), &["Elena Vance"] as &[&str])).collect();
    let bank = |others: &[(&str, &[&str])]| {
        let bank = Bank::new(others);
        // Out of date, but its words were heard.
        let day = |n: i64| Some(agent_memory_core::proto::time::ms_timestamp(1_760_000_000_000 - n * 86_400_000));
        let door = RememberInput {
            kind: Some(MemoryKind::Fact as i32),
            text: "The cellar door sticks.".into(),
            valid_from: day(30),
            valid_to: day(1),
            ..Default::default()
        };
        call(&bank.engine, &bank.agent, "Remember", door);
        // Two people of one name: a question about "Sam Lee" says nothing, since it can mean either.
        for (identity, text) in [
            ("people:sam-amber", "Sam Lee keeps the amber ledger."),
            ("people:sam-violet", "Sam Lee keeps the violet ledger."),
        ] {
            let link = EntityLinkInput {
                name: Some("Sam Lee".into()),
                identity: Some(identity.into()),
                kind: Some("person".into()),
                ..Default::default()
            };
            let link = call(&bank.engine, &Caller::admin("adm"), "EntityLink", link);
            let sam = EntityLinkOutput::decode(link.raw().data.unwrap_or_default().as_slice())
                .unwrap()
                .node
                .unwrap();
            let input = RememberInput {
                kind: Some(MemoryKind::Fact as i32),
                text: text.into(),
                about: vec![sam.r#ref],
                ..Default::default()
            };
            call(&bank.engine, &bank.agent, "Remember", input);
        }
        agent_memory_core::pipeline::run_pending(&bank.engine, &AGENT.to_string(), true).unwrap();
        bank
    };
    let (never, forgot) = (bank(&[]), bank(&elena));
    let input = ForgetInput {
        reason: "privacy request".into(),
        target: Some(forget_input::Target::Person(ForgetPerson {
            person: "Elena Vance".into(),
            agents: vec![],
            all_agents: false,
        })),
        ..Default::default()
    };
    call(&forgot.engine, &Caller::admin("adm"), "Forget", input);
    for (query, missing) in [
        ("cellar times", vec!["times"]),
        ("Where does Sam Lee keep the ledger?", vec!["Sam", "Lee", "keep", "ledger"]),
    ] {
        for bank in [&never, &forgot] {
            let out = bank.output(RecallInput {
                query: Some(query.into()),
                ..Default::default()
            });
            assert_eq!(out.unmatched_terms, missing, "{query}: {}", out.text);
        }
    }
}
