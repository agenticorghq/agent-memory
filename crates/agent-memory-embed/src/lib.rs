//! agent-memory-embed: the embedder of server and CLI §9, decided by spike S-2. Our ModernBERT
//! port on candle (f32; not `candle-transformers`), the safe `pread` loader (no mmap, no
//! `unsafe`), the HF tokenizer with `fancy-regex` (pinned exactly; the token-id parity test is
//! mandatory), and the model manifest: every file verified by size and blake3 when it loads.
//!
//! Two rayon pools: queries (2 threads) and background encoding (1 thread), so recall never
//! queues behind the pipeline's batches. candle's matrix products split their work by
//! `RAYON_NUM_THREADS` (or the core count) but run the parts on the pool they are called in.
//!
//! The model directory comes from [`EmbedConfig::model_dir`] or the `AGENT_MEMORY_MODEL_DIR`
//! environment variable, or from the content-addressed [`cache`] that [`download`] (feature
//! `download`) fills; [`managed`] runs the model's life in a server (downloading, loading,
//! unloaded after 15 idle minutes). `malloc_trim` after the load needs libc and belongs to
//! `agent-memory-platform` (P0).
#![forbid(unsafe_code)]

pub mod cache;
#[cfg(feature = "download")]
pub mod download;
pub mod granite;
pub mod managed;
pub mod manifest;
pub mod rerank;
pub mod stfile;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_memory_core::ports::{EmbedError, Embedder, EmbedderState, EmbeddingSpaceSpec, Purpose, QueryCut};
use candle_core::{DType, Device};
use tokenizers::{Tokenizer, TruncationParams};

pub use manifest::{Manifest, GRANITE_R2, RERANK_BEST, RERANK_FAST};

/// The environment variable naming the model directory.
pub const MODEL_DIR_ENV: &str = "AGENT_MEMORY_MODEL_DIR";

/// `AGENT_MEMORY_REQUIRE_MODEL=1`: tests and the bench fail when the model is missing instead of
/// skipping what needs it.
pub const REQUIRE_MODEL_ENV: &str = "AGENT_MEMORY_REQUIRE_MODEL";

/// Whether `AGENT_MEMORY_REQUIRE_MODEL` asks for the model.
pub fn model_required() -> bool {
    std::env::var(REQUIRE_MODEL_ENV).is_ok_and(|v| !v.is_empty() && v != "0")
}

/// The model directory for tests and the bench: `AGENT_MEMORY_MODEL_DIR`, a relative path taken
/// from `root` (the workspace root: `cargo test` runs each crate in its own directory), else
/// `default` (relative to `root`). `Err` says why there is no usable model there.
pub fn locate_model(root: &Path, default: Option<&Path>) -> Result<PathBuf, String> {
    let (dir, from) = match std::env::var_os(MODEL_DIR_ENV) {
        Some(v) if !v.is_empty() => (PathBuf::from(v), MODEL_DIR_ENV),
        _ => match default {
            Some(d) => (d.to_path_buf(), "the default model directory"),
            None => return Err(format!("{MODEL_DIR_ENV} is not set")),
        },
    };
    let dir = if dir.is_relative() { root.join(dir) } else { dir };
    let weights = dir.join("model.safetensors");
    if weights.is_file() {
        Ok(dir)
    } else {
        Err(format!("{from} names {}, which holds no model.safetensors", dir.display()))
    }
}

/// For tests: the model directory, or `None` after a `SKIPPED: <reason>` line written straight to
/// the process's stderr (the test harness captures `eprintln!` of passing tests, so a skip would
/// otherwise pass silently). With `AGENT_MEMORY_REQUIRE_MODEL=1` a missing model panics.
pub fn model_or_skip(root: &Path, default: Option<&Path>, what: &str) -> Option<PathBuf> {
    match locate_model(root, default) {
        Ok(d) => Some(d),
        Err(reason) => {
            if model_required() {
                panic!("{what}: the model is required ({REQUIRE_MODEL_ENV}=1) but {reason}");
            }
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "SKIPPED: {what}: {reason} (set {MODEL_DIR_ENV} to the model directory; {REQUIRE_MODEL_ENV}=1 fails instead)"
            );
            None
        }
    }
}

