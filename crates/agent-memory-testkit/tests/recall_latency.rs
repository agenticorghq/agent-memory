//! Recall latency with the deadline (P1a A14, recall §3.5; the engine's share of the budget of
//! A1a-9): p50 / p95 / p99 of `recall` from the call read to the `Result`, per query-length class,
//! cache-cold and cache-warm, and how often the vector branch is left out (`vector_late`); and the
//! per-branch timing of cold calls, with flag-guarded variants measured in the same run.
//!
//! Ignored by default (they take minutes and want `--release`):
//! `AGENT_MEMORY_MODEL_DIR=... AM_LAT_N=10000 cargo test --release -p agent-memory-testkit --test recall_latency -- --ignored --nocapture`
//! `recall_latency_by_query_length` is the table; `recall_branch_timing` the per-branch split
//! (`AM_LAT_CLASSES=32,128,512`, `AM_LAT_CALLS=300`).
//!
//! The store is SQLite (NORMAL commits) with `AM_LAT_N` memories of 12 words drawn from a real
//! vocabulary (the repository's docs), consolidated, each with a canonical vector and its code.
//! The first 2,000 vectors are real embeddings; the others are those plus small noise, so the
//! resident code index has the real size and shape without embedding 100k sentences (the vector
//! branch's cost does not depend on where the vectors came from). The query embedding is the real
//! model's, on the real query pool.
#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::config::RecallConfig;
use agent_memory_core::model::enums::Kind;
use agent_memory_core::model::vectors::centred_code;
use agent_memory_core::ports::{Embedder, Purpose, SeqIds, SystemClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::read::recall::trace::RecallTrace;
use agent_memory_core::storage::{EmbeddingSpace, SpaceState, VectorWrite, WriteOpts};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_embed::{model_or_skip, EmbedConfig, GraniteEmbedder};
use agent_memory_testkit::conformance::mem;
use agent_memory_testkit::BackendKind;
use prost::Message;

const A: &str = "agt_lat";

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    /// Zipf-ish: low indexes are more likely.
    fn zipf(&mut self, n: usize) -> usize {
        let a = self.below(n);
        let b = self.below(n);
        a.min(b).min(self.below(n))
    }
}

fn vocabulary() -> Vec<String> {
    let docs = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs");
    let mut set = BTreeSet::new();
    for f in std::fs::read_dir(docs).unwrap().flatten() {
        if f.path().extension().is_some_and(|e| e == "md") {
            let t = std::fs::read_to_string(f.path()).unwrap_or_default();
            for w in t.split(|c: char| !c.is_alphabetic()) {
                if (3..=12).contains(&w.len()) {
                    set.insert(w.to_lowercase());
                }
            }
        }
    }
    set.into_iter().collect()
}

fn request<I: Message>(meta: RequestMeta, input: I) -> Vec<u8> {
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    b
}

fn pct<T: Copy>(v: &[T], p: f64) -> T {
    v[((v.len() as f64 * p) as usize).min(v.len() - 1)]
}

struct Setup {
    engine: Engine,
    embedder: Arc<GraniteEmbedder>,
    vocab: Vec<String>,
    rng: Rng,
    _inst: agent_memory_testkit::backends::Instance,
}

