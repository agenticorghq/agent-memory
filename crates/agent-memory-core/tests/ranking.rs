//! What comes first in a small memory, where every question finds some words and some vectors: the
//! memory that fits the question, not the one that has tags or was saved last.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{EmbedError, Embedder, EmbedderState, EmbeddingSpaceSpec, Purpose, SeqIds, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_ranking";
const DAY: i64 = 86_400_000;

/// Every text is equally near: a small memory's vectors tell little, and they never abstain.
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

struct Bank {
    engine: Engine,
    clock: Arc<VirtualClock>,
}

impl Bank {
    fn new() -> Bank {
        let clock = Arc::new(VirtualClock::new(1_760_000_000_000));
        let engine = Engine::open(
            EngineConfig::default(),
            Arc::new(MemoryBackend::new()),
            clock.clone(),
            Arc::new(SeqIds::new(5)),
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
        })));
        let bank = Bank { engine, clock };
        let create = AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "Ranking".into(),
            ..Default::default()
        };
        bank.call::<_, AgentCreateOutput>(&Caller::admin("adm"), "AgentCreate", "", create);
        bank
    }

    fn call<I: Message, O: Message + Default>(&self, caller: &Caller, method: &str, agent: &str, input: I) -> O {
        let meta = RequestMeta {
            agent: agent.into(),
            ..Default::default()
        };
        let mut request = Vec::new();
        prost::encoding::message::encode(1, &meta, &mut request);
        prost::encoding::message::encode(2, &input, &mut request);
        let reply = self.engine.handle(caller, method, &request);
        assert!(reply.ok(), "{method}: {:?}", reply.raw().error);
        O::decode(reply.raw().data.unwrap_or_default().as_slice()).unwrap()
    }

    fn remember(&self, text: &str, about: &[&str]) {
        let input = RememberInput {
            text: text.into(),
            about: about.iter().map(|a| a.to_string()).collect(),
            ..Default::default()
        };
        self.call::<_, RememberOutput>(&Caller::agent(AGENT, "dev"), "Remember", AGENT, input);
        agent_memory_core::pipeline::run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
    }

    fn recall(&self, query: &str) -> Vec<String> {
        let input = RecallInput {
            query: Some(query.into()),
            ..Default::default()
        };
        let out: RecallOutput = self.call(&Caller::agent(AGENT, "dev"), "Recall", AGENT, input);
        assert_eq!(out.answer_status, None, "nothing judged the memories");
        out.memories.into_iter().map(|m| m.text).collect()
    }
}

#[test]
fn tags_do_not_lift_a_memory_that_the_question_does_not_name() {
    let bank = Bank::new();
    let kiln = "The kiln door needs a new hinge.";
    for text in ["Dana likes short replies.", "Dana likes tables more than lists."] {
        bank.remember(text, &["Dana", "style"]);
    }
    bank.remember(kiln, &[]);
    bank.remember("Dana likes the summary first.", &["Dana", "style"]);
    assert_eq!(bank.recall("What does the kiln door need?")[0], kiln);
}

#[test]
fn a_fresh_memory_does_not_pass_one_that_fits_better() {
    let bank = Bank::new();
    let kiln = "The kiln door needs a new hinge.";
    bank.remember(kiln, &[]);
    bank.clock.advance(120 * DAY).unwrap();
    for text in [
        "The glaze needs two coats.",
        "The clay needs a day of rest.",
        "The wheel needs oil.",
    ] {
        bank.remember(text, &[]);
    }
    assert_eq!(bank.recall("What does the kiln door need?")[0], kiln);
}

#[test]
fn a_named_subject_does_not_hide_memories_that_only_name_it_in_their_text() {
    let bank = Bank::new();
    let port = "Harbor listens on port 7443.";
    bank.remember("Harbor is written in Go.", &["Harbor"]);
    bank.remember("Harbor has two maintainers.", &["Harbor"]);
    bank.remember(port, &[]);
    assert_eq!(bank.recall("Which port does Harbor listen on?")[0], port);
}
