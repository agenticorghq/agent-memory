//! The verifier's life in a server: always in memory when reads need it, or loaded by the first
//! background job and unloaded when idle (`[recall] verifier_unload_after_minutes`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::ports::{EmbedError, Relation, Verifier, VerifierScores};

use crate::deep::DeepVerifier;
use crate::idle::IdleModel;
use crate::manifest::GRANITE_R2;
use crate::quant::WeightQuant;
use crate::verifier::BertVerifier;

/// Overrides `recall.verifier_unload_after_minutes` (`0` keeps the verifier in memory).
pub const VERIFIER_UNLOAD_MINUTES_ENV: &str = "AGENT_MEMORY_VERIFIER_UNLOAD_MINUTES";

/// Idle time before the verifier unloads when reads do not use it.
pub const DEFAULT_UNLOAD_AFTER: Duration = Duration::from_secs(15 * 60);

pub struct ManagedVerifier {
    model: Arc<IdleModel<dyn Verifier>>,
    /// Reads the best memories again.
    second: Option<Box<ManagedVerifier>>,
}

impl ManagedVerifier {
    /// Checks the model directory. With `unload_after` zero the model also loads now and stays.
    pub fn open(dir: PathBuf, max_len: usize, threads: usize, quant: WeightQuant, unload_after: Duration) -> Result<Self, EmbedError> {
        BertVerifier::check_dir(&dir)?;
        Self::with_loader(unload_after, move || {
            Ok(Arc::new(BertVerifier::load(&dir, max_len, threads, quant)?) as Arc<dyn Verifier>)
        })
    }

    /// The deeper verifier in `dir`, which also needs the files of the embedder. While those are not
    /// there yet (a new server fetches them), it loads later, by the first read after they are.
    pub fn open_deep(
        dir: PathBuf,
        embedder: PathBuf,
        threads: usize,
        quant: WeightQuant,
        unload_after: Duration,
    ) -> Result<Self, EmbedError> {
        DeepVerifier::check_dir(&dir)?;
        let later = unload_after.is_zero() && GRANITE_R2.files.iter().any(|f| !embedder.join(f.name).is_file());
        Self::with_loader(if later { Duration::MAX } else { unload_after }, move || {
            Ok(Arc::new(DeepVerifier::load(&dir, &embedder, threads, quant)?) as Arc<dyn Verifier>)
        })
    }

    pub fn with_loader(
        unload_after: Duration,
        loader: impl Fn() -> Result<Arc<dyn Verifier>, EmbedError> + Send + Sync + 'static,
    ) -> Result<Self, EmbedError> {
        Ok(Self {
            model: Arc::new(IdleModel::new(unload_after, loader)?),
            second: None,
        })
    }

    /// Adds a deeper verifier, which reads the best memories again ([`Verifier::deeper`]).
    pub fn with_second(mut self, second: ManagedVerifier) -> Self {
        self.second = Some(Box::new(second));
        self
    }

    pub fn is_loaded(&self) -> bool {
        self.model.is_loaded()
    }

    /// Loads the model on a thread of its own, unless that is going on already or failed a short time ago.
    fn load_beside(&self) -> Result<(), EmbedError> {
        if let Some(e) = self.model.recent_failure() {
            return Err(e);
        }
        if !self.model.busy() {
            let model = self.model.clone();
            std::thread::Builder::new()
                .name("am-verify-load".into())
                .spawn(move || drop(model.acquire()))
                .map_err(|e| EmbedError(format!("verifier load thread: {e}")))?;
        }
        Ok(())
    }

    /// Times the model was loaded, reloads included.
    pub fn loads(&self) -> u64 {
        self.model.loads()
    }
}

impl Verifier for ManagedVerifier {
    /// True while unloaded too: background work reloads the model when it needs it.
    fn ready(&self) -> bool {
        true
    }

