//! The model's life in a running server (server and CLI §6.3, §9.3): missing, downloading,
//! loading, ready, unloaded after 15 minutes without embedding work and reloaded on the next
//! request. [`ManagedEmbedder`] implements the core's `Embedder` port over it, so the engine sees one
//! embedder whose `state()` is honest: `Downloading { done, total }`, `Loading`, `Ready`, `Failed`.
//!
//! An unloaded model reports `Ready`: the first request after the unload reloads it from the cache
//! on its own thread (verify and load, about a second), as the section describes, so recall never
//! has to know.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_memory_core::ports::{EmbedError, Embedder, EmbedderState, EmbeddingSpaceSpec, Purpose, QueryCut};

use crate::cache::ModelCache;
use crate::{EmbedConfig, GraniteEmbedder};

/// The model stays loaded this long without embedding work (§6.3).
pub const UNLOAD_AFTER: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    /// Not in the cache and nothing is fetching it (`download = "manual"`, or not started).
    Missing,
    Downloading {
        done: u64,
        total: u64,
    },
    /// Verifying and loading.
    Loading,
    /// Loaded, or unloaded and loadable from the cache.
    Ready,
    Failed(String),
}

struct Inner {
    phase: Phase,
    loaded: Option<Arc<GraniteEmbedder>>,
    last_use: Instant,
    /// The directory the model loads from.
    dir: Option<PathBuf>,
    loads: u64,
    /// Size, mtime and inode of every file when the model last verified, so that a reload after
    /// an unload skips re-hashing 220 MB when nothing changed (the cache directory is `0500`).
    stamp: Option<Vec<(u64, i64, u64)>>,
}

/// An embedder that loads, unloads and reloads its model.
pub struct ManagedEmbedder {
    cfg: EmbedConfig,
    spec: EmbeddingSpaceSpec,
    inner: Mutex<Inner>,
    /// One reload at a time: concurrent requests after an unload wait for the same load.
    reload: Mutex<()>,
}

/// `(size, mtime, inode)` of every manifest file in `dir`; `None` when one is missing.
fn stamp_of(dir: &std::path::Path, cfg: &EmbedConfig) -> Option<Vec<(u64, i64, u64)>> {
    use std::os::unix::fs::MetadataExt;
    cfg.manifest
        .files
        .iter()
        .map(|f| {
            std::fs::metadata(dir.join(f.name))
                .ok()
                .map(|m| (m.len(), m.mtime_nsec() + m.mtime() * 1_000_000_000, m.ino()))
        })
        .collect()
}

fn spec_of(cfg: &EmbedConfig) -> EmbeddingSpaceSpec {
    let m = &cfg.manifest;
    EmbeddingSpaceSpec {
        model: m.model.into(),
        weights_hash: m.file(crate::manifest::WEIGHTS).map(|f| f.blake3).unwrap_or_default().into(),
        dims: m.dims,
        pooling: m.pooling.into(),
        query_prefix: m.query_prefix.into(),
        doc_prefix: m.doc_prefix.into(),
        max_tokens: m.max_tokens,
        code_center: m.centre(),
    }
}

impl ManagedEmbedder {
    /// A managed embedder with the model not yet present.
    pub fn new(cfg: EmbedConfig) -> Arc<ManagedEmbedder> {
        let spec = spec_of(&cfg);
        Arc::new(ManagedEmbedder {
            cfg,
            spec,
            inner: Mutex::new(Inner {
                phase: Phase::Missing,
                loaded: None,
                last_use: Instant::now(),
                dir: None,
                loads: 0,
                stamp: None,
            }),
            reload: Mutex::new(()),
        })
    }

