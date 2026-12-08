//! Registry and maintenance types of the storage port (storage §6, §7.5, §12.3): what a backend
//! can do, the registry's rows and changes, and the reports of maintenance and purge. Moved out
//! of `storage.rs` (round 22) to keep it under the file-size limit; `storage` re-exports them.

use crate::model::memory::Millis;
use crate::storage::{AgentId, StoreId};

/// What a backend can do (storage §6).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub name: String,
    pub durable: bool,
    pub stemming: bool,
    pub fuzzy: bool,
    pub vector: bool,
}

/// An agent's state in the registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentState {
    Active,
    Archived,
    Detached,
}

impl AgentState {
    pub fn word(self) -> &'static str {
        match self {
            AgentState::Active => "active",
            AgentState::Archived => "archived",
            AgentState::Detached => "detached",
        }
    }
}

/// A registry row: one agent store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreRecord {
    pub id: StoreId,
    pub agent: AgentId,
    pub display_name: String,
    pub state: AgentState,
    pub layout: String,
    pub created_at: Millis,
    pub last_used_at: Option<Millis>,
}

/// A store to create.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewStore {
    /// A UUIDv7 from the core's `IdSource` (round 14): backends mint no ids, so the id is
    /// deterministic under the virtual clock.
    pub store_id: StoreId,
    pub agent: AgentId,
    pub display_name: String,
    pub settings: Vec<(String, String)>,
    pub created_at: Millis,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveMode {
    Archive,
    Purge,
}

/// A registry change (stores, indexes, credentials, auth log).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryChange {
    SetState {
        agent: AgentId,
        state: AgentState,
    },
    Touch {
        agent: AgentId,
        at: Millis,
    },
    // P1a-A1: credentials and the audit log; the changes of one call are one transaction.
    Credentials(Vec<crate::credentials::CredentialChange>),
    // P1b-B5: the registry's indexes of what each store holds (storage §7.5, §12.3). Rebuildable
    // from the stores, so a stale row costs a wasted lookup, never a wrong answer.
    /// `rule_index`: the store holds (`held`) or no longer holds a current rule with `key`.
    RuleKey {
        agent: AgentId,
        key: String,
        held: bool,
    },
    /// `identity_index`: the store knows (`known`) or no longer knows these identities (`ns:id`).
    Identities {
        agent: AgentId,
        identities: Vec<String>,
        known: bool,
    },
    // P1b-B5 end
    // P1b-B7: after a person was forgotten, compact the registry file and truncate its WAL so the
    // deleted index rows leave no bytes behind (FP-1).
    Compact,
}

/// `maintain check`: what the integrity check found (empty `problems`: sound).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckReport {
    pub ok: bool,
    pub problems: Vec<String>,
}

/// What `rebuild_derived` rebuilt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RebuildReport {
    pub memories: u64,
    pub details: u64,
    pub episode_messages: u64,
}

/// The cut-off times of the hourly purge (ingestion §12): rows older than these go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PurgePolicy {
    pub now: Millis,
    /// Idempotency keys and stored responses (24 h).
    pub idempotency_before: Millis,
    /// Events (30 days).
    pub events_before: Millis,
    /// Dead jobs (30 days).
    pub dead_jobs_before: Millis,
    /// Exposures (30 days).
    pub exposures_before: Millis,
}

impl PurgePolicy {
    /// The defaults at `now`.
    pub fn at(now: Millis) -> Self {
        const DAY: i64 = 86_400_000;
        Self {
            now,
            idempotency_before: now - DAY,
            events_before: now - 30 * DAY,
            dead_jobs_before: now - 30 * DAY,
            exposures_before: now - 30 * DAY,
        }
    }
}

/// What the hourly purge removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PurgeReport {
    pub idempotency_keys: u64,
    pub events: u64,
    pub dead_jobs: u64,
    pub exposures: u64,
    /// `mentions.current` cleared for memories whose validity ended.
    pub mentions_expired: u64,
}
// P1a-A10 end
