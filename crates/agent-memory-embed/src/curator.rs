//! Local pure-Rust CPU [`MemoryCurator`] powered by a fine-tuned quantized Qwen2.5 GGUF SLM.
//!
//! Runs strictly off-path in background consolidation or explicit `reconcile_observation`, using
//! a dedicated bounded rayon thread pool (`am-curator-*`) and a pre-computed system-prompt KV
//! prefix cache so live `Remember`, `Capture`, and `Recall` experience `0.0 ms` overhead.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_memory_core::ports::{CuratorAction, EmbedError, ExistingMemoryView, MemoryCurator};
use agent_memory_core::write::curator_protocol::{format_user_prompt, parse_actions, SYSTEM_PROMPT};
use tokenizers::Tokenizer;

use crate::qwen_gguf::{KvCache, QwenGguf};

/// Environment variable pointing at a local quantized Curator GGUF model directory.
pub const CURATOR_DIR_ENV: &str = "AGENT_MEMORY_CURATOR_DIR";

/// Environment variable overriding `[curator] unload_after_minutes` (`0` = keep permanently loaded).
pub const CURATOR_UNLOAD_MINUTES_ENV: &str = "AGENT_MEMORY_CURATOR_UNLOAD_MINUTES";

/// Default idle duration before [`ManagedCurator`] releases its GGUF weights back to the OS
/// (matches `ManagedEmbedder`'s 15-minute idle policy).
pub const DEFAULT_UNLOAD_AFTER: Duration = Duration::from_secs(15 * 60);

/// Default maximum new JSON tokens generated per curation call.
pub const DEFAULT_MAX_NEW_TOKENS: usize = 192;

/// Default maximum total context sequence length (system prefix + existing + observation + output).
pub const DEFAULT_MAX_SEQ: usize = 1536;

fn ce(what: &str, err: impl std::fmt::Display) -> EmbedError {
    EmbedError(format!("curator {what}: {err}"))
}

fn find_gguf(dir: &Path) -> Result<PathBuf, EmbedError> {
    for name in ["model.gguf", "curator.gguf", "model-q4_0.gguf", "model-q8_0.gguf"] {
        let p = dir.join(name);
        if p.is_file() {
            return Ok(p);
        }
    }
    Err(EmbedError(format!(
        "no GGUF model file found in {} (expected model.gguf)",
        dir.display()
    )))
}

/// Pure-Rust CPU local SLM implementing [`MemoryCurator`] with system-prompt KV prefix caching.
pub struct LocalSlmCurator {
    model: QwenGguf,
    tokenizer: Tokenizer,
    system_kv: KvCache,
    stop_ids: Vec<u32>,
    max_new_tokens: usize,
    pool: rayon::ThreadPool,
    gate: Mutex<()>,
}

