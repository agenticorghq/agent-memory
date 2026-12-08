//! The registry-change epoch behind the store manager's record cache (P1b capacity, fix 3).
//!
//! `StoreManager::active` keeps an agent's [`StoreRecord`] in its open entry instead of asking the
//! registry on every request. The cache is valid while no registry change has touched an agent's
//! record: [`EpochBackend`] wraps the backend the manager owns, and every call that can change a
//! `StoreRecord` (`create`, `archive`, `detach`, `attach`, and every `RegistryChange` that is not
//! known to leave records alone) advances one process-wide epoch **before and after** it runs. An
//! entry whose epoch is older than the current one is read again. Record changes are admin
//! operations (agent create, delete, detach, attach), so one shared epoch costs one registry read
//! per open agent after each of them, which is far cheaper than a per-agent map.
//!
//! The change that is in progress is visible from the registry's own commit, before the second
//! advance; the callers (`agent delete`, `agent detach`) close the agent's handle right after, and
//! the first advance means a request that started before the change cannot cache what it read.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::credentials::{AccessToken, AuthLogRow, CodeHash, Credential, CredentialSnapshot, EnrollmentRec, TokenHash};
use crate::storage::*;

/// The process-wide count of registry changes that may have changed a [`StoreRecord`].
#[derive(Debug, Default)]
pub struct RecordEpoch(AtomicU64);

impl RecordEpoch {
    pub fn get(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }

    pub fn advance(&self) {
        self.0.fetch_add(1, Ordering::AcqRel);
    }
}

/// A backend whose record-changing calls advance a [`RecordEpoch`].
pub struct EpochBackend {
    inner: Arc<dyn Backend>,
    epoch: Arc<RecordEpoch>,
    registry: EpochRegistry,
}

struct EpochRegistry {
    inner: Arc<dyn Backend>,
    epoch: Arc<RecordEpoch>,
}

impl EpochBackend {
    pub fn new(inner: Arc<dyn Backend>, epoch: Arc<RecordEpoch>) -> Self {
        Self {
            registry: EpochRegistry {
                inner: inner.clone(),
                epoch: epoch.clone(),
            },
            inner,
            epoch,
        }
    }

    /// Runs `f` between two advances of the epoch.
    fn changing<T>(&self, f: impl FnOnce(&dyn Backend) -> T) -> T {
        self.epoch.advance();
        let r = f(self.inner.as_ref());
        self.epoch.advance();
        r
    }
}

/// Whether a registry change can alter a `StoreRecord` (state, name, layout, creation or use time).
/// Credentials, the rule and identity indexes and compaction never do; a use time (`Touch`) is the
/// one field the cache lets go stale (the manager writes it at most every 10 minutes and nothing
/// reads it from an open entry). Anything else, including a change added later, advances the epoch.
fn touches_records(c: &RegistryChange) -> bool {
    !matches!(
        c,
        RegistryChange::Touch { .. }
            | RegistryChange::Credentials(_)
            | RegistryChange::RuleKey { .. }
            | RegistryChange::Identities { .. }
            | RegistryChange::Compact
    )
}

impl Backend for EpochBackend {
    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }

    fn registry(&self) -> &dyn Registry {
        &self.registry
    }

    fn open(&self, id: &StoreId) -> Result<Arc<dyn Store>, StoreError> {
        self.inner.open(id)
    }

    fn create(&self, spec: &NewStore) -> Result<StoreId, StoreError> {
        self.changing(|b| b.create(spec))
    }

    fn archive(&self, id: &StoreId, mode: ArchiveMode) -> Result<(), StoreError> {
        self.changing(|b| b.archive(id, mode))
    }

    fn pending_migrations(&self, after: Option<&AgentId>, limit: u32) -> Result<Vec<AgentId>, StoreError> {
        self.inner.pending_migrations(after, limit)
    }

    fn detach(&self, id: &StoreId) -> Result<PathBuf, StoreError> {
        self.changing(|b| b.detach(id))
    }

    fn attach(&self, path: &Path, agent: Option<&AgentId>) -> Result<StoreRecord, StoreError> {
        self.changing(|b| b.attach(path, agent))
    }
}

impl Registry for EpochRegistry {
    fn store_by_agent(&self, agent: &AgentId) -> Result<Option<StoreRecord>, StoreError> {
        self.inner.registry().store_by_agent(agent)
    }

    fn apply(&self, change: RegistryChange) -> Result<(), StoreError> {
        if !touches_records(&change) {
            return self.inner.registry().apply(change);
        }
        self.epoch.advance();
        let r = self.inner.registry().apply(change);
        self.epoch.advance();
        r
    }

    fn stores(&self, after: Option<&AgentId>, limit: u32) -> Result<Vec<StoreRecord>, StoreError> {
        self.inner.registry().stores(after, limit)
    }

    fn token(&self, hash: &TokenHash) -> Result<Option<AccessToken>, StoreError> {
        self.inner.registry().token(hash)
    }

    fn credential(&self, id: &CredentialId) -> Result<Option<Credential>, StoreError> {
        self.inner.registry().credential(id)
    }

    fn enrollment(&self, code_hash: &CodeHash) -> Result<Option<EnrollmentRec>, StoreError> {
        self.inner.registry().enrollment(code_hash)
    }

    fn credential_snapshot(&self) -> Result<CredentialSnapshot, StoreError> {
        self.inner.registry().credential_snapshot()
    }

    fn auth_log(&self, after: i64, limit: u32) -> Result<Vec<AuthLogRow>, StoreError> {
        self.inner.registry().auth_log(after, limit)
    }

    fn stores_with_rule(&self, key: &RuleKey) -> Result<Vec<AgentId>, StoreError> {
        self.inner.registry().stores_with_rule(key)
    }

    fn stores_knowing(&self, identity: &str) -> Result<Vec<AgentId>, StoreError> {
        self.inner.registry().stores_knowing(identity)
    }
}