    fn state(&self) -> &'static str {
        self.model.residency()
    }

    fn unload_if_idle(&self) -> bool {
        let second = self.second.as_ref().is_some_and(|v| v.unload_if_idle());
        self.model.unload_if_idle() || second
    }

    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        self.model.acquire()?.verify(pairs)
    }

    fn relate(&self, pairs: &[(&str, &str)]) -> Result<Option<Vec<Relation>>, EmbedError> {
        self.model.acquire()?.relate(pairs)
    }

    /// A read does not wait about a second for a load: it goes on without the verifier
    /// (`verifier_late`) while the model loads for the next one.
    fn verify_within(&self, pairs: &[(&str, &str)], max_wait: Duration) -> Result<Option<Vec<VerifierScores>>, EmbedError> {
        if let Some(model) = self.model.loaded() {
            return model.verify_within(pairs, max_wait);
        }
        self.load_beside()?;
        Ok(None)
    }

    /// Unlike a read, a save is rare, so it waits for the load, as long as it may.
    fn relate_within(&self, pairs: &[(&str, &str)], max_wait: Duration) -> Result<Option<Vec<Relation>>, EmbedError> {
        let until = Instant::now() + max_wait;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if let Some(model) = self.model.loaded() {
                return model.relate_within(pairs, left);
            }
            if left.is_zero() {
                return Ok(None);
            }
            self.load_beside()?;
            std::thread::sleep(left.min(Duration::from_millis(5)));
        }
    }

    fn deeper(&self) -> Option<&dyn Verifier> {
        self.second.as_deref().map(|v| v as &dyn Verifier)
    }

    /// True while unloaded too: being asked is what loads the model.
    fn reads_intent(&self) -> bool {
        self.model.loaded().is_none_or(|m| m.reads_intent())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Stub;

    impl Verifier for Stub {
        fn ready(&self) -> bool {
            true
        }

        fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
            Ok(vec![VerifierScores::default(); pairs.len()])
        }

        fn relate(&self, pairs: &[(&str, &str)]) -> Result<Option<Vec<Relation>>, EmbedError> {
            Ok(Some(vec![Relation::default(); pairs.len()]))
        }
    }

    fn slow_stub(unload_after: Duration, started: Arc<AtomicUsize>) -> ManagedVerifier {
        ManagedVerifier::with_loader(unload_after, move || {
            started.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(30));
            Ok(Arc::new(Stub) as Arc<dyn Verifier>)
        })
        .unwrap()
    }

    #[test]
    fn loads_once_for_concurrent_callers_unloads_when_idle_and_reloads() {
        let started = Arc::new(AtomicUsize::new(0));
        let v = slow_stub(Duration::from_millis(20), started.clone());
        assert!(v.ready() && !v.is_loaded());
        assert_eq!((v.state(), started.load(Ordering::SeqCst)), ("unloaded", 0));
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| assert_eq!(v.verify(&[("a", "b")]).unwrap().len(), 1));
            }
        });
        assert_eq!((v.state(), v.loads(), started.load(Ordering::SeqCst)), ("ready", 1, 1));
        std::thread::sleep(Duration::from_millis(30));
        assert!(v.unload_if_idle());
        assert!(!v.unload_if_idle() && !v.is_loaded());
        v.verify(&[("a", "b")]).unwrap();
        assert_eq!(v.loads(), 2);
    }

    #[test]
    fn a_read_does_not_wait_for_the_load() {
        let v = slow_stub(Duration::from_secs(60), Arc::default());
        assert!(v.verify_within(&[("a", "b")], Duration::from_millis(5)).unwrap().is_none());
        // The load goes on: `verify` waits for that one instead of starting another.
        v.verify(&[("a", "b")]).unwrap();
        assert_eq!(v.verify_within(&[("a", "b")], Duration::from_millis(5)).unwrap().unwrap().len(), 1);
        assert_eq!(v.loads(), 1);
    }

    #[test]
    fn a_save_waits_for_the_load_but_not_for_ever() {
        let v = slow_stub(Duration::from_secs(60), Arc::default());
        assert!(v.relate_within(&[("a", "b")], Duration::from_millis(1)).unwrap().is_none());
        assert_eq!(v.relate_within(&[("a", "b")], Duration::from_secs(5)).unwrap().unwrap().len(), 1);
        assert_eq!(v.loads(), 1);
    }

    /// Recall asks only a verifier that can tell, so one that is out of memory must not say no: nothing
    /// would load it again for queries without a question mark.
    #[test]
    fn a_query_without_a_question_mark_loads_it_again() {
        let v = slow_stub(Duration::from_secs(60), Arc::default());
        assert!(v.reads_intent());
        assert!(v
            .verify_within(&[("where is it", "[intent]")], Duration::from_millis(5))
            .unwrap()
            .is_none());
        v.verify(&[("a", "b")]).unwrap();
        // The stub was never trained for that, and now it can say so.
        assert!(!v.reads_intent());
        assert_eq!(v.loads(), 1);
    }

    #[test]
    fn a_failed_load_is_reported_and_not_tried_by_every_call() {
        let tried = Arc::new(AtomicUsize::new(0));
        let counter = tried.clone();
        let v = ManagedVerifier::with_loader(Duration::from_secs(60), move || {
            counter.fetch_add(1, Ordering::SeqCst);
            Err(EmbedError("truncated weights".into()))
        })
        .unwrap();
        assert_eq!(v.state(), "unloaded");
        for _ in 0..3 {
            assert!(v.verify(&[("a", "b")]).unwrap_err().0.contains("truncated"));
            assert!(v.verify_within(&[("a", "b")], Duration::from_millis(5)).is_err());
        }
        assert_eq!((v.state(), tried.load(Ordering::SeqCst)), ("failed", 1));
    }

    #[test]
    fn a_zero_timeout_loads_at_once_and_stays() {
        let v = slow_stub(Duration::ZERO, Arc::default());
        assert!(v.is_loaded());
        std::thread::sleep(Duration::from_millis(5));
        assert!(!v.unload_if_idle() && v.is_loaded());
    }

    #[test]
    fn the_deeper_one_unloads_when_idle_too() {
        let first = slow_stub(Duration::from_millis(20), Arc::default());
        assert!(first.deeper().is_none());
        let started = Arc::new(AtomicUsize::new(0));
        let v = first.with_second(slow_stub(Duration::from_millis(20), started.clone()));
        let deeper = v.deeper().unwrap();
        assert!(deeper.verify_within(&[("a", "b")], Duration::from_millis(5)).unwrap().is_none());
        deeper.verify(&[("a", "b")]).unwrap();
        assert_eq!((v.is_loaded(), deeper.state(), started.load(Ordering::SeqCst)), (false, "ready", 1));
        std::thread::sleep(Duration::from_millis(30));
        assert!(v.unload_if_idle());
        assert_eq!(v.deeper().unwrap().state(), "unloaded");
    }

    #[test]
    fn a_missing_directory_fails_at_startup() {
        let e = ManagedVerifier::open("/nonexistent".into(), 160, 1, WeightQuant::Int8, DEFAULT_UNLOAD_AFTER).err();
        assert!(e.unwrap().0.contains("config.json"));
    }
}
