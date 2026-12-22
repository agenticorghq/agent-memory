//! A model that loads on first use and gives its memory back when idle: the lifecycle that the
//! curator and the verifier share.

use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use agent_memory_core::ports::EmbedError;

type Loader<T> = Box<dyn Fn() -> Result<Arc<T>, EmbedError> + Send + Sync>;

struct State<T: ?Sized> {
    loaded: Option<Arc<T>>,
    last_use: Instant,
    in_flight: usize,
    loads: u64,
    unloads: u64,
}

pub(crate) struct IdleModel<T: ?Sized> {
    unload_after: Duration,
    loader: Loader<T>,
    state: Mutex<State<T>>,
    /// One load or unload at a time. Lock order: `gate`, then `state`.
    gate: Mutex<()>,
}

/// A loaded model in use: it cannot be unloaded until this is dropped.
pub(crate) struct InUse<'a, T: ?Sized> {
    owner: &'a IdleModel<T>,
    model: Arc<T>,
}

impl<T: ?Sized> Deref for InUse<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.model
    }
}

impl<T: ?Sized> Drop for InUse<'_, T> {
    fn drop(&mut self) {
        let mut s = self.owner.state();
        s.in_flight = s.in_flight.saturating_sub(1);
        s.last_use = Instant::now();
    }
}

impl<T: ?Sized> IdleModel<T> {
    /// With `unload_after` zero the model loads now and stays; otherwise it loads on first use.
    pub(crate) fn new(
        unload_after: Duration,
        loader: impl Fn() -> Result<Arc<T>, EmbedError> + Send + Sync + 'static,
    ) -> Result<Self, EmbedError> {
        let loaded = if unload_after.is_zero() { Some(loader()?) } else { None };
        Ok(Self {
            unload_after,
            loader: Box::new(loader),
            state: Mutex::new(State {
                loads: u64::from(loaded.is_some()),
                loaded,
                last_use: Instant::now(),
                in_flight: 0,
                unloads: 0,
            }),
            gate: Mutex::new(()),
        })
    }

    fn state(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn unload_after(&self) -> Duration {
        self.unload_after
    }

    pub(crate) fn is_loaded(&self) -> bool {
        self.state().loaded.is_some()
    }

    /// `ready` or `unloaded`, as `Status` reports it.
    pub(crate) fn residency(&self) -> &'static str {
        if self.is_loaded() {
            "ready"
        } else {
            "unloaded"
        }
    }

    pub(crate) fn loads(&self) -> u64 {
        self.state().loads
    }

    pub(crate) fn unloads(&self) -> u64 {
        self.state().unloads
    }

    /// The model if it is in memory now.
    pub(crate) fn loaded(&self) -> Option<InUse<'_, T>> {
        let mut s = self.state();
        let model = s.loaded.clone()?;
        s.in_flight += 1;
        s.last_use = Instant::now();
        drop(s);
        Some(InUse { owner: self, model })
    }

    /// The model, loaded first if needed. Concurrent callers wait for one load.
    pub(crate) fn acquire(&self) -> Result<InUse<'_, T>, EmbedError> {
        if let Some(m) = self.loaded() {
            return Ok(m);
        }
        let _gate = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = self.loaded() {
            return Ok(m);
        }
        let model = (self.loader)()?;
        let mut s = self.state();
        s.loaded = Some(model.clone());
        s.loads += 1;
        s.in_flight += 1;
        s.last_use = Instant::now();
        drop(s);
        Ok(InUse { owner: self, model })
    }

    /// Drops the model if nothing uses it and nothing did for `idle`. A zero `idle` never does.
    pub(crate) fn unload_if_idle_for(&self, idle: Duration) -> bool {
        if idle.is_zero() {
            return false;
        }
        let Ok(_gate) = self.gate.try_lock() else {
            return false;
        };
        let mut s = self.state();
        if s.in_flight > 0 || s.last_use.elapsed() < idle {
            return false;
        }
        let model = s.loaded.take();
        s.unloads += u64::from(model.is_some());
        drop(s);
        // The weights are freed outside the lock.
        model.is_some()
    }

    pub(crate) fn unload_if_idle(&self) -> bool {
        self.unload_if_idle_for(self.unload_after)
    }
}
