//! Every reason that Recall can give for an empty answer (`read::recall::abstain`), each from the
//! situation it names. The reason stays off the wire.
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

/// Answers nothing, and knows two words that open a question.
struct NoSupport;

impl Verifier for NoSupport {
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
        .with_verifier(Arc::new(NoSupport));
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