impl LocalSlmCurator {
    /// Loads a quantized Qwen2.5 Curator directory (`model.gguf` + `tokenizer.json`) onto CPU and
    /// pre-computes the shared system-prompt KV cache once.
    pub fn load(dir: &Path, max_new_tokens: usize, threads: usize) -> Result<Self, EmbedError> {
        let gguf = find_gguf(dir)?;
        let tokenizer = Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e| ce("tokenizer.json", e))?;
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads.clamp(1, 8))
            .thread_name(|i| format!("am-curator-{i}"))
            .build()
            .map_err(|e| ce("thread pool", e))?;
        let model = QwenGguf::load(&gguf, DEFAULT_MAX_SEQ).map_err(|e| ce("gguf load", e))?;

        let mut stop_ids = model.config().eos_token_ids.clone();
        for tok in ["<|im_end|>", "<|endoftext|>"] {
            if let Some(id) = tokenizer.token_to_id(tok) {
                if !stop_ids.contains(&id) {
                    stop_ids.push(id);
                }
            }
        }

        // Pre-compute the constant ChatML system prefix KV cache once so every curation call
        // skips prefilling the system instructions (~40-50% prefill speedup for ~4 MB RAM).
        let sys_prompt = format!("<|im_start|>system\n{SYSTEM_PROMPT}<|im_end|>\n<|im_start|>user\n");
        let sys_ids = tokenizer
            .encode(sys_prompt, false)
            .map_err(|e| ce("system tokenize", e))?
            .get_ids()
            .to_vec();
        let mut system_kv = model.new_cache();
        pool.install(|| model.forward(&sys_ids, &mut system_kv))
            .map_err(|e| ce("system prefill", e))?;

        Ok(Self {
            model,
            tokenizer,
            system_kv,
            stop_ids,
            max_new_tokens: max_new_tokens.clamp(16, 512),
            pool,
            gate: Mutex::new(()),
        })
    }

    /// Runs greedy deterministic JSON generation for `(observation, existing)` on CPU.
    /// Returns `(raw_json, prompt_tokens, generated_tokens)`.
    pub fn generate_json(&self, observation: &str, existing: &[ExistingMemoryView]) -> Result<(String, usize, usize), EmbedError> {
        let user = format_user_prompt(observation, existing);
        let suffix = format!("{user}<|im_end|>\n<|im_start|>assistant\n");
        let mut user_ids = self
            .tokenizer
            .encode(suffix, false)
            .map_err(|e| ce("user tokenize", e))?
            .get_ids()
            .to_vec();

        // Guard sequence budget cleanly: truncate long user inputs if needed while preserving EOS/turn tail.
        let sys_len = self.system_kv.seq_len();
        let max_user = DEFAULT_MAX_SEQ.saturating_sub(sys_len + self.max_new_tokens + 8);
        if user_ids.len() > max_user && max_user > 32 {
            let tail_keep = 24;
            let head_keep = max_user - tail_keep;
            let mut trimmed = Vec::with_capacity(max_user);
            trimmed.extend_from_slice(&user_ids[..head_keep]);
            trimmed.extend_from_slice(&user_ids[user_ids.len() - tail_keep..]);
            user_ids = trimmed;
        }
        let prompt_tokens = user_ids.len();

        let _guard = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        let generated = self.pool.install(|| -> Result<Vec<u32>, EmbedError> {
            let mut kv = self.system_kv.clone();
            let logits = self.model.forward(&user_ids, &mut kv).map_err(|e| ce("prefill", e))?;
            let mut next = QwenGguf::argmax(&logits).map_err(|e| ce("argmax", e))?;
            let mut out = Vec::with_capacity(self.max_new_tokens);

            for _ in 0..self.max_new_tokens {
                if self.stop_ids.contains(&next) {
                    break;
                }
                out.push(next);
                // Early exit once the generated JSON object closes cleanly.
                if out.len() >= 4 {
                    if let Ok(partial) = self.tokenizer.decode(&out, true) {
                        if json_object_complete(&partial) {
                            break;
                        }
                    }
                }
                let logits = self.model.forward(&[next], &mut kv).map_err(|e| ce("decode", e))?;
                next = QwenGguf::argmax(&logits).map_err(|e| ce("argmax", e))?;
            }
            Ok(out)
        })?;

        let raw = self.tokenizer.decode(&generated, true).map_err(|e| ce("decode text", e))?;
        Ok((raw, prompt_tokens, generated.len()))
    }
}

impl MemoryCurator for LocalSlmCurator {
    fn ready(&self) -> bool {
        true
    }

    fn state(&self) -> &'static str {
        "ready"
    }

    fn reconcile(&self, observation: &str, existing: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        let (raw, _, _) = self.generate_json(observation, existing).map_err(|e| e.to_string())?;
        parse_actions(&raw)
    }
}

type CuratorLoader = Box<dyn Fn() -> Result<Arc<dyn MemoryCurator>, EmbedError> + Send + Sync>;

struct ManagedState {
    loaded: Option<Arc<dyn MemoryCurator>>,
    last_use: Instant,
    in_flight: usize,
    loads: u64,
    unloads: u64,
}

/// Lifecycle wrapper around [`LocalSlmCurator`] with lazy loading and idle unloading, mirroring
/// [`crate::managed::ManagedEmbedder`].
///
/// - When `unload_after > 0` (default 15 minutes): validates model files at startup without
///   allocating weights (`state() == "unloaded"`), loads single-flight on first `reconcile()`,
///   and releases weights back to the OS once idle with zero in-flight calls.
/// - When `unload_after == 0`: eagerly loads weights at startup and keeps them permanently warm.
pub struct ManagedCurator {
    unload_after: Duration,
    loader: CuratorLoader,
    inner: Mutex<ManagedState>,
    /// Single-flight guard for loading/unloading; lock order is always `load_gate` -> `inner`.
    load_gate: Mutex<()>,
}

struct InFlightGuard<'a>(&'a ManagedCurator);

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        let mut g = self.0.lock_inner();
        g.in_flight = g.in_flight.saturating_sub(1);
        g.last_use = Instant::now();
    }
}

impl ManagedCurator {
    /// Validates the GGUF curator directory on disk and configures lazy/idle-unload lifecycle.
    /// When `unload_after` is zero, loads the model eagerly at startup and never auto-unloads.
    pub fn open(dir: PathBuf, max_new_tokens: usize, threads: usize, unload_after: Duration) -> Result<Self, EmbedError> {
        let _ = find_gguf(&dir)?;
        let tok = dir.join("tokenizer.json");
        if !tok.is_file() {
            return Err(ce("tokenizer.json", format!("missing {}", tok.display())));
        }
        Self::open_with_loader(unload_after, move || {
            let loaded = LocalSlmCurator::load(&dir, max_new_tokens, threads)?;
            Ok(Arc::new(loaded) as Arc<dyn MemoryCurator>)
        })
    }

