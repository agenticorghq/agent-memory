//! agent-memory-embed: the embedder of server and CLI §9, decided by spike S-2. Our ModernBERT
//! port on candle (f32; not `candle-transformers`), the safe `pread` loader (no mmap, no
//! `unsafe`), the HF tokenizer with `fancy-regex` (pinned exactly; the token-id parity test is
//! mandatory), and the model manifest: every file verified by size and blake3 when it loads.
//!
//! Two crews of threads ([`crew`]): queries (one per core, up to 4) and background encoding (1), so recall never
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
mod crew;
pub mod curator;
pub mod deep;
#[cfg(feature = "download")]
pub mod download;
mod gate;
mod gguf;
pub mod granite;
mod idle;
pub mod managed;
pub mod managed_curator;
pub mod managed_verifier;
pub mod manifest;
mod outdated;
mod pieces;
pub mod quant;
pub mod qwen_gguf;
mod readout;
mod relation;
pub mod second_stage;
pub mod stfile;
pub mod verifier;
mod word_emb;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use agent_memory_core::ports::{EmbedError, Embedder, EmbedderState, EmbeddingSpaceSpec, Purpose, QueryCut};
use tokenizers::models::{bpe::BPE, unigram::Unigram};
use tokenizers::{DecoderWrapper, NormalizerWrapper, PostProcessorWrapper, PreTokenizerWrapper};
use tokenizers::{Tokenizer, TokenizerImpl, TruncationParams};

use crew::Crew;

pub use granite::short::simd_f32_lanes;
pub use manifest::{Manifest, CURATOR_0_5B_V2_Q8, CURATOR_0_5B_V3_Q8, GRANITE_R2, VERIFIER_V5, VERIFIER_V5_MULTILINGUAL};
pub use quant::WeightQuant;

/// The blake3 hash of a file, read in pieces.
pub(crate) fn hash_file(path: &Path) -> std::io::Result<blake3::Hash> {
    let mut hasher = blake3::Hasher::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut hasher)?;
    Ok(hasher.finalize())
}

/// Size, mtime and inode of a file, which stay the same as long as nobody changes or replaces it.
pub(crate) type Stamp = (u64, i64, u64);

pub(crate) fn stamp(path: &Path) -> std::io::Result<Stamp> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(path)?;
    Ok((m.len(), m.mtime_nsec() + m.mtime() * 1_000_000_000, m.ino()))
}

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

/// Threads that share the model work of a read: every core, up to 4.
pub fn read_threads() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get().min(4))
}

/// How to load the embedder.
#[derive(Debug, Clone)]
pub struct EmbedConfig {
    /// The directory holding the manifest's files; `None`: `AGENT_MEMORY_MODEL_DIR`.
    pub model_dir: Option<PathBuf>,
    pub manifest: Manifest,
    /// Threads that share a query's embedding.
    pub query_threads: usize,
    /// Threads that share a background batch (`embedding.background_threads`: 1).
    pub background_threads: usize,
    /// Texts per forward pass (ingestion §6: background batches of 8 to 32).
    pub max_batch: usize,
    /// How the encoder's linear weights are held (`embedding.quant`).
    pub quant: WeightQuant,
}

