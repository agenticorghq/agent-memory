//! The cross-encoders of recall §3.7 (round 28): two slots the engine holds from the start, filled
//! in the background. Each model comes from a configured directory (`recall.rerank_model_dir`,
//! `recall.rerank_best_model_dir`, loaded as is), else from the model cache (`<data root>/models`),
//! downloaded at its pinned revision when `embedding.download = "auto"` and verified by size and
//! blake3 before it loads. The fast model is fetched first, so recall reranks within its budget as
//! soon as possible; until a slot is filled recall uses the other one or reports
//! `rerank_unavailable`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use agent_memory_embed::cache::ModelCache;
use agent_memory_embed::download::{self, Options};
use agent_memory_embed::rerank::{BertReranker, ManagedReranker};
use agent_memory_embed::Manifest;

use crate::model::{DownloadMode, ModelsConfig};

/// Threads each cross-encoder scores on.
const THREADS: usize = 2;

/// One slot: the model, where it may come from and what fills it.
pub struct Slot {
    pub manifest: &'static Manifest,
    pub dir: Option<PathBuf>,
    pub target: Arc<ManagedReranker>,
}

/// The loader thread; [`RerankLoader::stop`] cancels a download in progress.
pub struct RerankLoader {
    cancel: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl RerankLoader {
    /// Starts filling the slots in order. `models`: the managed-model settings (download mode,
    /// mirrors, backoff); `None` loads configured directories and installed models only.
    pub fn start(slots: Vec<Slot>, cache_root: PathBuf, models: Option<ModelsConfig>) -> RerankLoader {
        let cancel = Arc::new(AtomicBool::new(false));
        let c = cancel.clone();
        let thread = std::thread::Builder::new()
            .name("rerank-loader".into())
            .spawn(move || {
                let cache = ModelCache::new(cache_root);
                for s in slots {
                    if c.load(Ordering::Relaxed) {
                        return;
                    }
                    match fill(&s, &cache, models.as_ref(), &c) {
                        Ok(r) => s.target.set(r),
                        Err(e) => eprintln!("agent-memoryd: cross-encoder {}: {e}", s.manifest.model),
                    }
                }
            })
            .ok();
        RerankLoader {
            cancel,
            thread: Mutex::new(thread),
        }
    }

    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.lock().ok().and_then(|mut t| t.take()) {
            let _ = t.join();
        }
    }
}

fn fill(s: &Slot, cache: &ModelCache, models: Option<&ModelsConfig>, cancel: &AtomicBool) -> Result<BertReranker, String> {
    let m = s.manifest;
    if let Some(d) = &s.dir {
        return BertReranker::load(d, m.max_tokens as usize, THREADS).map_err(|e| e.0);
    }
    if !cache.is_installed(m) {
        let Some(mc) = models.filter(|mc| mc.download == DownloadMode::Auto) else {
            return Err("not installed and downloads are off".into());
        };
        let mut o = Options::default();
        if !mc.mirrors.is_empty() {
            o.mirrors = mc.mirrors.clone();
        }
        o.backoff = mc.backoff;
        download::download(m, cache, &o, &mut |_| {}, cancel).map_err(|e| e.to_string())?;
    }
    BertReranker::load_pinned(m, &cache.dir_for(m), THREADS).map_err(|e| e.0)
}