/// How to load the embedder.
#[derive(Debug, Clone)]
pub struct EmbedConfig {
    /// The directory holding the manifest's files; `None`: `AGENT_MEMORY_MODEL_DIR`.
    pub model_dir: Option<PathBuf>,
    pub manifest: Manifest,
    /// Threads of the query pool (server and CLI §9.2: 2).
    pub query_threads: usize,
    /// Threads of the background pool (`embedding.background_threads`: 1).
    pub background_threads: usize,
    /// Texts per forward pass (ingestion §6: background batches of 8 to 32).
    pub max_batch: usize,
}

impl Default for EmbedConfig {
    fn default() -> Self {
        Self {
            model_dir: None,
            manifest: GRANITE_R2,
            query_threads: 2,
            background_threads: 1,
            max_batch: 16,
        }
    }
}

impl EmbedConfig {
    /// The configured directory, else the environment's.
    pub fn resolve_dir(&self) -> Option<PathBuf> {
        self.model_dir
            .clone()
            .or_else(|| std::env::var_os(MODEL_DIR_ENV).map(PathBuf::from))
    }
}

fn e(what: &str, err: impl std::fmt::Display) -> EmbedError {
    EmbedError(format!("{what}: {err}"))
}

/// The loaded model: encoder, tokenizer and pools.
pub struct GraniteEmbedder {
    spec: EmbeddingSpaceSpec,
    model: granite::Granite,
    tokenizer: Tokenizer,
    pad_id: u32,
    max_batch: usize,
    query_pool: rayon::ThreadPool,
    background_pool: rayon::ThreadPool,
}

/// Loads the tokenizer with truncation at `max_len` tokens (special tokens included), no padding.
pub fn load_tokenizer(dir: &Path, max_len: usize) -> Result<Tokenizer, EmbedError> {
    let mut t = Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|x| e("tokenizer.json", x))?;
    t.with_truncation(Some(TruncationParams {
        max_length: max_len,
        ..Default::default()
    }))
    .map_err(|x| e("tokenizer truncation", x))?;
    t.with_padding(None);
    Ok(t)
}

fn pool(threads: usize, name: &'static str) -> Result<rayon::ThreadPool, EmbedError> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .thread_name(move |i| format!("am-embed-{name}-{i}"))
        .build()
        .map_err(|x| e("thread pool", x))
}

impl GraniteEmbedder {
    /// Verifies the model directory against the manifest, then loads the tokenizer and the
    /// encoder.
    pub fn load(cfg: &EmbedConfig) -> Result<GraniteEmbedder, EmbedError> {
        let dir = cfg
            .resolve_dir()
            .ok_or_else(|| EmbedError(format!("no model directory: set {MODEL_DIR_ENV} or embed.model_dir")))?;
        Self::load_from(&dir, cfg)
    }

    pub fn load_from(dir: &Path, cfg: &EmbedConfig) -> Result<GraniteEmbedder, EmbedError> {
        manifest::verify(&cfg.manifest, dir).map_err(|x| e("model verification", x))?;
        Self::load_verified(dir, cfg)
    }

    /// Loads a directory whose files the caller verified against the manifest already (and checked
    /// since that none changed: the managed embedder compares size, mtime and inode on a reload).
    pub fn load_verified(dir: &Path, cfg: &EmbedConfig) -> Result<GraniteEmbedder, EmbedError> {
        let m = &cfg.manifest;
        let config = granite::Config::parse(&std::fs::read(dir.join("config.json")).map_err(|x| e("config.json", x))?)
            .map_err(|x| e("config.json", x))?;
        if config.hidden_size != m.dims as usize || config.pad_token_id != m.pad_id {
            return Err(EmbedError("config.json disagrees with the manifest".into()));
        }
        // Tokenizer JSON decoding constructs a large temporary vocabulary.
        // Let it drop before allocating the resident f32 projection weights.
        let tokenizer = load_tokenizer(dir, m.max_tokens as usize)?;
        let file = Arc::new(stfile::StFile::open(&dir.join(manifest::WEIGHTS)).map_err(|x| e("weights", x))?);
        let model = granite::Granite::load(file, &config, m.max_tokens as usize).map_err(|x| e("model", x))?;
        let weights = m.file(manifest::WEIGHTS).map(|f| f.blake3).unwrap_or_default();
        Ok(GraniteEmbedder {
            spec: EmbeddingSpaceSpec {
                model: m.model.into(),
                weights_hash: weights.into(),
                dims: m.dims,
                pooling: m.pooling.into(),
                query_prefix: m.query_prefix.into(),
                doc_prefix: m.doc_prefix.into(),
                max_tokens: m.max_tokens,
                code_center: m.centre(),
            },
            model,
            tokenizer,
            pad_id: m.pad_id,
            max_batch: cfg.max_batch.max(1),
            query_pool: pool(cfg.query_threads, "query")?,
            background_pool: pool(cfg.background_threads, "bg")?,
        })
    }

