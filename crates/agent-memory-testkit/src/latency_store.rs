//! A populated agent store for the latency benches (P1a A14, A13): `n` consolidated memories of
//! 12 words drawn from a real vocabulary (the repository's docs), each with a vector and its code.
//!
//! The first 2,000 vectors are real embeddings; the others are those plus small noise, so the
//! resident code index has the real size and shape without embedding 100k sentences (the vector
//! branch's cost does not depend on where the vectors came from). Used by
//! `tests/recall_latency.rs` and by `agent-memory-bench recall-e2e`.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Instant;

use agent_memory_core::model::enums::{Kind, Stage};
use agent_memory_core::model::vectors::centred_code;
use agent_memory_core::ports::{Embedder, Purpose, SeqIds};
use agent_memory_core::storage::{EmbeddingSpace, SpaceState, VectorWrite, WriteOpts};
use agent_memory_core::Engine;

use crate::conformance::mem;

/// A small xorshift generator: the runs are reproducible.
pub struct Rng(pub u64);

impl Rng {
    pub fn step(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.step() % n as u64) as usize
    }

    /// Zipf-ish: low indexes are more likely.
    pub fn zipf(&mut self, n: usize) -> usize {
        let a = self.below(n);
        let b = self.below(n);
        a.min(b).min(self.below(n))
    }
}

/// The words of the repository's docs (3 to 12 letters), sorted.
pub fn vocabulary() -> Vec<String> {
    let docs = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs");
    let mut set = BTreeSet::new();
    for f in std::fs::read_dir(docs).into_iter().flatten().flatten() {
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

/// A query of `words` words from the vocabulary, cut to the 2,000-byte limit.
pub fn query_of(vocab: &[String], rng: &mut Rng, words: usize) -> String {
    let q: Vec<&str> = (0..words).map(|_| vocab[rng.zipf(vocab.len())].as_str()).collect();
    let mut q = q.join(" ");
    q.truncate(1990);
    q
}

/// Inserts `n` consolidated memories with vectors into the store of `agent` (already created).
pub fn populate(
    engine: &Engine,
    agent: &str,
    n: usize,
    embedder: &dyn Embedder,
    vocab: &[String],
    rng: &mut Rng,
    log: &mut dyn FnMut(String),
) -> Result<(), String> {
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
        base.extend(embedder.embed(Purpose::Document, &refs).map_err(|e| e.to_string())?);
    }
    log(format!("embedded {base_n} documents in {:?}", t.elapsed()));
    let spec = embedder.space().clone();
    let store = engine
        .store(agent)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no store for {agent}"))?;
    let ids = SeqIds::new(5);
    let t = Instant::now();
    let mut done = 0;
    while done < n {
        let end = (done + 1000).min(n);
        let mut w = store.write(WriteOpts { background: true }).map_err(|e| e.to_string())?;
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
            .map_err(|e| e.to_string())?;
        let rows: Vec<_> = (done..end)
            .map(|i| {
                let mut m = mem(&ids, &texts[i], Kind::Fact, 1_000 + i as i64);
                m.memory.stage = Stage::Consolidated;
                m
            })
            .collect();
        let rids = w.insert_memories(&rows).map_err(|e| e.to_string())?;
        // C7a: indexed as the pipeline's round would (the store queues new memories).
        w.index_pending(u32::MAX).map_err(|e| e.to_string())?;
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
        let _ = w.put_vectors(space, &vecs).map_err(|e| e.to_string())?;
        w.commit().map_err(|e| e.to_string())?;
        done = end;
    }
    log(format!("populated {n} memories in {:?}", t.elapsed()));
    Ok(())
}
