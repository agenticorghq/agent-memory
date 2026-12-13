//! The memory backend (storage §9): state in ordered maps behind one lock per agent store; reads
//! take a consistent snapshot (an `Arc` of the state); a write transaction applies its changes in
//! place under the store's write lock and keeps an undo log, so a savepoint or a dropped
//! transaction rolls back exactly. Not durable. Intended for tests, the bench and small stores.
#![forbid(unsafe_code)]

mod activation;
mod appraisal;
mod credentials;
mod episode_search;
mod export;
mod feedback;
mod forget;
mod history;
mod identity;
mod jobs;
mod lease;
mod lexical;
mod links;
mod maintain;
mod notes;
mod query;
mod read;
mod sources;
mod state;
mod threads;
mod txn;

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use agent_memory_core::credentials::*;
use agent_memory_core::storage::*;

pub use state::State;

/// The registry of the memory backend.
#[derive(Debug, Default)]
pub struct MemoryRegistry {
    stores: RwLock<BTreeMap<AgentId, StoreRecord>>,
    creds: RwLock<credentials::Creds>,
    // P1b-B5
    rule_keys: RwLock<BTreeMap<String, std::collections::BTreeSet<AgentId>>>,
    identities: RwLock<BTreeMap<String, std::collections::BTreeSet<AgentId>>>,
}

type Index = RwLock<BTreeMap<String, std::collections::BTreeSet<AgentId>>>;

fn set_member(index: &Index, key: String, agent: AgentId, present: bool) -> Result<(), StoreError> {
    let mut m = index.write().map_err(poisoned)?;
    if present {
        m.entry(key).or_default().insert(agent);
    } else if let Some(set) = m.get_mut(&key) {
        set.remove(&agent);
        if set.is_empty() {
            m.remove(&key);
        }
    }
    Ok(())
}

fn members(index: &Index, key: &str) -> Result<Vec<AgentId>, StoreError> {
    Ok(index
        .read()
        .map_err(poisoned)?
        .get(key)
        .map(|s| s.iter().cloned().collect())
        .unwrap_or_default())
}

impl Registry for MemoryRegistry {
    fn store_by_agent(&self, agent: &AgentId) -> Result<Option<StoreRecord>, StoreError> {
        Ok(self.stores.read().map_err(poisoned)?.get(agent).cloned())
    }

    fn apply(&self, change: RegistryChange) -> Result<(), StoreError> {
        if let RegistryChange::Credentials(changes) = change {
            return self.creds.write().map_err(poisoned)?.apply(changes);
        }
        let mut stores = self.stores.write().map_err(poisoned)?;
        match change {
            RegistryChange::SetState { agent, state } => {
                let rec = stores
                    .get_mut(&agent)
                    .ok_or_else(|| StoreError::new(StoreErrorKind::NotFound, "unknown agent"))?;
                rec.state = state;
            }
            RegistryChange::Touch { agent, at } => {
                if let Some(rec) = stores.get_mut(&agent) {
                    rec.last_used_at = Some(rec.last_used_at.map_or(at, |l| l.max(at)));
                }
            }
            RegistryChange::Credentials(_) => {}
            RegistryChange::Compact => {}
            RegistryChange::RuleKey { agent, key, held } => {
                drop(stores);
                set_member(&self.rule_keys, key, agent, held)?;
            }
            RegistryChange::Identities { agent, identities, known } => {
                drop(stores);
                for i in identities {
                    set_member(&self.identities, i, agent.clone(), known)?;
                }
            }
        }
        Ok(())
    }

    fn stores_with_rule(&self, key: &RuleKey) -> Result<Vec<AgentId>, StoreError> {
        members(&self.rule_keys, key)
    }

    fn stores_knowing(&self, identity: &str) -> Result<Vec<AgentId>, StoreError> {
        members(&self.identities, identity)
    }

    fn token(&self, hash: &TokenHash) -> Result<Option<AccessToken>, StoreError> {
        Ok(self.creds.read().map_err(poisoned)?.token(hash))
    }

    fn credential(&self, id: &CredentialId) -> Result<Option<Credential>, StoreError> {
        Ok(self.creds.read().map_err(poisoned)?.credential(id))
    }

    fn enrollment(&self, code_hash: &CodeHash) -> Result<Option<EnrollmentRec>, StoreError> {
        Ok(self.creds.read().map_err(poisoned)?.enrollment(code_hash))
    }

    fn credential_snapshot(&self) -> Result<CredentialSnapshot, StoreError> {
        Ok(self.creds.read().map_err(poisoned)?.snapshot())
    }

    fn auth_log(&self, after: i64, limit: u32) -> Result<Vec<AuthLogRow>, StoreError> {
        Ok(self.creds.read().map_err(poisoned)?.auth_log(after, limit))
    }

    fn stores(&self, after: Option<&AgentId>, limit: u32) -> Result<Vec<StoreRecord>, StoreError> {
        let stores = self.stores.read().map_err(poisoned)?;
        Ok(stores
            .values()
            .filter(|r| after.is_none_or(|a| r.agent.as_str() > a.as_str()))
            .take(limit as usize)
            .cloned()
            .collect())
    }
}

