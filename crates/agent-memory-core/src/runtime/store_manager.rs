//! The store manager (storage §7.2): an LRU of open agent stores. The registry decides whether an
//! agent exists and is active; the manager keeps the open handles.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::error::ApiError;
use crate::storage::{AgentId, AgentState, Backend, Store, StoreRecord};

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
}

impl StoreManager {
    pub fn new(backend: Arc<dyn Backend>, max_open: usize) -> Self {
        Self {
            backend,
            max_open: max_open.max(1),
            open: Mutex::new((HashMap::new(), 0)),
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
            // Evict the least recently used handle; a lane in flight holds its own handle.
            if let Some(victim) = map.iter().min_by_key(|(_, e)| e.last).map(|(k, _)| k.clone()) {
                if let Some(e) = map.remove(&victim) {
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