impl Default for EmbedConfig {
    fn default() -> Self {
        Self {
            model_dir: None,
            manifest: GRANITE_R2,
            query_threads: read_threads(),
            background_threads: 1,
            max_batch: 16,
            quant: WeightQuant::from_env(),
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
    model: Arc<granite::Granite>,
    tokenizer: Arc<Tokenizer>,
    cls_id: u32,
    sep_id: u32,
    max_batch: usize,
    query_crew: Crew,
    background_crew: Crew,
}

/// The library's tokenizer with a vocabulary of the kind `M`.
pub(crate) type With<M> = TokenizerImpl<M, NormalizerWrapper, PreTokenizerWrapper, PostProcessorWrapper, DecoderWrapper>;

/// Reads `tokenizer.json`. Told which kind of vocabulary to expect, the library reads it in one go. When it has to
/// find out by itself it takes the whole file apart twice more, which is half the time.
pub(crate) fn read_tokenizer(dir: &Path) -> Result<Tokenizer, EmbedError> {
    let text = std::fs::read_to_string(dir.join("tokenizer.json")).map_err(|x| e("tokenizer.json", x))?;
    // The kind comes before the vocabulary, so a wrong guess costs nothing.
    let pieces = || text.parse::<With<Unigram>>().map(Tokenizer::from);
    let known = text.parse::<With<BPE>>().map(Tokenizer::from).or_else(|_| pieces());
    known.or_else(|_| text.parse()).map_err(|x| e("tokenizer.json", x))
}

/// Loads the tokenizer with truncation at `max_len` tokens (special tokens included), no padding.
pub fn load_tokenizer(dir: &Path, max_len: usize) -> Result<Tokenizer, EmbedError> {
    let mut t = read_tokenizer(dir)?;
    t.with_truncation(Some(TruncationParams {
        max_length: max_len,
        ..Default::default()
    }))
    .map_err(|x| e("tokenizer truncation", x))?;
    t.with_padding(None);
    Ok(t)
}

/// [`load_tokenizer`] for the models that read with the embedder's vocabulary: the one that is in memory already,
/// if there is one for this directory.
pub(crate) fn shared_tokenizer(dir: &Path, max_len: usize) -> Result<Arc<Tokenizer>, EmbedError> {
    static LAST: Mutex<Option<(PathBuf, usize, Weak<Tokenizer>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((of, len, tokenizer)) = &*last {
        if let Some(tokenizer) = tokenizer.upgrade().filter(|_| of == dir && *len == max_len) {
            return Ok(tokenizer);
        }
    }
    let tokenizer = Arc::new(load_tokenizer(dir, max_len)?);
    *last = Some((dir.to_path_buf(), max_len, Arc::downgrade(&tokenizer)));
    Ok(tokenizer)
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
        // Let it drop before allocating the resident packed projection weights.
        let tokenizer = shared_tokenizer(dir, m.max_tokens as usize)?;
        let query_crew = Crew::new(cfg.query_threads, "am-embed-query").map_err(|x| e("threads", x))?;
        let background_crew = Crew::new(cfg.background_threads, "am-embed-bg").map_err(|x| e("threads", x))?;
        let file = Arc::new(stfile::StFile::open(&dir.join(manifest::WEIGHTS)).map_err(|x| e("weights", x))?);
        // Load sequentially on the calling thread so packed weights stay on one allocator arena.
        let model = granite::Granite::load(&file, file.clone(), &config, m.max_tokens as usize, cfg.quant).map_err(|x| e("model", x))?;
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
            model: Arc::new(model),
            tokenizer,
            cls_id: m.cls_id,
            sep_id: m.sep_id,
            max_batch: cfg.max_batch.max(1),
            query_crew,
            background_crew,
        })
    }

    /// Token ids of a text with the special tokens, truncated at the model's limit.
    pub fn token_ids(&self, text: &str) -> Result<Vec<u32>, EmbedError> {
        Ok(self.tokenizer.encode(text, true).map_err(|x| e("tokenize", x))?.get_ids().to_vec())
    }

    /// Embeds token id sequences in ragged batches of `max_batch`, as documents are.
    pub fn embed_ids(&self, batch: &[Vec<u32>]) -> Result<Vec<Vec<f32>>, EmbedError> {
        self.encode(batch, &self.background_crew)
    }

    /// Validates that `adapter` matches the loaded Granite model dimensions and depth.
    pub(crate) fn validate_second_stage_adapter(&self, adapter: &second_stage::SecondStageAdapter) -> Result<(), EmbedError> {
        self.model.validate_adapter(adapter).map_err(|x| e("second_stage", x))
    }

    /// Scores `(query, memory)` pairs using the shared Granite encoder plus a runtime LoRA
    /// [`second_stage::SecondStageAdapter`], without mutating embedding weights.
    pub fn score_second_stage(
        &self,
        adapter: &Arc<second_stage::SecondStageAdapter>,
        pairs: &[(&str, &str)],
    ) -> Result<Vec<f32>, EmbedError> {
        if pairs.is_empty() {
            return Ok(Vec::new());
        }
        let max_len = adapter.max_tokens.min(self.model.max_len).max(4);
        let q_cap = adapter.query_max_tokens.min(max_len - 3).max(1);
        let mut seqs: Vec<Vec<u32>> = Vec::with_capacity(pairs.len());
        for &(q, m) in pairs {
            let q_enc = self.tokenizer.encode(q, false).map_err(|x| e("tokenize query", x))?;
            let m_enc = self.tokenizer.encode(m, false).map_err(|x| e("tokenize memory", x))?;
            let q_ids = q_enc.get_ids();
            let q_len = q_ids.len().min(q_cap);
            let m_cap = max_len.saturating_sub(3 + q_len);
            let m_ids = m_enc.get_ids();
            let m_len = m_ids.len().min(m_cap);
            let mut ids = Vec::with_capacity(3 + q_len + m_len);
            ids.push(self.cls_id);
            ids.extend_from_slice(&q_ids[..q_len]);
            ids.push(self.sep_id);
            ids.extend_from_slice(&m_ids[..m_len]);
            ids.push(self.sep_id);
            seqs.push(ids);
        }
        let mut out = Vec::with_capacity(seqs.len());
        for chunk in seqs.chunks(self.max_batch) {
            let slices: Vec<&[u32]> = chunk.iter().map(Vec::as_slice).collect();
            out.extend(
                self.model
                    .score_batch_with_adapter(&slices, adapter, &self.query_crew)
                    .map_err(|x| e("second_stage forward", x))?,
            );
        }
        Ok(out)
    }

