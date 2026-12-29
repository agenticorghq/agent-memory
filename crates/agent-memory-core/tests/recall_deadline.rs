//! Deadline-driven recall (P1a A14, recall §3.5): the vector branch is left out when it misses the
//! cut-off (`vector_late`), the late embedding fills the cache, a slow lexical generator is waited
//! for, an explicit deadline that L misses answers `deadline_exceeded`, and the query embeds from
//! its first 32 tokens while lexical search uses the whole query.
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_memory_core::ports::{EmbedError, Embedder, EmbedderState, EmbeddingSpaceSpec, Purpose, SeqIds, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::read::recall::Generators;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const A: &str = "agt_d";
const DIMS: usize = 16;

/// A deterministic embedder: the vector of a text is a hash spread over 16 dimensions; a query
/// embedding takes `query_latency`.
struct Fake {
    spec: EmbeddingSpaceSpec,
    query_latency: Mutex<Duration>,
    queries: Mutex<Vec<String>>,
}

impl Fake {
    fn new(latency_ms: u64) -> Arc<Fake> {
        Arc::new(Fake {
            spec: EmbeddingSpaceSpec {
                model: "fake".into(),
                weights_hash: "0123456789abcdef0123".into(),
                dims: DIMS as u32,
                pooling: "cls".into(),
                query_prefix: String::new(),
                doc_prefix: String::new(),
                max_tokens: 512,
                code_center: vec![0.0; DIMS],
            },
            query_latency: Mutex::new(Duration::from_millis(latency_ms)),
            queries: Mutex::new(vec![]),
        })
    }

    fn vector(text: &str) -> Vec<f32> {
        let h = blake3::hash(text.as_bytes());
        let mut v: Vec<f32> = h.as_bytes().iter().take(DIMS).map(|b| f32::from(*b) - 127.5).collect();
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        v.iter_mut().for_each(|x| *x /= n);
        v
    }
}

impl Embedder for Fake {
    fn space(&self) -> &EmbeddingSpaceSpec {
        &self.spec
    }
    fn max_batch(&self) -> usize {
        16
    }
    fn state(&self) -> EmbedderState {
        EmbedderState::Ready
    }
    fn embed(&self, purpose: Purpose, texts: &[&str]) -> std::result::Result<Vec<Vec<f32>>, EmbedError> {
        if purpose == Purpose::Query {
            self.queries.lock().unwrap().extend(texts.iter().map(|t| t.to_string()));
            std::thread::sleep(*self.query_latency.lock().unwrap());
        }
        Ok(texts.iter().map(|t| Self::vector(t)).collect())
    }
}

fn request<I: Message>(meta: RequestMeta, input: I) -> Vec<u8> {
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    b
}

struct Fx {
    engine: Engine,
    fake: Arc<Fake>,
}

fn fx(latency_ms: u64) -> Fx {
    let fake = Fake::new(latency_ms);
    let engine = Engine::open(
        EngineConfig::default(),
        Arc::new(MemoryBackend::new()),
        Arc::new(VirtualClock::new(1_772_355_600_000)),
        Arc::new(SeqIds::new(2)),
    )
    .with_embedder(fake.clone());
    let f = Fx { engine, fake };
    let r = f.engine.handle(
        &Caller::admin("adm"),
        "AgentCreate",
        &request(
            RequestMeta::default(),
            AgentCreateInput {
                agent_id: Some(A.into()),
                display_name: "d".into(),
                ..Default::default()
            },
        ),
    );
    assert!(r.ok());
    f
}

impl Fx {
    fn call<I: Message>(&self, c: &Caller, method: &str, deadline: Option<u32>, input: I) -> Reply {
        let meta = RequestMeta {
            agent: A.into(),
            deadline_ms: deadline,
            ..Default::default()
        };
        self.engine.handle(c, method, &request(meta, input))
    }

    fn remember(&self, text: &str) {
        let r = self.call(
            &Caller::agent(A, "dev_d"),
            "Remember",
            None,
            RememberInput {
                text: text.into(),
                ..Default::default()
            },
        );
        assert!(r.ok(), "{:?}", r.raw().error);
    }

    fn settle(&self) {
        agent_memory_core::pipeline::run_pending(&self.engine, &A.to_string(), true).unwrap();
    }

    fn recall(&self, query: &str, deadline: Option<u32>) -> (Reply, Duration) {
        let t = Instant::now();
        let r = self.call(
            &Caller::agent(A, "dev_d"),
            "Recall",
            deadline,
            RecallInput {
                query: Some(query.into()),
                ..Default::default()
            },
        );
        (r, t.elapsed())
    }
}

fn texts(r: &Reply) -> Vec<String> {
    assert!(r.ok(), "{:?}", r.raw().error);
    let o = RecallOutput::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap();
    o.memories.into_iter().map(|m| m.text).collect()
}

fn degraded(r: &Reply) -> Vec<String> {
    r.raw().meta.unwrap_or_default().degraded
}

const DOC: &str = "the quokka census counted nine hundred animals on the island";

fn vector_only(f: &Fx) {
    f.engine.set_recall_generators(Generators {
        lexical: false,
        vector: true,
        graph: false,
    });
}

#[test]
fn a_vector_branch_in_time_is_fused() {
    let f = fx(5);
    f.remember(DOC);
    f.settle();
    vector_only(&f);
    let (r, took) = f.recall(DOC, None);
    assert_eq!(texts(&r), vec![DOC.to_string()], "found by the vector branch alone");
    assert!(degraded(&r).is_empty(), "{:?}", degraded(&r));
    assert!(took < Duration::from_millis(80), "{took:?}");
}

#[test]
fn a_late_vector_branch_is_left_out_and_its_embedding_fills_the_cache() {
    let f = fx(400);
    f.remember(DOC);
    f.settle();
    vector_only(&f);
    let (r, took) = f.recall(DOC, None);
    assert_eq!(degraded(&r), vec!["vector_late".to_string()]);
    assert!(texts(&r).is_empty(), "V was left out");
    assert!(
        took < Duration::from_millis(300),
        "the answer comes at the cut-off (246 ms), not when the embedding ends: {took:?}"
    );
    // The embedding was not cancelled: it finishes and fills the per-store cache.
    std::thread::sleep(Duration::from_millis(500));
    let t = Instant::now();
    let (r, _) = f.recall(DOC, None);
    assert_eq!(texts(&r), vec![DOC.to_string()], "the same query again has V");
    assert!(degraded(&r).is_empty());
    assert!(t.elapsed() < Duration::from_millis(100), "a cache hit does not embed again");
    assert_eq!(f.fake.queries.lock().unwrap().len(), 1, "embedded once");
}

#[test]
fn an_explicit_deadline_moves_the_cut_off() {
    let f = fx(300);
    f.remember(DOC);
    f.settle();
    vector_only(&f);
    // 2 s: the cut-off is 1,985 ms, the embedding is in time.
    let (r, _) = f.recall(DOC, Some(2_000));
    assert_eq!(texts(&r), vec![DOC.to_string()]);
    assert!(degraded(&r).is_empty());
    // 40 ms: the cut-off is 25 ms: a different query is late.
    let (r, took) = f.recall("another question about the island census", Some(40));
    assert_eq!(degraded(&r), vec!["vector_late".to_string()]);
    assert!(took < Duration::from_millis(100), "{took:?}");
}

#[test]
fn a_slow_lexical_generator_is_waited_for_and_never_cut() {
    let f = fx(5);
    f.remember(DOC);
    f.settle();
    f.engine.set_recall_delay(Some(Duration::from_millis(150)));
    let (r, took) = f.recall("quokka census", None);
    assert_eq!(texts(&r), vec![DOC.to_string()], "L's hit is in the answer");
    assert!(took >= Duration::from_millis(150));
    // V was in time (its embedding ran while L did) and is not reported late.
    assert!(!degraded(&r).contains(&"vector_late".to_string()), "{:?}", degraded(&r));
}

#[test]
fn an_explicit_deadline_that_l_misses_answers_deadline_exceeded() {
    let f = fx(5);
    f.remember(DOC);
    f.settle();
    f.engine.set_recall_delay(Some(Duration::from_millis(100)));
    let (r, _) = f.recall("quokka census", Some(30));
    assert_eq!(r.code, Some(ErrorCode::DeadlineExceeded), "{:?}", r.raw().error);
}

#[test]
fn a_long_query_is_embedded_from_32_tokens_and_searched_on_all_of_them() {
    let f = fx(5);
    f.remember("the zanzibar manifest lists seven crates of lanterns");
    f.settle();
    // 300 words; the one that matters is the last.
    let filler: Vec<String> = (0..299).map(|i| format!("w{i}")).collect();
    let query = format!("{} zanzibar", filler.join(" "));
    let (r, _) = f.recall(&query, None);
    assert_eq!(texts(&r).len(), 1, "lexical search saw the 600th word");
    let embedded = f.fake.queries.lock().unwrap().clone();
    assert_eq!(embedded.len(), 1);
    assert_eq!(embedded[0].split_whitespace().count(), 32, "the embedding saw 32 tokens");
    assert!(!embedded[0].contains("zanzibar"));
    // Two queries sharing their first 32 tokens share one embedding (the cache key is the cut).
    let query2 = format!("{} something else entirely", filler[..32].join(" "));
    let query1 = format!("{} one more", filler[..32].join(" "));
    f.recall(&query1, None);
    std::thread::sleep(Duration::from_millis(20));
    f.recall(&query2, None);
    assert_eq!(
        f.fake.queries.lock().unwrap().len(),
        1,
        "three queries with the same first 32 tokens share the one embedding"
    );
}

#[test]
fn rules_are_never_dropped_by_the_deadline() {
    let f = fx(400);
    f.remember(DOC);
    f.settle();
    let r = f.call(
        &Caller::admin("adm"),
        "RuleAdd",
        None,
        RuleAddInput {
            rule: Some(RuleSpec {
                text: "never publish the quokka census before review".into(),
                polarity: Polarity::Forbid as i32,
                target: "Quokka_Census".into(),
                scope: Some(RuleScope::Always as i32),
                ..Default::default()
            }),
        },
    );
    assert!(r.ok(), "{:?}", r.raw().error);
    let (r, _) = f.recall("quokka census", None);
    assert!(r.ok());
    let o = RecallOutput::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap();
    assert_eq!(o.rules.len(), 1, "the rule is delivered whatever V does");
    assert_eq!(degraded(&r), vec!["vector_late".to_string()]);
}

/// A repeated query is a cache hit in every length class, also after the cache has seen more than
/// 1,000 distinct queries (it evicts the least recently used, not everything).
#[test]
fn a_repeated_query_hits_the_cache_in_every_length_class() {
    let f = fx(1);
    f.remember(DOC);
    f.settle();
    let embedded = || f.fake.queries.lock().unwrap().len();
    for words in [5usize, 10, 22, 45, 100, 290] {
        let q: Vec<String> = (0..words).map(|i| format!("class{words}w{i}")).collect();
        let q = q.join(" ");
        f.recall(&q, None);
        std::thread::sleep(Duration::from_millis(20));
        let after_first = embedded();
        f.recall(&q, None);
        f.recall(&q, None);
        assert_eq!(embedded(), after_first, "{words} words: the repeats were cache hits");
    }
    // 1,200 distinct queries pass through; the recent ones are still cached afterwards.
    let q = |i: usize| format!("distinct query number {i} about the quokka census");
    for i in 0..1_200 {
        f.recall(&q(i), None);
    }
    std::thread::sleep(Duration::from_millis(50));
    let n = embedded();
    for i in 300..400 {
        f.recall(&q(i), None);
    }
    assert_eq!(
        embedded(),
        n,
        "queries 300..400 are still cached (the last 1,000 are kept): the cache did not drop everything"
    );
}

#[test]
fn replay_fences_query_jobs_without_repeating_the_purge() {
    let f = fx(0);
    vector_only(&f);
    let admin = Caller::admin("adm");
    let input = ForgetInput {
        target: Some(forget_input::Target::AgentWide(true)),
        ..Default::default()
    };
    let forget = |dry_run| {
        let meta = RequestMeta {
            agent: A.into(),
            idempotency_key: "forget".into(),
            dry_run,
            ..Default::default()
        };
        let r = f.engine.handle(&admin, "Forget", &request(meta, input.clone()));
        assert!(r.ok(), "{:?}", r.raw().error);
    };
    let recall = |expect_embedded| {
        let (r, _) = f.recall(DOC, Some(2_000));
        assert!(r.ok(), "{:?}", r.raw().error);
        assert_eq!(f.fake.queries.lock().unwrap().len(), expect_embedded);
    };

    forget(false);
    // An empty bank embeds no query at all; the replays below leave this memory alone.
    f.remember("The archive opens on Tuesdays");
    f.settle();
    recall(1);
    forget(true);
    recall(1);
    forget(false);
    recall(2);
    let store = f.engine.store(A).unwrap().unwrap();
    assert_eq!(store.read().unwrap().meta_value("privacy_epoch").unwrap().as_deref(), Some("1"));
}

#[test]
fn invalidating_a_store_handle_discards_its_cached_queries() {
    let f = fx(0);
    f.remember(DOC);
    f.settle();
    vector_only(&f);
    let recall = |expect_embedded| {
        let (r, _) = f.recall(DOC, Some(2_000));
        assert_eq!(texts(&r), vec![DOC.to_string()]);
        assert_eq!(f.fake.queries.lock().unwrap().len(), expect_embedded);
    };

    recall(1);
    recall(1);
    f.engine.invalidate_store(&A.to_string());
    recall(2);
}