    /// Token ids of a text with the special tokens, truncated at the model's limit.
    pub fn token_ids(&self, text: &str) -> Result<Vec<u32>, EmbedError> {
        Ok(self.tokenizer.encode(text, true).map_err(|x| e("tokenize", x))?.get_ids().to_vec())
    }

    /// Embeds token id sequences (one forward pass per `max_batch`), in the calling pool.
    pub fn embed_ids(&self, batch: &[Vec<u32>]) -> Result<Vec<Vec<f32>>, EmbedError> {
        self.run_ids(batch, false)
    }

    fn run_ids(&self, batch: &[Vec<u32>], query: bool) -> Result<Vec<Vec<f32>>, EmbedError> {
        let mut out = Vec::with_capacity(batch.len());
        for chunk in batch.chunks(self.max_batch) {
            let (ids, mask) = granite::pack(chunk, self.pad_id, &Device::Cpu).map_err(|x| e("pack", x))?;
            let t = self.model.forward(&ids, mask.as_ref(), query).map_err(|x| e("forward", x))?;
            out.extend(
                t.to_dtype(DType::F32)
                    .and_then(|t| t.to_vec2::<f32>())
                    .map_err(|x| e("output", x))?,
            );
        }
        Ok(out)
    }
}

impl Embedder for GraniteEmbedder {
    fn space(&self) -> &EmbeddingSpaceSpec {
        &self.spec
    }

    fn max_batch(&self) -> usize {
        self.max_batch
    }

    fn state(&self) -> EmbedderState {
        EmbedderState::Ready
    }

    fn embed(&self, purpose: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let prefix = match purpose {
            Purpose::Query => &self.spec.query_prefix,
            Purpose::Document => &self.spec.doc_prefix,
        };
        let ids = texts
            .iter()
            .map(|t| self.token_ids(&format!("{prefix}{t}")))
            .collect::<Result<Vec<_>, _>>()?;
        let pool = match purpose {
            Purpose::Query => &self.query_pool,
            Purpose::Document => &self.background_pool,
        };
        pool.install(|| self.run_ids(&ids, purpose == Purpose::Query && ids.len() == 1))
    }

    /// The first `cap` tokens of the query (recall §3.5), cut at the tokenizer: the text is those
    /// tokens decoded, and the cache key is the hash of their ids, so two queries that share their
    /// first `cap` tokens share one embedding. A query within the cap is embedded as it is.
    fn query_cut(&self, text: &str, cap: usize) -> QueryCut {
        let cap = cap.clamp(1, 512);
        let enc = match self.tokenizer.encode(text, false) {
            Ok(e) => e,
            Err(_) => {
                let h = blake3::hash(text.as_bytes()).to_hex().to_string();
                return QueryCut {
                    text: text.to_string(),
                    key: h,
                };
            }
        };
        let ids = enc.get_ids();
        let mut hasher = blake3::Hasher::new();
        for id in ids.iter().take(cap) {
            hasher.update(&id.to_le_bytes());
        }
        let key = hasher.finalize().to_hex().to_string();
        if ids.len() <= cap {
            return QueryCut {
                text: text.to_string(),
                key,
            };
        }
        let cut = self
            .tokenizer
            .decode(&ids[..cap], true)
            .unwrap_or_else(|_| text.split_whitespace().take(cap).collect::<Vec<_>>().join(" "));
        QueryCut { text: cut, key }
    }
}
