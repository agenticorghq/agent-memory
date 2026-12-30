//! The curator's life in a server: loaded by the first background job that needs it, and unloaded when idle.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::ports::{Choice, CuratorAction, EmbedError, ExistingMemoryView, MemoryCurator, Reading, Said};

use crate::curator::{ce, find_gguf, Kept, LocalSlmCurator};
use crate::idle::IdleModel;

/// Environment variable overriding `[curator] unload_after_minutes` (`0` = keep permanently loaded).
pub const CURATOR_UNLOAD_MINUTES_ENV: &str = "AGENT_MEMORY_CURATOR_UNLOAD_MINUTES";

/// Default idle duration before [`ManagedCurator`] releases its GGUF weights back to the OS
/// (matches `ManagedEmbedder`'s 15-minute idle policy).
pub const DEFAULT_UNLOAD_AFTER: Duration = Duration::from_secs(15 * 60);

/// Lifecycle wrapper around [`LocalSlmCurator`] with lazy loading and idle unloading, mirroring
/// [`crate::managed::ManagedEmbedder`].
///
/// - When `unload_after > 0` (default 15 minutes): validates model files at startup without
///   allocating weights (`state() == "unloaded"`), loads single-flight on first `reconcile()`,
///   and releases weights back to the OS once idle with zero in-flight calls.
/// - When `unload_after == 0`: eagerly loads the weights that every conversation needs at startup and keeps them permanently warm.
pub struct ManagedCurator {
    model: IdleModel<dyn MemoryCurator>,
}

impl ManagedCurator {
    /// Validates the GGUF curator directory on disk and configures lazy/idle-unload lifecycle.
    /// When `unload_after` is zero, loads the model eagerly at startup and never auto-unloads.
    /// The threads that work in the background call `yields` first: a server lowers their priority there.
    pub fn open(dir: PathBuf, max_new_tokens: usize, threads: usize, yields: fn(), unload_after: Duration) -> Result<Self, EmbedError> {
        let gguf = find_gguf(&dir)?;
        crate::gguf::Gguf::open(&gguf).map_err(|e| ce("gguf", format!("{}: {e}", gguf.display())))?;
        let tok = dir.join("tokenizer.json");
        let tok_file = std::fs::File::open(&tok).map_err(|e| ce("tokenizer.json", format!("{}: {e}", tok.display())))?;
        serde_json::from_reader::<_, serde::de::IgnoredAny>(std::io::BufReader::new(tok_file))
            .map_err(|e| ce("tokenizer.json", format!("{}: {e}", tok.display())))?;
        let kept = Kept::default();
        Self::open_with_loader(unload_after, move || {
            let loaded = LocalSlmCurator::load_with(&dir, max_new_tokens, threads, yields, &kept)?;
            Ok(Arc::new(loaded) as Arc<dyn MemoryCurator>)
        })
    }

    /// Constructs a [`ManagedCurator`] backed by a custom loader closure (used by [`Self::open`]
    /// and deterministic lifecycle unit tests).
    pub fn open_with_loader<F>(unload_after: Duration, loader: F) -> Result<Self, EmbedError>
    where
        F: Fn() -> Result<Arc<dyn MemoryCurator>, EmbedError> + Send + Sync + 'static,
    {
        Ok(Self {
            model: IdleModel::new(unload_after, loader)?,
        })
    }

    /// Configured idle timeout (`Duration::ZERO` means stay permanently loaded).
    pub fn unload_after(&self) -> Duration {
        self.model.unload_after()
    }

    /// Whether the curator weights are currently resident in memory.
    pub fn is_loaded(&self) -> bool {
        self.model.is_loaded()
    }

    /// Number of times the model has been loaded (initial load + reloads after idle unload).
    pub fn loads(&self) -> u64 {
        self.model.loads()
    }

    /// Number of times the model has been unloaded due to idleness.
    pub fn unloads(&self) -> u64 {
        self.model.unloads()
    }

    /// Unloads resident weights when no call is in flight and at least `idle` has elapsed since
    /// the last call completed. Returns `true` if weights were dropped.
    pub fn unload_if_idle_for(&self, idle: Duration) -> bool {
        self.model.unload_if_idle_for(idle)
    }
}

impl MemoryCurator for ManagedCurator {
    fn ready(&self) -> bool {
        true
    }

    fn state(&self) -> &'static str {
        self.model.residency()
    }

    fn unload_if_idle(&self) -> bool {
        self.model.unload_if_idle()
    }

    /// The model does. Loading it can fail for a while.
    fn repeats_itself(&self) -> bool {
        self.model.residency() == "ready"
    }

    fn reconcile(&self, observation: &str, existing: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        self.model.acquire().map_err(|e| e.to_string())?.reconcile(observation, existing)
    }

    /// Every [`LocalSlmCurator`] answers so: asking it would load the model.
    fn writes(&self) -> bool {
        false
    }

    fn read(&self, said: &[Said<'_>]) -> Result<Option<Vec<Reading>>, String> {
        if said.is_empty() {
            return Ok(Some(vec![]));
        }
        self.model.acquire().map_err(|e| e.to_string())?.read(said)
    }

    fn outdated(&self, said: &str, older: &[&str]) -> Result<Option<Vec<f32>>, String> {
        self.model.acquire().map_err(|e| e.to_string())?.outdated(said, older)
    }

    fn warm(&self) {
        // A failed load is reported by the call that needs the model.
        if let Ok(model) = self.model.acquire() {
            model.warm();
        }
    }

    fn choose(&self, observation: &str, existing: &[ExistingMemoryView], until: Instant) -> Result<Option<Choice>, String> {
        self.model
            .acquire()
            .map_err(|e| e.to_string())?
            .choose(observation, existing, until)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Barrier;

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
        let err = ManagedCurator::open(PathBuf::from("/nonexistent-curator-dir"), 128, 2, || (), DEFAULT_UNLOAD_AFTER)
            .err()
            .expect("missing directory must fail fast");
        assert!(err.0.contains("no GGUF model file"), "{err}");
    }
}