    fn g(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The download is running: `done` of `total` bytes.
    pub fn set_downloading(&self, done: u64, total: u64) {
        let mut g = self.g();
        if g.loaded.is_none() {
            g.phase = Phase::Downloading { done, total };
        }
    }

    /// The model is not in the cache and nothing is fetching it.
    pub fn set_missing(&self) {
        let mut g = self.g();
        if g.loaded.is_none() {
            g.phase = Phase::Missing;
        }
    }

    pub fn set_failed(&self, why: impl Into<String>) {
        let mut g = self.g();
        if g.loaded.is_none() {
            g.phase = Phase::Failed(why.into());
        }
    }

    /// Verifies and loads the model from the cache (state `Loading` meanwhile). Idempotent.
    pub fn load_from_cache(&self, cache: &ModelCache) -> Result<(), EmbedError> {
        let dir = cache.dir_for(&self.cfg.manifest);
        self.load_dir(dir)
    }

    /// Verifies and loads the model from a directory.
    pub fn load_dir(&self, dir: PathBuf) -> Result<(), EmbedError> {
        self.load_inner(dir, true)
    }

    /// `show`: report `Loading` meanwhile (a first load); a reload after an unload stays `Ready`.
    fn load_inner(&self, dir: PathBuf, show: bool) -> Result<(), EmbedError> {
        {
            let mut g = self.g();
            if g.loaded.is_some() {
                return Ok(());
            }
            if show {
                g.phase = Phase::Loading;
            }
            g.dir = Some(dir.clone());
        }
        let now_stamp = stamp_of(&dir, &self.cfg);
        let unchanged = {
            let g = self.g();
            now_stamp.is_some() && g.stamp == now_stamp
        };
        let loaded = if unchanged {
            GraniteEmbedder::load_verified(&dir, &self.cfg)
        } else {
            GraniteEmbedder::load_from(&dir, &self.cfg)
        };
        match loaded {
            Ok(e) => {
                let mut g = self.g();
                g.stamp = now_stamp;
                g.loaded = Some(Arc::new(e));
                g.phase = Phase::Ready;
                g.last_use = Instant::now();
                g.loads += 1;
                Ok(())
            }
            Err(e) => {
                self.g().phase = Phase::Failed(e.0.clone());
                Err(e)
            }
        }
    }

    /// Unloads the model when no embedding work ran for `idle`. Returns whether it unloaded.
    pub fn unload_if_idle(&self, idle: Duration) -> bool {
        let mut g = self.g();
        if g.loaded.is_some() && g.last_use.elapsed() >= idle {
            g.loaded = None;
            // Still `Ready`: the next request reloads it from the cache.
            return true;
        }
        false
    }

    /// Whether the weights are in memory now.
    pub fn is_loaded(&self) -> bool {
        self.g().loaded.is_some()
    }

    /// How many times the model has been loaded (a reload after an unload counts).
    pub fn loads(&self) -> u64 {
        self.g().loads
    }

    /// The model in memory, reloading it first when it was unloaded.
    fn model(&self) -> Result<Arc<GraniteEmbedder>, EmbedError> {
        let dir = {
            let mut g = self.g();
            if let Some(m) = g.loaded.clone() {
                g.last_use = Instant::now();
                return Ok(m);
            }
            match (&g.phase, g.dir.clone()) {
                (Phase::Ready, Some(dir)) => dir,
                (Phase::Downloading { .. }, _) => return Err(EmbedError("the model is downloading".into())),
                (Phase::Loading, _) => return Err(EmbedError("the model is loading".into())),
                (Phase::Failed(why), _) => return Err(EmbedError(format!("the model failed: {why}"))),
                _ => return Err(EmbedError("the model is not installed".into())),
            }
        };
        // Reload: a request after the unload pays for it (verify and load, about a second).
        let _one = self.reload.lock().unwrap_or_else(|e| e.into_inner());
        self.load_inner(dir, false)?;
        let mut g = self.g();
        g.last_use = Instant::now();
        g.loaded.clone().ok_or_else(|| EmbedError("the model did not load".into()))
    }

    /// A status line: `ready`, `downloading 84/220 MB`, `loading`, `missing`, `failed: ...`.
    pub fn status_line(&self) -> String {
        match &self.g().phase {
            Phase::Missing => "missing".into(),
            Phase::Downloading { done, total } => format!("downloading {}/{} MB", done >> 20, total >> 20),
            Phase::Loading => "loading".into(),
            Phase::Ready => "ready".into(),
            Phase::Failed(why) => format!("failed: {why}"),
        }
    }

    /// Scores `(query, memory)` pairs using the managed Granite encoder plus a runtime LoRA
    /// [`crate::second_stage::SecondStageAdapter`], reloading the encoder on demand if unloaded.
    pub fn score_second_stage(
        &self,
        adapter: &Arc<crate::second_stage::SecondStageAdapter>,
        pairs: &[(&str, &str)],
    ) -> Result<Vec<f32>, EmbedError> {
        self.model()?.score_second_stage(adapter, pairs)
    }
}

impl Embedder for ManagedEmbedder {
    fn space(&self) -> &EmbeddingSpaceSpec {
        &self.spec
    }

    fn max_batch(&self) -> usize {
        self.cfg.max_batch.max(1)
    }

    fn state(&self) -> EmbedderState {
        match &self.g().phase {
            Phase::Missing => EmbedderState::Missing,
            Phase::Downloading { done, total } => EmbedderState::Downloading {
                done: *done,
                total: *total,
            },
            Phase::Loading => EmbedderState::Loading,
            Phase::Ready => EmbedderState::Ready,
            Phase::Failed(why) => EmbedderState::Failed(why.clone()),
        }
    }

    fn embed(&self, purpose: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        self.model()?.embed(purpose, texts)
    }

    fn query_cut(&self, text: &str, cap: usize) -> QueryCut {
        if let Some(m) = self.g().loaded.clone() {
            return m.query_cut(text, cap);
        }
        // Unloaded fallback (never blocks to reload on the cut path): bound both whitespace words
        // and UTF-8 bytes so code/JSON/URL tokens cannot expand into hundreds of BPE tokens.
        let max_words = cap.max(1);
        let max_bytes = max_words.saturating_mul(8).max(64);
        let mut out = String::new();
        for word in text.split_whitespace().take(max_words) {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(word);
            if out.len() >= max_bytes {
                let mut end = max_bytes.min(out.len());
                while end > 0 && !out.is_char_boundary(end) {
                    end -= 1;
                }
                out.truncate(end);
                break;
            }
        }
        let key = blake3::hash(out.as_bytes()).to_hex().to_string();
        QueryCut { text: out, key }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unloaded_query_cut_bounds_long_code_words_without_reloading() {
        let managed = ManagedEmbedder::new(EmbedConfig::default());
        let long_code = (0..40)
            .map(|i| format!("/very/long/repository/path/module_{i}/component_handler_impl_v2.rs"))
            .collect::<Vec<_>>()
            .join(" ");
        let cut = managed.query_cut(&long_code, 32);
        assert!(cut.text.len() <= 256, "expected <= 256 bytes, got {}", cut.text.len());
        assert!(!managed.is_loaded(), "query_cut must not trigger a synchronous model reload");
        assert_eq!(managed.loads(), 0);
    }
}
