//! The store manager (storage §7.2): an LRU of open agent stores. The registry decides whether an
//! agent exists and is active; the manager keeps the open handles.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::error::ApiError;
use crate::storage::{AgentId, AgentState, Backend, Millis, RegistryChange, Store, StoreRecord};

/// `stores.last_used_at` is written at most this often per store, and on close (round 14).
pub const TOUCH_EVERY_MS: Millis = 10 * 60 * 1000;

/// An agent's registry record with its open store.
pub type OpenStore = (StoreRecord, Arc<dyn Store>);

struct Entry {
    store: Arc<dyn Store>,
    last: u64,
}

/// Open stores, least recently used evicted beyond `max_open`.
pub struct StoreManager {
    backend: Arc<dyn Backend>,
    max_open: usize,
    open: Mutex<(HashMap<AgentId, Entry>, u64)>,
    /// Per agent: when `last_used_at` was last written, and the latest use since.
    touched: Mutex<HashMap<AgentId, (Millis, Millis)>>,
}

impl StoreManager {
    pub fn new(backend: Arc<dyn Backend>, max_open: usize) -> Self {
        Self {
            backend,
            max_open: max_open.max(1),
            open: Mutex::new((HashMap::new(), 0)),
            touched: Mutex::new(HashMap::new()),
        }
    }

    /// Records a use of an agent's store: the registry's `last_used_at` is written on the first
    /// use, then at most every 10 minutes, and on close.
    pub fn touch(&self, agent: &AgentId, at: Millis) {
        let write = {
            let mut t = self.touched.lock().unwrap_or_else(|e| e.into_inner());
            match t.get_mut(agent) {
                Some((written, last)) => {
                    *last = (*last).max(at);
                    if at - *written >= TOUCH_EVERY_MS {
                        *written = at;
                        true
                    } else {
                        false
                    }
                }
                None => {
                    t.insert(agent.clone(), (at, at));
                    true
                }
            }
        };
        if write {
            let _ = self.backend.registry().apply(RegistryChange::Touch { agent: agent.clone(), at });
        }
    }

    /// Writes the latest use of a store that is closing.
    fn touch_on_close(&self, agent: &AgentId) {
        let last = self.touched.lock().unwrap_or_else(|e| e.into_inner()).remove(agent);
        if let Some((written, last)) = last {
            if last > written {
                let _ = self.backend.registry().apply(RegistryChange::Touch {
                    agent: agent.clone(),
                    at: last,
                });
            }
        }
    }

    pub fn backend(&self) -> &Arc<dyn Backend> {
        &self.backend
    }

    /// The registry record of an agent, if it exists (any state).
    pub fn record(&self, agent: &AgentId) -> Result<Option<StoreRecord>, ApiError> {
        Ok(self.backend.registry().store_by_agent(agent)?)
    }

    /// An active agent's open store; `None` for an unknown or archived agent (callers answer
    /// `not_found`, storage §12).
    pub fn active(&self, agent: &AgentId) -> Result<Option<OpenStore>, ApiError> {
        let Some(rec) = self.record(agent)? else { return Ok(None) };
        if rec.state != AgentState::Active {
            return Ok(None);
        }
        let mut guard = self.open.lock().map_err(|_| ApiError::internal("store manager lock"))?;
        let (map, tick) = &mut *guard;
        *tick += 1;
        if let Some(e) = map.get_mut(agent) {
            e.last = *tick;
            return Ok(Some((rec, e.store.clone())));
        }
        let store = self.backend.open(&rec.id)?;
        if map.len() >= self.max_open {
            // Evict the least recently used idle handle (storage §7.2): a store whose handle is
            // held elsewhere (queued writes, a commit in flight, an open read) is never evicted;
            // with none idle the manager runs over `max_open` until one is.
            let victim = map
                .iter()
                .filter(|(_, e)| Arc::strong_count(&e.store) == 1)
                .min_by_key(|(_, e)| e.last)
                .map(|(k, _)| k.clone());
            if let Some(victim) = victim {
                self.touch_on_close(&victim);
                if let Some(e) = map.remove(&victim) {
                    // SPEC (gap): the closer thread, idle close and the global reader budget of
                    // §7.2 arrive with P1a; E1a checkpoints and closes on the caller's thread.
                    let _ = e.store.close();
                }
            }
        }
        map.insert(
            agent.clone(),
            Entry {
                store: store.clone(),
                last: *tick,
            },
        );
        Ok(Some((rec, store)))
    }

    /// Drops an agent's handle (archive, purge).
    pub fn forget(&self, agent: &AgentId) {
        self.touch_on_close(agent);
        if let Ok(mut guard) = self.open.lock() {
            if let Some(e) = guard.0.remove(agent) {
                let _ = e.store.close();
            }
        }
    }

    pub fn open_count(&self) -> usize {
        self.open.lock().map(|g| g.0.len()).unwrap_or(0)
    }
}