/// An engine over `n` consolidated memories with vectors (see the module comment).
fn setup(n: usize) -> Option<Setup> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = model_or_skip(&root, Some(&PathBuf::from("spikes/embed-candle/models/granite")), "the latency run")?;
    let embedder = Arc::new(
        GraniteEmbedder::load(&EmbedConfig {
            model_dir: Some(dir),
            ..Default::default()
        })
        .unwrap(),
    );
    let inst = BackendKind::SqliteNormal.make().unwrap();
    let engine = Engine::open(
        EngineConfig::default(),
        inst.backend.clone(),
        Arc::new(SystemClock),
        Arc::new(SeqIds::new(11)),
    )
    .with_embedder(embedder.clone());
    let r = engine.handle(
        &Caller::admin("adm"),
        "AgentCreate",
        &request(
            RequestMeta::default(),
            AgentCreateInput {
                agent_id: Some(A.into()),
                display_name: "lat".into(),
                ..Default::default()
            },
        ),
    );
    assert!(r.ok());
    let vocab = vocabulary();
    println!("vocabulary: {} words; {n} memories", vocab.len());
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut texts = Vec::with_capacity(n);
    for _ in 0..n {
        let s: Vec<&str> = (0..12).map(|_| vocab[rng.zipf(vocab.len())].as_str()).collect();
        texts.push(s.join(" "));
    }
    let t = Instant::now();
    let base_n = n.min(2_000);
    let mut base: Vec<Vec<f32>> = Vec::with_capacity(base_n);
    for chunk in texts[..base_n].chunks(16) {
        let refs: Vec<&str> = chunk.iter().map(String::as_str).collect();
        base.extend(embedder.embed(Purpose::Document, &refs).unwrap());
    }
    println!("embedded {base_n} documents in {:?}", t.elapsed());
    let spec = embedder.space().clone();
    let store = engine.store(A).unwrap().unwrap();
    let ids = SeqIds::new(5);
    let t = Instant::now();
    let mut done = 0;
    while done < n {
        let end = (done + 1000).min(n);
        let mut w = store.write(WriteOpts { background: true }).unwrap();
        let space = w
            .put_space(&EmbeddingSpace {
                id: 0,
                name: spec.space_name(),
                model: spec.model.clone(),
                weights_hash: spec.weights_hash.clone(),
                dims: spec.dims,
                pooling: spec.pooling.clone(),
                query_prefix: spec.query_prefix.clone(),
                doc_prefix: spec.doc_prefix.clone(),
                max_tokens: spec.max_tokens,
                code_center: spec.code_center.clone(),
                center_hash: agent_memory_core::model::vectors::center_hash(&spec.code_center),
                state: SpaceState::Active,
                created_at: 0,
            })
            .unwrap();
        let rows: Vec<_> = (done..end)
            .map(|i| {
                let mut m = mem(&ids, &texts[i], Kind::Fact, 1_000 + i as i64);
                m.memory.stage = agent_memory_core::model::enums::Stage::Consolidated;
                m
            })
            .collect();
        let rids = w.insert_memories(&rows).unwrap();
        let vecs: Vec<VectorWrite> = rids
            .iter()
            .enumerate()
            .map(|(k, rid)| {
                let i = done + k;
                let mut v = base[i % base_n].clone();
                if i >= base_n {
                    for x in v.iter_mut() {
                        *x += (rng.below(2001) as f32 - 1000.0) / 1000.0 * 0.02;
                    }
                    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                    v.iter_mut().for_each(|x| *x /= norm);
                }
                let code = centred_code(&v, &spec.code_center);
                VectorWrite {
                    memory: *rid,
                    vec: v,
                    code,
                }
            })
            .collect();
        let _: Vec<_> = w.put_vectors(space, &vecs).unwrap();
        w.commit().unwrap();
        done = end;
    }
    println!("populated in {:?}", t.elapsed());
    Some(Setup {
        engine,
        embedder,
        vocab,
        rng,
        _inst: inst,
    })
}

fn call(engine: &Engine, query: &str) -> (Duration, bool) {
    let caller = Caller::agent(A, "dev_lat");
    let t = Instant::now();
    let r = engine.handle(
        &caller,
        "Recall",
        &request(
            RequestMeta {
                agent: A.into(),
                render: Some(Render::None as i32),
                ..Default::default()
            },
            RecallInput {
                query: Some(query.into()),
                ..Default::default()
            },
        ),
    );
    let took = t.elapsed();
    assert!(r.ok(), "{:?}", r.raw().error);
    (took, r.raw().meta.unwrap_or_default().degraded.iter().any(|d| d == "vector_late"))
}