pub(crate) fn poisoned<T>(_: T) -> StoreError {
    StoreError::new(StoreErrorKind::Integrity, "lock poisoned")
}

/// The memory backend: one [`MemoryStore`] per agent.
#[derive(Debug, Default)]
pub struct MemoryBackend {
    registry: MemoryRegistry,
    stores: RwLock<BTreeMap<StoreId, Arc<MemoryStore>>>,
}

impl MemoryBackend {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Backend for MemoryBackend {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            name: "memory".into(),
            durable: false,
            stemming: false,
            fuzzy: false,
            vector: false,
        }
    }

    fn registry(&self) -> &dyn Registry {
        &self.registry
    }

    fn open(&self, id: &StoreId) -> Result<Arc<dyn Store>, StoreError> {
        let stores = self.stores.read().map_err(poisoned)?;
        let store = stores
            .get(id)
            .ok_or_else(|| StoreError::new(StoreErrorKind::NotFound, "unknown store"))?;
        Ok(store.clone() as Arc<dyn Store>)
    }

    fn create(&self, spec: &NewStore) -> Result<StoreId, StoreError> {
        let mut registry = self.registry.stores.write().map_err(poisoned)?;
        if registry.contains_key(&spec.agent) {
            return Err(StoreError::new(StoreErrorKind::Conflict, "the agent exists"));
        }
        let id: StoreId = spec.store_id.clone();
        if id.is_empty() || self.stores.read().map_err(poisoned)?.contains_key(&id) {
            return Err(StoreError::new(StoreErrorKind::Conflict, "the store id is empty or taken"));
        }
        let cutover = knowledge_revision_seed(&spec.agent, &id);
        let state = State {
            knowledge_cutover: cutover,
            knowledge_latest: cutover,
            ..Default::default()
        };
        let store = Arc::new(MemoryStore {
            id: id.clone(),
            agent: spec.agent.clone(),
            state: RwLock::new(Arc::new(state)),
        });
        self.stores.write().map_err(poisoned)?.insert(id.clone(), store);
        registry.insert(
            spec.agent.clone(),
            StoreRecord {
                id: id.clone(),
                agent: spec.agent.clone(),
                display_name: spec.display_name.clone(),
                state: AgentState::Active,
                layout: "memory".into(),
                created_at: spec.created_at,
                last_used_at: None,
            },
        );
        Ok(id)
    }

    fn archive(&self, id: &StoreId, mode: ArchiveMode) -> Result<(), StoreError> {
        let mut registry = self.registry.stores.write().map_err(poisoned)?;
        let agent = registry.values().find(|r| &r.id == id).map(|r| r.agent.clone());
        let agent = agent.ok_or_else(|| StoreError::new(StoreErrorKind::NotFound, "unknown store"))?;
        match mode {
            ArchiveMode::Archive => {
                if let Some(r) = registry.get_mut(&agent) {
                    r.state = AgentState::Archived;
                }
            }
            ArchiveMode::Purge => {
                registry.remove(&agent);
                self.stores.write().map_err(poisoned)?.remove(id);
                for index in [&self.registry.rule_keys, &self.registry.identities] {
                    let mut m = index.write().map_err(poisoned)?;
                    m.values_mut().for_each(|set| {
                        set.remove(&agent);
                    });
                    m.retain(|_, set| !set.is_empty());
                }
            }
        }
        Ok(())
    }
}

/// One agent store in memory.
#[derive(Debug)]
pub struct MemoryStore {
    id: StoreId,
    agent: AgentId,
    state: RwLock<Arc<State>>,
}

impl Store for MemoryStore {
    fn id(&self) -> &StoreId {
        &self.id
    }

    fn agent(&self) -> &AgentId {
        &self.agent
    }

    fn schema_version(&self) -> Result<SchemaVersion, StoreError> {
        Ok(1)
    }

    fn read(&self) -> Result<Box<dyn ReadTxn + '_>, StoreError> {
        let snapshot = self.state.read().map_err(poisoned)?.clone();
        Ok(Box::new(txn::Snapshot { state: snapshot }))
    }

    fn write(&self, _opts: WriteOpts) -> Result<Box<dyn WriteTxn + '_>, StoreError> {
        let guard = self.state.write().map_err(poisoned)?;
        Ok(Box::new(txn::Txn::new(guard)))
    }

    fn close(&self) -> Result<(), StoreError> {
        Ok(())
    }

    fn check(&self) -> Result<CheckReport, StoreError> {
        Ok(maintain::check(&**self.state.read().map_err(poisoned)?))
    }

    fn backup_into(&self, _dest: &std::path::Path) -> Result<(), StoreError> {
        Err(StoreError::new(
            StoreErrorKind::Unsupported,
            "the memory backend has no file to back up",
        ))
    }

    fn vacuum(&self) -> Result<(), StoreError> {
        Ok(())
    }

    fn checkpoint(&self) -> Result<(), StoreError> {
        Ok(())
    }
}
