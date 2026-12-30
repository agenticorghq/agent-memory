//! What a recall reads by meaning: two of the six memories that the answer check reads are those closest to the question
//! (AM-ADR-173), and what has ended doesn't hide what holds now (AM-ADR-172).
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};

use agent_memory_core::pipeline::run_pending;
use agent_memory_core::ports::*;
use agent_memory_core::runtime::codes::Knn;
use agent_memory_core::storage::{MemoryFilter, TimeSel};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const AGENT: &str = "agt_meaning";
const QUESTION: &str = "Where does Anselm live?";

/// A text with "Valencia" is as close to the question as can be, one with "Spain" nearly, and all others are far.
struct Near(EmbeddingSpaceSpec);

impl Embedder for Near {
    fn space(&self) -> &EmbeddingSpaceSpec {
        &self.0
    }
    fn max_batch(&self) -> usize {
        32
    }
    fn state(&self) -> EmbedderState {
        EmbedderState::Ready
    }
    fn embed(&self, _: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let one = |t: &&str| {
            let mut v = vec![0.0; 64];
            let (near, far) = match *t {
                t if t == QUESTION || t.contains("Valencia") => (1.0, 0.0),
                t if t.contains("Spain") => (0.8, 0.6),
                _ => (0.28, 0.96),
            };
            (v[0], v[1]) = (near, far);
            v
        };
        Ok(texts.iter().map(one).collect())
    }
}

/// Takes the text with "Valencia" for the answer, and writes down what it read.
#[derive(Default)]
struct Reader(Mutex<Vec<String>>);

impl Verifier for Reader {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        self.0.lock().unwrap().extend(pairs.iter().map(|p| p.1.to_string()));
        let one = |&(_, text): &(&str, &str)| VerifierScores {
            support: if text.contains("Valencia") { 0.95 } else { 0.01 },
            ..Default::default()
        };
        Ok(pairs.iter().map(one).collect())
    }
}

fn call(engine: &Engine, caller: &Caller, method: &str, input: Value) -> Value {
    let request = json!({"meta": {"agent": AGENT}, "input": input}).to_string();
    let r = engine.handle_json(caller, method, &request).to_amp_json().to_value();
    assert!(r["error"].is_null(), "{method}: {r}");
    r["data"].clone()
}

/// An engine that was told `texts`, one after the other, and what its answer check reads.
fn told(texts: &[String]) -> (Engine, Arc<Reader>) {
    let space = EmbeddingSpaceSpec {
        model: "mock-near".into(),
        weights_hash: "0011223344556677".into(),
        dims: 64,
        pooling: "mean".into(),
        query_prefix: "".into(),
        doc_prefix: "".into(),
        max_tokens: 128,
        code_center: vec![0.0; 64],
    };
    let (clock, reader) = (Arc::new(VirtualClock::new(1_760_000_000_000)), Arc::new(Reader::default()));
    let engine = Engine::open(
        EngineConfig::default(),
        BackendKind::Memory.make().unwrap().backend,
        clock.clone(),
        Arc::new(SeqIds::new(3)),
    )
    .with_embedder(Arc::new(Near(space)))
    .with_verifier(reader.clone());
    call(
        &engine,
        &Caller::admin("adm"),
        "AgentCreate",
        json!({"agent_id": AGENT, "display_name": "M"}),
    );
    for text in texts {
        call(&engine, &Caller::agent(AGENT, "dev"), "Remember", json!({"text": text}));
        clock.advance(3_600_000).unwrap();
        run_pending(&engine, &AGENT.to_string(), true).unwrap();
    }
    reader.0.lock().unwrap().clear();
    (engine, reader)
}

/// Ten notes that share their words with the question, told after what answers it in other words.
#[test]
fn the_memory_closest_in_meaning_is_read_even_if_others_share_more_words() {
    let mut texts = vec!["His home is in Valencia.".to_string(), "The family moved to Spain.".to_string()];
    texts.extend((1..=10).map(|n| format!("Anselm showed the live demo number {n}.")));
    let (engine, reader) = told(&texts);
    let r = call(&engine, &Caller::agent(AGENT, "dev"), "Recall", json!({"query": QUESTION}));
    let read = reader.0.lock().unwrap().clone();
    assert_eq!(r["answer_status"], "answerable", "{r}");
    assert_eq!(r["memories"][0]["text"], "His home is in Valencia.", "{r}");
    let has = |word: &str| read.iter().filter(|t| t.contains(word)).count();
    assert_eq!(
        (has("Valencia"), has("Spain"), has("demo")),
        (1, 1, 4),
        "no more is read than before: {read:?}"
    );
}

/// What is closest and among the best anyway takes nobody's place.
#[test]
fn the_best_six_are_read_when_they_hold_the_closest() {
    let mut texts: Vec<String> = (1..=6).map(|n| format!("Anselm showed the live demo number {n}.")).collect();
    texts.push("Anselm does live in Valencia.".into());
    texts.push("Anselm does live in Spain.".into());
    let (engine, reader) = told(&texts);
    let r = call(&engine, &Caller::agent(AGENT, "dev"), "Recall", json!({"query": QUESTION}));
    let read = reader.0.lock().unwrap().clone();
    assert_eq!(r["memories"][0]["text"], "Anselm does live in Valencia.", "{r}");
    let has = |word: &str| read.iter().filter(|t| t.contains(word)).count();
    assert_eq!((has("Valencia"), has("Spain"), has("demo")), (1, 1, 4), "{read:?}");
}

/// What has ended is nearer to the question here, and fills the list of the nearest codes (32 for one result).
#[test]
fn what_has_ended_does_not_hide_what_holds_now() {
    let (engine, _) = told(&["The family moved to Spain.".to_string()]);
    for n in 1..=40 {
        let ended = json!({
            "text": format!("His home number {n} is in Valencia."),
            "valid_from": "2025-01-01T00:00:00.000Z",
            "valid_to": "2025-02-01T00:00:00.000Z"
        });
        call(&engine, &Caller::agent(AGENT, "dev"), "Remember", ended);
    }
    run_pending(&engine, &AGENT.to_string(), true).unwrap();
    let nearest = |filter: MemoryFilter| match engine.vector_knn(&AGENT.to_string(), QUESTION, 1, &filter, true).unwrap() {
        Knn::Hits(hits) => hits.iter().map(|h| h.1).collect::<Vec<f32>>(),
        other => panic!("{other:?}"),
    };
    let now = nearest(MemoryFilter::current(1_760_100_000_000));
    assert!(now.len() == 1 && (now[0] - 0.8).abs() < 0.01, "{now:?}");
    let then = nearest(MemoryFilter {
        at: TimeSel::AsOf(1_737_000_000_000),
        ..MemoryFilter::current(0)
    });
    assert!(then.len() == 1 && then[0] > 0.99, "{then:?}");
}