fn query_of(s: &mut Setup, words: usize) -> String {
    let q: Vec<&str> = (0..words).map(|_| s.vocab[s.rng.zipf(s.vocab.len())].as_str()).collect();
    let mut q = q.join(" ");
    q.truncate(1990);
    q
}

const CLASSES: [(&str, usize); 6] = [("<=8", 5), ("16", 10), ("32", 22), ("64", 45), ("128", 100), ("512", 290)];

#[test]
#[ignore = "a measurement: minutes, release mode"]
fn recall_latency_by_query_length() {
    let n: usize = std::env::var("AM_LAT_N").ok().and_then(|v| v.parse().ok()).unwrap_or(10_000);
    let per_class: usize = std::env::var("AM_LAT_CALLS").ok().and_then(|v| v.parse().ok()).unwrap_or(500);
    let Some(mut s) = setup(n) else { return };
    // Warm the resident index and the lexical statistics.
    for _ in 0..5 {
        call(&s.engine, "warming the index with a few words of the vocabulary");
    }
    println!("\n{n} memories, {per_class} calls per class (engine share: call read to Result)");
    println!(
        "{:<7} {:<5} {:>8} {:>8} {:>8} {:>8} {:>11}",
        "tokens", "cache", "p50", "p95", "p99", "max", "vector_late"
    );
    let mut worst_p95 = Duration::ZERO;
    for (label, words) in CLASSES {
        let queries: Vec<String> = (0..per_class).map(|_| query_of(&mut s, words)).collect();
        for cache in ["cold", "warm"] {
            let mut ds = Vec::new();
            let mut late = 0;
            for q in &queries {
                let (d, l) = call(&s.engine, q);
                ds.push(d);
                late += usize::from(l);
            }
            ds.sort();
            worst_p95 = worst_p95.max(pct(&ds, 0.95));
            println!(
                "{label:<7} {cache:<5} {:>8.1?} {:>8.1?} {:>8.1?} {:>8.1?} {:>6}/{} {:.1}%",
                pct(&ds, 0.5),
                pct(&ds, 0.95),
                pct(&ds, 0.99),
                ds[ds.len() - 1],
                late,
                ds.len(),
                100.0 * late as f64 / ds.len() as f64
            );
        }
    }
    println!("worst p95 over classes: {worst_p95:?}");
}

/// p50 / p95 of one branch, in milliseconds.
fn col(rows: &[RecallTrace], f: impl Fn(&RecallTrace) -> u64) -> String {
    let mut v: Vec<u64> = rows.iter().map(f).collect();
    v.sort();
    format!("{:>6.1}/{:<6.1}", pct(&v, 0.5) as f64 / 1000.0, pct(&v, 0.95) as f64 / 1000.0)
}

