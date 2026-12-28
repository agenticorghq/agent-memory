//! A caching [`Embedder`] for the external benchmarks: each text is looked up by its blake3 in a
//! precomputed table (the LongMemEval spike's merged granite embeddings: the same model, CLS
//! pooling, L2 norm, 512-token truncation, no prefixes) and falls back to the real embedder on a
//! miss; misses are memoized, so a text repeated across agent stores is embedded once. A parity
//! check against the real embedder runs before any table vector is used: if the table's vectors
//! differ (pooling or truncation mismatch), the run stops instead of mixing two spaces.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use agent_memory_core::ports::{EmbedError, Embedder, EmbedderState, EmbeddingSpaceSpec, Purpose};

type Key = [u8; 32];

/// Texts and their vectors, row-aligned: `(jsonl with a "text" field per row, row-major f32)`.
#[derive(Debug, Default)]
pub struct EmbeddingTable {
    dims: usize,
    index: HashMap<Key, u32>,
    vectors: Vec<f32>,
    /// Rows read per source file.
    pub sources: Vec<(String, usize)>,
}

fn key(prefix: &str, text: &str) -> Key {
    let mut h = blake3::Hasher::new();
    h.update(prefix.as_bytes());
    h.update(text.as_bytes());
    *h.finalize().as_bytes()
}

impl EmbeddingTable {
    /// Loads `(texts.jsonl, vectors.f32)` pairs; every row of the jsonl must have a vector.
    pub fn load(pairs: &[(&Path, &Path)], dims: usize) -> Result<EmbeddingTable, String> {
        let mut t = EmbeddingTable {
            dims,
            ..Default::default()
        };
        for (texts, vecs) in pairs {
            let raw = std::fs::read(vecs).map_err(|e| format!("{}: {e}", vecs.display()))?;
            if raw.len() % (dims * 4) != 0 {
                return Err(format!("{}: not a whole number of {dims}-float rows", vecs.display()));
            }
            let rows = raw.len() / (dims * 4);
            let f = std::fs::File::open(texts).map_err(|e| format!("{}: {e}", texts.display()))?;
            let mut n = 0usize;
            let base = t.vectors.len() / dims;
            for line in BufReader::new(f).lines() {
                let line = line.map_err(|e| format!("{}: {e}", texts.display()))?;
                if line.trim().is_empty() {
                    continue;
                }
                let v: serde_json::Value = serde_json::from_str(&line).map_err(|e| format!("{}: {e}", texts.display()))?;
                let text = v.get("text").and_then(serde_json::Value::as_str).ok_or("a row without text")?;
                t.index.entry(key("", text)).or_insert((base + n) as u32);
                n += 1;
            }
            if n != rows {
                return Err(format!(
                    "{} has {n} rows but {} has {rows} vectors",
                    texts.display(),
                    vecs.display()
                ));
            }
            t.vectors
                .extend(raw.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
            t.sources.push((texts.display().to_string(), n));
        }
        Ok(t)
    }

    pub fn len(&self) -> usize {
        self.vectors.len() / self.dims.max(1)
    }

    pub fn is_empty(&self) -> bool {
        self.vectors.is_empty()
    }

    /// The vector of a text embedded without a prefix.
    pub fn get(&self, text: &str) -> Option<&[f32]> {
        self.lookup(&key("", text))
    }

    fn lookup(&self, k: &Key) -> Option<&[f32]> {
        let r = *self.index.get(k)? as usize;
        Some(&self.vectors[r * self.dims..(r + 1) * self.dims])
    }
}

/// Lookups per purpose.
#[derive(Debug, Default)]
pub struct Counters {
    pub lookups: AtomicU64,
    pub table_hits: AtomicU64,
    pub memo_hits: AtomicU64,
    pub embedded: AtomicU64,
}

impl Counters {
    pub fn to_json(&self) -> serde_json::Value {
        let (l, t, m, e) = (
            self.lookups.load(Ordering::Relaxed),
            self.table_hits.load(Ordering::Relaxed),
            self.memo_hits.load(Ordering::Relaxed),
            self.embedded.load(Ordering::Relaxed),
        );
        serde_json::json!({
            "lookups": l, "table_hits": t, "memo_hits": m, "embedded": e,
            "table_hit_rate": if l == 0 { 0.0 } else { t as f64 / l as f64 },
        })
    }
}

/// The caching embedder.
pub struct CachingEmbedder {
    inner: Arc<dyn Embedder>,
    table: EmbeddingTable,
    memo: Mutex<HashMap<Key, Vec<f32>>>,
    /// The texts of the memoized misses without a prefix (only those can be saved as a table).
    miss_texts: Mutex<Vec<(Key, String)>>,
    pub documents: Counters,
    pub queries: Counters,
}

impl CachingEmbedder {
    pub fn new(inner: Arc<dyn Embedder>, table: EmbeddingTable) -> CachingEmbedder {
        CachingEmbedder {
            inner,
            table,
            memo: Mutex::new(HashMap::new()),
            miss_texts: Mutex::new(Vec::new()),
            documents: Counters::default(),
            queries: Counters::default(),
        }
    }