    /// Constructs a [`ManagedCurator`] backed by a custom loader closure (used by [`Self::open`]
    /// and deterministic lifecycle unit tests).
    pub fn open_with_loader<F>(unload_after: Duration, loader: F) -> Result<Self, EmbedError>
    where
        F: Fn() -> Result<Arc<dyn MemoryCurator>, EmbedError> + Send + Sync + 'static,
    {
        let (loaded, loads) = if unload_after.is_zero() { (Some(loader()?), 1) } else { (None, 0) };
        Ok(Self {
            unload_after,
            loader: Box::new(loader),
            inner: Mutex::new(ManagedState {
                loaded,
                last_use: Instant::now(),
                in_flight: 0,
                loads,
                unloads: 0,
            }),
            load_gate: Mutex::new(()),
        })
    }

    fn lock_inner(&self) -> std::sync::MutexGuard<'_, ManagedState> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Configured idle timeout (`Duration::ZERO` means stay permanently loaded).
    pub fn unload_after(&self) -> Duration {
        self.unload_after
    }

    /// Whether the curator weights are currently resident in memory.
    pub fn is_loaded(&self) -> bool {
        self.lock_inner().loaded.is_some()
    }

    /// Number of times the model has been loaded (initial load + reloads after idle unload).
    pub fn loads(&self) -> u64 {
        self.lock_inner().loads
    }

    /// Number of times the model has been unloaded due to idleness.
    pub fn unloads(&self) -> u64 {
        self.lock_inner().unloads
    }

    /// Unloads resident weights when no call is in flight and at least `idle` has elapsed since
    /// the last call completed. Returns `true` if weights were dropped.
    pub fn unload_if_idle_for(&self, idle: Duration) -> bool {
        if idle.is_zero() {
            return false;
        }
        let Ok(_gate) = self.load_gate.try_lock() else {
            return false;
        };
        let dropped = {
            let mut g = self.lock_inner();
            if g.in_flight == 0 && g.loaded.is_some() && g.last_use.elapsed() >= idle {
                g.unloads += 1;
                g.loaded.take()
            } else {
                None
            }
        };
        let released = dropped.is_some();
        drop(dropped);
        released
    }

    fn acquire(&self) -> Result<(Arc<dyn MemoryCurator>, InFlightGuard<'_>), EmbedError> {
        {
            let mut g = self.lock_inner();
            if let Some(c) = g.loaded.clone() {
                g.in_flight += 1;
                g.last_use = Instant::now();
                return Ok((c, InFlightGuard(self)));
            }
        }
        let _gate = self.load_gate.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut g = self.lock_inner();
            if let Some(c) = g.loaded.clone() {
                g.in_flight += 1;
                g.last_use = Instant::now();
                return Ok((c, InFlightGuard(self)));
            }
        }
        let fresh = (self.loader)()?;
        let mut g = self.lock_inner();
        g.loaded = Some(fresh.clone());
        g.loads += 1;
        g.in_flight += 1;
        g.last_use = Instant::now();
        Ok((fresh, InFlightGuard(self)))
    }
}

impl MemoryCurator for ManagedCurator {
    fn ready(&self) -> bool {
        true
    }

    fn state(&self) -> &'static str {
        if self.is_loaded() {
            "ready"
        } else {
            "unloaded"
        }
    }

    fn unload_if_idle(&self) -> bool {
        self.unload_if_idle_for(self.unload_after)
    }

    fn reconcile(&self, observation: &str, existing: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        let (curator, _guard) = self.acquire().map_err(|e| e.to_string())?;
        curator.reconcile(observation, existing)
    }
}