/// Where a cold call's time goes, per class and per variant, interleaved in one run so that every
/// variant sees the same load. Variants: the baseline; the embedding queued before spotting
/// (`embed_first`); lexical search on its 8 highest-IDF terms; both; and a control without the
/// lexical generator (the embedding alone). Each cell is p50/p95 in ms.
#[test]
#[ignore = "a measurement: minutes, release mode"]
fn recall_branch_timing() {
    let n: usize = std::env::var("AM_LAT_N").ok().and_then(|v| v.parse().ok()).unwrap_or(10_000);
    let calls: usize = std::env::var("AM_LAT_CALLS").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    let classes: Vec<String> = std::env::var("AM_LAT_CLASSES")
        .unwrap_or_else(|_| "32,128,512".into())
        .split(',')
        .map(str::to_string)
        .collect();
    let Some(mut s) = setup(n) else { return };
    s.engine.set_recall_trace(true);
    for _ in 0..5 {
        call(&s.engine, "warming the index with a few words of the vocabulary");
    }
    let base = RecallConfig::default();
    let variants: Vec<(&str, RecallConfig, bool)> = vec![
        ("baseline", base, true),
        ("embed_first", RecallConfig { embed_first: true, ..base }, true),
        (
            "lex_terms=8",
            RecallConfig {
                lexical_max_terms: Some(8),
                ..base
            },
            true,
        ),
        (
            "embed_first+lex8",
            RecallConfig {
                embed_first: true,
                lexical_max_terms: Some(8),
                ..base
            },
            true,
        ),
        ("no_lexical(control)", base, false),
    ];
    for (label, words) in CLASSES {
        if !classes.iter().any(|c| c == label || (label == "<=8" && c == "8")) {
            continue;
        }
        // The forward pass alone, called straight on the embedder, under the same load: the floor.
        let mut direct: Vec<u64> = Vec::new();
        for _ in 0..60 {
            let q = query_of(&mut s, words);
            let cut = s.embedder.query_cut(&q, 32);
            let t = Instant::now();
            let _ = s.embedder.embed(Purpose::Query, &[cut.text.as_str()]).unwrap();
            direct.push(t.elapsed().as_micros() as u64);
        }
        direct.sort();
        let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
        println!(
            "\n--- {label}: the embedding alone p50/p95 {:.1}/{:.1} ms; load {}",
            pct(&direct, 0.5) as f64 / 1000.0,
            pct(&direct, 0.95) as f64 / 1000.0,
            load.split_whitespace().take(3).collect::<Vec<_>>().join(" ")
        );
        println!("\n=== {label} tokens ({words} words), {n} memories, {calls} cold calls per variant; cells are p50/p95 ms");
        println!(
            "{:<20} {:>13} {:>13} {:>13} {:>13} {:>13} {:>13} {:>13} {:>13} {:>13} {:>13} {:>7}",
            "variant",
            "total",
            "pre_embed",
            "cut",
            "emb_queue",
            "emb_run",
            "embed_done@",
            "lexical",
            "graph",
            "v_search",
            "fuse+pack",
            "late%"
        );
        // Round-robin over the variants call by call, on fresh queries each, so load drifts hit all.
        let queries: Vec<Vec<String>> = (0..variants.len())
            .map(|_| (0..calls).map(|_| query_of(&mut s, words)).collect())
            .collect();
        let mut rows: Vec<Vec<RecallTrace>> = vec![Vec::new(); variants.len()];
        #[allow(clippy::needless_range_loop)]
        for i in 0..calls {
            for (vi, (_, rc, lexical)) in variants.iter().enumerate() {
                s.engine.set_recall_config(Some(*rc));
                s.engine.set_recall_generators(agent_memory_core::read::recall::Generators {
                    lexical: *lexical,
                    vector: true,
                    graph: true,
                });
                call(&s.engine, &queries[vi][i]);
                if let Some(mut t) = s.engine.take_recall_trace() {
                    // A late embedding is still timed: wait for it, so the tail is not hidden.
                    t.finish_embedding(Duration::from_millis(1_000));
                    rows[vi].push(t);
                }
            }
        }
        for (vi, (name, _, _)) in variants.iter().enumerate() {
            let r = &rows[vi];
            let late = r.iter().filter(|t| t.late).count() as f64 * 100.0 / r.len() as f64;
            println!(
                "{name:<20} {} {} {} {} {} {} {} {} {} {} {late:>6.1}",
                col(r, |t| t.total_us),
                col(r, |t| t.pre_embed_us),
                col(r, |t| t.cut_us),
                col(r, |t| t.embed_queue_us),
                col(r, |t| t.embed_run_us),
                col(r, |t| t.embed_done_at_us.unwrap_or(0)),
                col(r, |t| t.lexical_us),
                col(r, |t| t.graph_us),
                col(r, |t| t.v_search_us),
                col(r, |t| t.fuse_pack_us),
            );
        }
        s.engine.set_recall_config(None);
        s.engine.set_recall_generators(agent_memory_core::read::recall::Generators::ALL);
    }
}