    pub fn table(&self) -> &EmbeddingTable {
        &self.table
    }

    /// Writes the memoized misses (texts the real embedder computed) as a table source:
    /// `<stem>.jsonl` (`{"text"}` rows) and `<stem>.f32`, for later runs (`--extra-emb`).
    pub fn save_misses(&self, stem: &Path) -> Result<usize, String> {
        let memo = self.memo.lock().map_err(|_| "cache lock")?;
        let texts_of = self.miss_texts.lock().map_err(|_| "cache lock")?;
        let known: HashMap<Key, &str> = texts_of.iter().map(|(k, t)| (*k, t.as_str())).collect();
        let (mut texts, mut vecs) = (String::new(), Vec::new());
        let mut n = 0;
        for (k, v) in memo.iter() {
            let Some(t) = known.get(k) else { continue };
            texts.push_str(&serde_json::json!({ "text": t }).to_string());
            texts.push('\n');
            vecs.extend(v.iter().flat_map(|x| x.to_le_bytes()));
            n += 1;
        }
        let (j, f) = (stem.with_extension("jsonl"), stem.with_extension("f32"));
        std::fs::write(&j, texts).map_err(|e| format!("{}: {e}", j.display()))?;
        std::fs::write(&f, vecs).map_err(|e| format!("{}: {e}", f.display()))?;
        Ok(n)
    }

    pub fn stats_json(&self) -> serde_json::Value {
        serde_json::json!({
            "table_rows": self.table.len(),
            "table_sources": self.table.sources.iter().map(|(f, n)| serde_json::json!({"file": f, "rows": n})).collect::<Vec<_>>(),
            "documents": self.documents.to_json(),
            "queries": self.queries.to_json(),
        })
    }
}

impl Embedder for CachingEmbedder {
    fn space(&self) -> &EmbeddingSpaceSpec {
        self.inner.space()
    }

    fn max_batch(&self) -> usize {
        self.inner.max_batch()
    }

    fn state(&self) -> EmbedderState {
        self.inner.state()
    }

    fn embed(&self, purpose: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let space = self.inner.space();
        let (prefix, counters) = match purpose {
            Purpose::Query => (space.query_prefix.as_str(), &self.queries),
            Purpose::Document => (space.doc_prefix.as_str(), &self.documents),
        };
        counters.lookups.fetch_add(texts.len() as u64, Ordering::Relaxed);
        let mut out: Vec<Option<Vec<f32>>> = Vec::with_capacity(texts.len());
        let mut missing: Vec<(usize, Key)> = Vec::new();
        {
            let memo = self.memo.lock().map_err(|_| EmbedError("cache lock".into()))?;
            for (i, t) in texts.iter().enumerate() {
                let k = key(prefix, t);
                // The table holds texts embedded without a prefix: a prefixed key never matches.
                if let Some(v) = self.table.lookup(&k) {
                    counters.table_hits.fetch_add(1, Ordering::Relaxed);
                    out.push(Some(v.to_vec()));
                } else if let Some(v) = memo.get(&k) {
                    counters.memo_hits.fetch_add(1, Ordering::Relaxed);
                    out.push(Some(v.clone()));
                } else {
                    out.push(None);
                    missing.push((i, k));
                }
            }
        }
        if !missing.is_empty() {
            let batch: Vec<&str> = missing.iter().map(|(i, _)| texts[*i]).collect();
            let vs = self.inner.embed(purpose, &batch)?;
            counters.embedded.fetch_add(vs.len() as u64, Ordering::Relaxed);
            let mut memo = self.memo.lock().map_err(|_| EmbedError("cache lock".into()))?;
            let mut mt = self.miss_texts.lock().map_err(|_| EmbedError("cache lock".into()))?;
            for ((i, k), v) in missing.into_iter().zip(vs) {
                if memo.insert(k, v.clone()).is_none() && prefix.is_empty() {
                    mt.push((k, texts[i].to_string()));
                }
                out[i] = Some(v);
            }
        }
        out.into_iter()
            .map(|v| v.ok_or_else(|| EmbedError("the embedder returned too few vectors".into())))
            .collect()
    }
}

/// The parity of the table with the real embedder on sample texts.
#[derive(Debug, Clone)]
pub struct Parity {
    pub n: usize,
    pub min_cos: f64,
    pub mean_cos: f64,
    pub worst_bytes: usize,
}

impl Parity {
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({"n": self.n, "min_cosine": self.min_cos, "mean_cosine": self.mean_cos, "worst_text_bytes": self.worst_bytes})
    }
}