    fn encode(&self, batch: &[Vec<u32>], crew: &Crew) -> Result<Vec<Vec<f32>>, EmbedError> {
        let mut out = Vec::with_capacity(batch.len());
        for chunk in batch.chunks(self.max_batch) {
            let slices: Vec<&[u32]> = chunk.iter().map(Vec::as_slice).collect();
            out.extend(self.model.embed_batch(&slices, crew).map_err(|x| e("forward", x))?);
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
            .map(|t| {
                if prefix.is_empty() {
                    self.token_ids(t)
                } else {
                    self.token_ids(&format!("{prefix}{t}"))
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        match purpose {
            Purpose::Query => self.encode(&ids, &self.query_crew),
            Purpose::Document => self.encode(&ids, &self.background_crew),
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The short way to read a tokenizer gives what the library's own way gives, for every kind of vocabulary.
    #[test]
    fn a_tokenizer_is_read_like_the_library_reads_it() {
        let dir = std::env::temp_dir().join(format!("am-read-tokenizer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let models = [
            r#"{"type":"BPE","dropout":null,"unk_token":null,"continuing_subword_prefix":null,"end_of_word_suffix":null,"fuse_unk":false,"byte_fallback":false,"vocab":{"a":0,"b":1,"ab":2},"merges":["a b"]}"#,
            r#"{"type":"Unigram","unk_id":0,"vocab":[["?",0.0],["ab",-1.0],["b",-2.5]],"byte_fallback":false}"#,
            r#"{"type":"WordLevel","vocab":{"?":0,"abb":1},"unk_token":"?"}"#,
        ];
        for model in models {
            let text = format!(
                r#"{{"version":"1.0","truncation":null,"padding":null,"added_tokens":[{{"id":3,"content":"<s>","single_word":false,"lstrip":false,"rstrip":false,"normalized":false,"special":true}}],"normalizer":{{"type":"Lowercase"}},"pre_tokenizer":{{"type":"Whitespace"}},"post_processor":null,"decoder":null,"model":{model}}}"#
            );
            std::fs::write(dir.join("tokenizer.json"), &text).unwrap();
            let (ours, theirs) = (read_tokenizer(&dir).unwrap(), text.parse::<Tokenizer>().unwrap());
            assert_eq!(ours.to_string(false).unwrap(), theirs.to_string(false).unwrap());
            let ids = |t: &Tokenizer| t.encode("<s>ABB b", true).unwrap().get_ids().to_vec();
            assert_eq!(ids(&ours), ids(&theirs), "{model}");
        }
        std::fs::write(dir.join("tokenizer.json"), "{").unwrap();
        assert!(read_tokenizer(&dir).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn models_of_one_directory_share_a_tokenizer_while_one_holds_it() {
        let root = std::env::temp_dir().join(format!("am-shared-tokenizer-{}", std::process::id()));
        let dirs = [root.join("a"), root.join("b")];
        for dir in &dirs {
            std::fs::create_dir_all(dir).unwrap();
            let words = tokenizers::models::wordlevel::WordLevel::default();
            Tokenizer::new(words).save(dir.join("tokenizer.json"), false).unwrap();
        }
        let first = shared_tokenizer(&dirs[0], 32).unwrap();
        assert!(Arc::ptr_eq(&first, &shared_tokenizer(&dirs[0], 32).unwrap()));
        assert!(!Arc::ptr_eq(&first, &shared_tokenizer(&dirs[0], 16).unwrap()), "another length");
        assert!(!Arc::ptr_eq(&first, &shared_tokenizer(&dirs[1], 32).unwrap()), "another directory");
        std::fs::remove_dir_all(&root).unwrap();
        assert!(shared_tokenizer(&dirs[0], 32).is_err());
    }
}