/// Returns true as soon as `s` contains a balanced top-level `{ ... }` JSON object.
fn json_object_complete(s: &str) -> bool {
    let bytes = s.as_bytes();
    let Some(start) = bytes.iter().position(|&b| b == b'{') else {
        return false;
    };
    let mut depth = 0usize;
    let mut in_str = false;
    let mut esc = false;
    for &b in &bytes[start..] {
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Barrier;

    #[test]
    fn detects_complete_json_objects_with_braces_in_strings() {
        assert!(!json_object_complete(r#"{"actions":[{"text":"hi"#));
        assert!(!json_object_complete(r#"{"actions":[{"text":"}"#));
        assert!(json_object_complete(r#"{"actions":[]}"#));
        assert!(json_object_complete(r#"{"actions":[{"text":"a } b"}]}"#));
    }

    struct StubCurator {
        drops: Arc<AtomicUsize>,
        calls: Arc<AtomicUsize>,
        enter: Option<Arc<Barrier>>,
        release: Option<Arc<Barrier>>,
    }

    impl Drop for StubCurator {
        fn drop(&mut self) {
            self.drops.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl MemoryCurator for StubCurator {
        fn reconcile(&self, _observation: &str, _existing: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(b) = &self.enter {
                b.wait();
            }
            if let Some(b) = &self.release {
                b.wait();
            }
            Ok(Vec::new())
        }
    }

    #[test]
    fn managed_curator_lazy_loads_unloads_when_idle_and_reloads_on_demand() {
        let drops = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let (d, c) = (drops.clone(), calls.clone());
        let managed = ManagedCurator::open_with_loader(Duration::from_millis(30), move || {
            Ok(Arc::new(StubCurator {
                drops: d.clone(),
                calls: c.clone(),
                enter: None,
                release: None,
            }) as Arc<dyn MemoryCurator>)
        })
        .unwrap();

        // Starts unloaded (zero weights in RAM) yet reports ready() == true so callers wake it.
        assert!(managed.ready());
        assert!(!managed.is_loaded());
        assert_eq!(managed.state(), "unloaded");
        assert_eq!(managed.loads(), 0);

        // First reconcile lazily loads and runs.
        assert_eq!(managed.reconcile("obs 1", &[]).unwrap(), Vec::new());
        assert!(managed.is_loaded());
        assert_eq!(managed.state(), "ready");
        assert_eq!(managed.loads(), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Before idle timeout expires, stays loaded.
        assert!(!managed.unload_if_idle_for(Duration::from_secs(60)));
        assert!(managed.is_loaded());
        assert_eq!(drops.load(Ordering::SeqCst), 0);

        // After idle timeout, unloads and actually drops the underlying instance.
        std::thread::sleep(Duration::from_millis(45));
        assert!(managed.unload_if_idle());
        assert!(!managed.is_loaded());
        assert_eq!(managed.state(), "unloaded");
        assert_eq!(managed.unloads(), 1);
        assert_eq!(drops.load(Ordering::SeqCst), 1);

        // Next reconcile seamlessly reloads on demand.
        assert_eq!(managed.reconcile("obs 2", &[]).unwrap(), Vec::new());
        assert!(managed.is_loaded());
        assert_eq!(managed.state(), "ready");
        assert_eq!(managed.loads(), 2);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn managed_curator_zero_timeout_loads_eagerly_and_never_unloads() {
        let drops = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let (d, c) = (drops.clone(), calls.clone());
        let managed = ManagedCurator::open_with_loader(Duration::ZERO, move || {
            Ok(Arc::new(StubCurator {
                drops: d.clone(),
                calls: c.clone(),
                enter: None,
                release: None,
            }) as Arc<dyn MemoryCurator>)
        })
        .unwrap();

        assert!(managed.is_loaded());
        assert_eq!(managed.state(), "ready");
        assert_eq!(managed.loads(), 1);
        assert!(!managed.unload_if_idle());
        assert!(managed.is_loaded());
        assert_eq!(drops.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn managed_curator_never_unloads_while_reconcile_is_in_flight() {
        let drops = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let enter = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let (d, c, e, r) = (drops.clone(), calls.clone(), enter.clone(), release.clone());
        let managed = Arc::new(
            ManagedCurator::open_with_loader(Duration::from_millis(10), move || {
                Ok(Arc::new(StubCurator {
                    drops: d.clone(),
                    calls: c.clone(),
                    enter: Some(e.clone()),
                    release: Some(r.clone()),
                }) as Arc<dyn MemoryCurator>)
            })
            .unwrap(),
        );

        let m_bg = managed.clone();
        let handle = std::thread::spawn(move || m_bg.reconcile("slow obs", &[]).unwrap());
        enter.wait();
        std::thread::sleep(Duration::from_millis(25));
        // Even though elapsed > timeout, reconcile is still in flight so unload MUST refuse.
        assert!(!managed.unload_if_idle());
        assert!(managed.is_loaded());
        assert_eq!(drops.load(Ordering::SeqCst), 0);

        release.wait();
        handle.join().unwrap();

        std::thread::sleep(Duration::from_millis(25));
        assert!(managed.unload_if_idle());
        assert!(!managed.is_loaded());
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn managed_curator_open_validates_missing_files_before_lazy_start() {
        let err = ManagedCurator::open(PathBuf::from("/nonexistent-curator-dir"), 128, 2, DEFAULT_UNLOAD_AFTER)
            .err()
            .expect("missing directory must fail fast");
        assert!(err.0.contains("no GGUF model file"), "{err}");
    }
}