/// Embeds `samples` with the real embedder and compares them with the table's vectors.
pub fn parity(inner: &dyn Embedder, table: &EmbeddingTable, samples: &[(&str, Purpose)]) -> Result<Parity, String> {
    let mut cos = Vec::new();
    let mut worst = (f64::INFINITY, 0usize);
    for (text, purpose) in samples {
        let Some(want) = table.get(text) else { continue };
        let got = inner.embed(*purpose, &[text]).map_err(|e| e.to_string())?;
        let got = got.first().ok_or("no vector")?;
        if got.len() != want.len() {
            return Err(format!("dimension mismatch: {} vs {}", got.len(), want.len()));
        }
        let dot: f64 = got.iter().zip(want).map(|(a, b)| f64::from(*a) * f64::from(*b)).sum();
        let na: f64 = got.iter().map(|a| f64::from(*a).powi(2)).sum::<f64>().sqrt();
        let nb: f64 = want.iter().map(|b| f64::from(*b).powi(2)).sum::<f64>().sqrt();
        let c = dot / (na * nb);
        if c < worst.0 {
            worst = (c, text.len());
        }
        cos.push(c);
    }
    if cos.is_empty() {
        return Err("no sample text is in the table".into());
    }
    Ok(Parity {
        n: cos.len(),
        min_cos: worst.0,
        mean_cos: cos.iter().sum::<f64>() / cos.len() as f64,
        worst_bytes: worst.1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake embedder: a vector from the text's length, counting calls.
    struct Fake {
        spec: EmbeddingSpaceSpec,
        calls: AtomicU64,
    }

    impl Embedder for Fake {
        fn space(&self) -> &EmbeddingSpaceSpec {
            &self.spec
        }
        fn max_batch(&self) -> usize {
            4
        }
        fn state(&self) -> EmbedderState {
            EmbedderState::Ready
        }
        fn embed(&self, _: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
            self.calls.fetch_add(texts.len() as u64, Ordering::Relaxed);
            Ok(texts.iter().map(|t| vec![t.len() as f32, 1.0]).collect())
        }
    }

    #[test]
    fn table_hits_misses_and_memo() {
        let dir = crate::backends::TempDir::new("lme-cache").unwrap();
        let (j, f) = (dir.path.join("t.jsonl"), dir.path.join("t.f32"));
        std::fs::write(&j, "{\"text\": \"known\"}\n{\"text\": \"also known\"}\n").unwrap();
        let v: Vec<u8> = [7.0f32, 0.0, 9.0, 0.0].iter().flat_map(|x| x.to_le_bytes()).collect();
        std::fs::write(&f, v).unwrap();
        let table = EmbeddingTable::load(&[(&j, &f)], 2).unwrap();
        assert_eq!(table.get("also known"), Some(&[9.0, 0.0][..]));
        let fake = Arc::new(Fake {
            spec: EmbeddingSpaceSpec {
                model: "fake".into(),
                weights_hash: "0".repeat(64),
                dims: 2,
                pooling: "cls".into(),
                query_prefix: String::new(),
                doc_prefix: String::new(),
                max_tokens: 512,
                code_center: vec![0.0, 0.0],
            },
            calls: AtomicU64::new(0),
        });
        let c = CachingEmbedder::new(fake.clone(), table);
        let out = c.embed(Purpose::Document, &["known", "new text", "new text"]).unwrap();
        assert_eq!(out, vec![vec![7.0, 0.0], vec![8.0, 1.0], vec![8.0, 1.0]]);
        assert_eq!(fake.calls.load(Ordering::Relaxed), 2, "both misses of one batch go to the embedder");
        let again = c.embed(Purpose::Query, &["new text"]).unwrap();
        assert_eq!(again, vec![vec![8.0, 1.0]]);
        assert_eq!(fake.calls.load(Ordering::Relaxed), 2, "a memoized miss is not embedded again");
        assert_eq!(c.queries.memo_hits.load(Ordering::Relaxed), 1);
        assert_eq!(c.documents.table_hits.load(Ordering::Relaxed), 1);
        let saved = c.save_misses(&dir.path.join("misses")).unwrap();
        assert_eq!(saved, 1);
        let t2 = EmbeddingTable::load(&[(&dir.path.join("misses.jsonl"), &dir.path.join("misses.f32"))], 2).unwrap();
        assert_eq!(t2.get("new text"), Some(&[8.0, 1.0][..]));
        let p = parity(fake.as_ref(), &t2, &[("new text", Purpose::Document)]).unwrap();
        assert!((p.min_cos - 1.0).abs() < 1e-12);
    }
}
