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

/// "User" and even "I" get saved as names, and a person speaks of themselves without either.
#[test]
fn a_name_in_the_question_does_not_hide_memories_that_do_not_name_it() {
    let bank = Bank::new();
    let letters = "No exclamation marks in business letters, please.";
    bank.remember("The user works from Leith.", &["user"]);
    bank.remember("I had to rebuild two caches.", &["I"]);
    bank.remember(letters, &[]);
    for question in ["How does the user want business letters?", "How should I write business letters?"] {
        assert!(bank.recall(question).iter().any(|m| m == letters), "{question}");
    }
}

#[test]
fn recall_resolves_readable_mention_names_and_clears_on_historical() {
    let bank = Bank::new();
    bank.remember(
        "BackupKey stores encrypted shards in EU-02 for executive briefings.",
        &["backupkey", "executive-briefing"],
    );
    let out: RecallOutput = bank.call(
        &Caller::agent(AGENT, "dev"),
        "Recall",
        AGENT,
        RecallInput {
            query: Some("Where does BackupKey store encrypted shards?".into()),
            ..Default::default()
        },
    );
    assert_eq!(out.memories.len(), 1);
    let names: Vec<&str> = out.memories[0].mentions.iter().filter_map(|m| m.name.as_deref()).collect();
    assert!(names.contains(&"backupkey"), "mentions: {:?}", out.memories[0].mentions);
    assert!(names.contains(&"executive-briefing"), "mentions: {:?}", out.memories[0].mentions);
    for m in &out.memories[0].mentions {
        assert!(m.node.starts_with("n-"), "node ref stays canonical: {:?}", m);
    }

    let rev = out.knowledge_revision.expect("knowledge revision");
    let hist: RecallOutput = bank.call(
        &Caller::agent(AGENT, "dev"),
        "Recall",
        AGENT,
        RecallInput {
            query: Some("Where does BackupKey store encrypted shards?".into()),
            known_at_revision: Some(rev),
            ..Default::default()
        },
    );
    assert_eq!(hist.memories.len(), 1);
    assert!(
        hist.memories[0].mentions.is_empty(),
        "historical recall must clear current-projection mentions"
    );
}

#[test]
fn recall_prunes_low_score_tail_and_respects_min_score_ratio() {
    let bank = Bank::new();
    let target = "Ed25519 signing keys rotate every 90 days in production.";
    let related = "Ed25519 signing key rotation writes an audit trail entry.";
    bank.remember(target, &[]);
    bank.remember(related, &[]);
    for i in 0..15 {
        bank.remember(&format!("Unrelated pantry inventory note number {i} about tea."), &[]);
    }

    // Default min_score_ratio (0.25) drops low-score vector-only tail noise while keeping relevant hits.
    let pruned: RecallOutput = bank.call(
        &Caller::agent(AGENT, "dev"),
        "Recall",
        AGENT,
        RecallInput {
            query: Some("How often do Ed25519 signing keys rotate in production?".into()),
            ..Default::default()
        },
    );
    let pruned_texts: Vec<&str> = pruned.memories.iter().map(|m| m.text.as_str()).collect();
    assert!(pruned_texts.contains(&target), "top hit kept: {pruned_texts:?}");
    assert!(pruned_texts.contains(&related), "relevant hit kept: {pruned_texts:?}");

    // Explicit min_score_ratio = 0.0 disables tail pruning and returns the full vector tail.
    let full: RecallOutput = bank.call(
        &Caller::agent(AGENT, "dev"),
        "Recall",
        AGENT,
        RecallInput {
            query: Some("How often do Ed25519 signing keys rotate in production?".into()),
            min_score_ratio: Some(0.0),
            ..Default::default()
        },
    );
    assert!(
        full.memories.len() > pruned.memories.len(),
        "default pruning should drop low-score tail: pruned={} full={}",
        pruned.memories.len(),
        full.memories.len()
    );
    assert_eq!(full.memories[0].text, target);

    // Reading mode (k > 50) skips default tail pruning so the caller sees every candidate,
    // while still honoring an explicit min_score_ratio override.
    let reading_default: RecallOutput = bank.call(
        &Caller::agent(AGENT, "dev"),
        "Recall",
        AGENT,
        RecallInput {
            query: Some("How often do Ed25519 signing keys rotate in production?".into()),
            k: Some(60),
            max_tokens: Some(4000),
            ..Default::default()
        },
    );
    assert!(
        reading_default.memories.len() > pruned.memories.len(),
        "reading mode (k > 50) should skip default tail pruning: reading={} pruned={}",
        reading_default.memories.len(),
        pruned.memories.len()
    );
    let reading_explicit: RecallOutput = bank.call(
        &Caller::agent(AGENT, "dev"),
        "Recall",
        AGENT,
        RecallInput {
            query: Some("How often do Ed25519 signing keys rotate in production?".into()),
            k: Some(60),
            max_tokens: Some(4000),
            min_score_ratio: Some(0.25),
            ..Default::default()
        },
    );
    assert!(
        reading_explicit.memories.len() < reading_default.memories.len(),
        "explicit min_score_ratio should still prune in reading mode: explicit={} default={}",
        reading_explicit.memories.len(),
        reading_default.memories.len()
    );

    // Empty-query `about` browse skips tail pruning so all memories about the entity return.
    bank.remember("Keyring audit policy requires dual review.", &["keyring"]);
    bank.remember("Keyring backup vault lives in EU.", &["keyring"]);
    let about_browse: RecallOutput = bank.call(
        &Caller::agent(AGENT, "dev"),
        "Recall",
        AGENT,
        RecallInput {
            about: vec!["keyring".into()],
            ..Default::default()
        },
    );
    assert_eq!(about_browse.memories.len(), 2, "empty-query about browse must not prune");

    // Invalid min_score_ratio is rejected cleanly.
    for bad in [-0.1f32, 1.1, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let meta = RequestMeta {
            agent: AGENT.into(),
            ..Default::default()
        };
        let input = RecallInput {
            query: Some("signing keys".into()),
            min_score_ratio: Some(bad),
            ..Default::default()
        };
        let mut request = Vec::new();
        prost::encoding::message::encode(1, &meta, &mut request);
        prost::encoding::message::encode(2, &input, &mut request);
        let reply = bank.engine.handle(&Caller::agent(AGENT, "dev"), "Recall", &request);
        assert!(!reply.ok(), "expected invalid_input for min_score_ratio={bad}");
        let err = reply.raw().error.unwrap();
        assert_eq!(err.code, ErrorCode::InvalidInput as i32);
        assert_eq!(err.field.as_deref(), Some("min_score_ratio"));
    }
}
