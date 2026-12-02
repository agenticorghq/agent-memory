//! The storage port (storage §5): object-safe traits a backend implements. E0 declares the
//! methods its operations use, with the spec's signatures; the rest of §5 (lexical, vector,
//! graph walks, sources, identity, notes, export, ...) arrives with the operations that need them.
//!
//! Rules for every backend (storage §5): one store per call; the filter applied exactly; typed
//! failures, never empty results; text arrives redacted; short write transactions opened only by
//! the store's writer lane; idempotent `put_*` and `enqueue`; object-safe; no generic methods.

use std::sync::Arc;

use crate::model::enums::RuleScope;
pub use crate::model::memory::*;
pub use crate::model::query::*;

/// An agent id: opaque, ≤ 128 bytes (storage §2.3).
pub type AgentId = String;
/// A store id (the registry's key; the memory backend uses the agent id).
pub type StoreId = String;
/// A credential id: the device, admin key or issued token (the idempotency caller, §3.7).
pub type CredentialId = String;
/// A short ref (`m-5d1e0f2a3b`).
pub type ShortRef = str;
/// A rule key (≤ 128 bytes).
pub type RuleKey = str;
/// A name key (recall §2.1).
pub type NameKey = String;
/// A pipeline worker's id.
pub type WorkerId = str;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreErrorKind {
    NotFound,
    Conflict,
    Unsupported,
    Io,
    Integrity,
}

/// A typed storage failure; its message never carries row content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError {
    pub kind: StoreErrorKind,
    pub message: String,
}

impl StoreError {
    pub fn new(kind: StoreErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.message)
    }
}

impl std::error::Error for StoreError {}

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
    SetState { agent: AgentId, state: AgentState },
    Touch { agent: AgentId, at: Millis },
}

/// A storage driver: an embedded data root, a Postgres database, or memory.
pub trait Backend: Send + Sync + 'static {
    fn capabilities(&self) -> Capabilities;
    fn registry(&self) -> &dyn Registry;
    /// Opens one agent store. The store manager owns caching of open handles.
    fn open(&self, id: &StoreId) -> Result<Arc<dyn Store>, StoreError>;
    /// Creates the store and registers it.
    fn create(&self, spec: &NewStore) -> Result<StoreId, StoreError>;
    fn archive(&self, id: &StoreId, mode: ArchiveMode) -> Result<(), StoreError>;
}

pub trait Registry: Send + Sync {
    fn store_by_agent(&self, agent: &AgentId) -> Result<Option<StoreRecord>, StoreError>;
    fn apply(&self, change: RegistryChange) -> Result<(), StoreError>;
    // SPEC: storage §5 — the Registry port has no listing method, which `agent list` needs; E0 adds
    // `stores`, ordered by agent id, after the given one.
    fn stores(&self, after: Option<&AgentId>, limit: u32) -> Result<Vec<StoreRecord>, StoreError>;
}

/// The store schema version (storage §13).
pub type SchemaVersion = u32;

/// Options of a write transaction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WriteOpts {
    /// Background (pipeline) batch rather than a foreground acknowledgement.
    pub background: bool,
}

pub trait Store: Send + Sync {
    fn id(&self) -> &StoreId;
    fn agent(&self) -> &AgentId;
    fn schema_version(&self) -> Result<SchemaVersion, StoreError>;
    /// A consistent snapshot of this store for the life of the transaction.
    fn read(&self) -> Result<Box<dyn ReadTxn + '_>, StoreError>;
    /// Called only by the store's writer lane.
    fn write(&self, opts: WriteOpts) -> Result<Box<dyn WriteTxn + '_>, StoreError>;
    fn close(&self) -> Result<(), StoreError>;
}

/// Pipeline depth of a store: memories not yet consolidated and jobs by state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PipelineDepth {
    pub pending_memories: u64,
    pub ready_jobs: u64,
    pub leased_jobs: u64,
    pub dead_jobs: u64,
}

/// A stored idempotent response (`ops_log`, ingestion §3.7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredResponse {
    pub input_hash: String,
    /// The encoded `XOutput`.
    pub response: Vec<u8>,
    pub revision: Revision,
    pub at: Millis,
}

pub trait ReadTxn {
    fn revision(&self) -> Result<Revision, StoreError>;
    // memories
    fn memories(&self, rids: &[MemRid]) -> Result<Vec<Memory>, StoreError>;
    fn by_ref(&self, short: &ShortRef) -> Result<Vec<MemRid>, StoreError>;
    // SPEC: storage §5 has no lookup by id although inputs accept a ref or an id (§3.3 rule 7).
    fn by_id(&self, id: &crate::ports::Uuid) -> Result<Option<MemRid>, StoreError>;
    // SPEC: storage §5 returns `Memory` from `memories` but names no way to read a detail; E0 adds
    // `details` so `get --detail` does not load every detail with every memory.
    fn details(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, String)>, StoreError>;
    fn query(&self, q: &MemoryQuery) -> Result<Page<Memory>, StoreError>;
    fn count(&self, q: &MemoryQuery, by: GroupBy) -> Result<Vec<(String, u64)>, StoreError>;
    fn rules(&self, scope: Option<RuleScope>) -> Result<Vec<Memory>, StoreError>;
    fn rule_by_key(&self, key: &RuleKey) -> Result<Option<Memory>, StoreError>;
    // graph (E0: nodes for rule targets and the self node; edges and walks arrive with E1)
    fn mentions_in(&self, memories: &[MemRid]) -> Result<Vec<Mention>, StoreError>;
    fn nodes(&self, rids: &[NodeRid]) -> Result<Vec<Node>, StoreError>;
    fn nodes_by_key(&self, keys: &[NameKey]) -> Result<Vec<Node>, StoreError>;
    // SPEC: as `by_ref` for memories; storage §5 names no node lookup by `n-` ref.
    fn node_by_ref(&self, short: &ShortRef) -> Result<Vec<Node>, StoreError>;
    fn self_node(&self) -> Result<Option<Node>, StoreError>;
    // pipeline and idempotency
    fn pipeline_depth(&self) -> Result<PipelineDepth, StoreError>;
    fn idempotent_response(&self, caller: &CredentialId, key: &str) -> Result<Option<StoredResponse>, StoreError>;
}

/// A savepoint inside a write transaction (per-operation isolation in a batch).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Savepoint(pub u64);

/// A pipeline job kind (storage §7.4 `pipeline_jobs.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum JobKind {
    Encode = 1,
    Appraise = 2,
    Link = 3,
    // SPEC: ingestion §5 and storage §7.4 list 14 job kinds without `consolidate`, while ingestion §6
    // names four stage processors including consolidate; E0 adds kind 15 for that stage.
    Consolidate = 15,
}

/// A job to enqueue; enqueue coalesces into a ready job with the same `(kind, target)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewJob {
    pub kind: JobKind,
    /// `m:<rid>` for a memory.
    pub target: String,
    pub priority: i64,
    pub next_attempt_at: Millis,
}

/// A lease token (128 random bits, hex).
pub type LeaseToken = String;

/// A claimed job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lease {
    pub job: JobRid,
    pub kind: JobKind,
    pub target: String,
    pub token: LeaseToken,
    pub attempts: u32,
}

/// How a job ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobOutcome {
    Done,
    /// Retry at the given time (after the backoff), or dead when `retry_at` is `None`.
    Failed {
        error: String,
        retry_at: Option<Millis>,
    },
}

/// An outbox event (interfaces §10), written in the same transaction as the change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEvent {
    pub at: Millis,
    /// Wire `EventKind` number.
    pub kind: i32,
    /// `m:<id>`, `n:<id>`, ...
    pub subject: String,
    pub session: Option<String>,
    /// Small data, never memory text.
    pub data: Vec<(String, String)>,
}

/// An `ops_log` row; `idempotency_key`, `input_hash` and `response` only on successful,
/// non-dry-run writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpsEntry {
    pub at: Millis,
    pub op: String,
    pub caller: CredentialId,
    pub session: Option<String>,
    /// Ids of the affected objects, never memory text.
    pub affected: Vec<String>,
    pub idempotency_key: Option<String>,
    pub input_hash: Option<String>,
    pub result: String,
    pub response: Option<Vec<u8>>,
}

pub trait WriteTxn: ReadTxn {
    fn savepoint(&mut self) -> Result<Savepoint, StoreError>;
    fn rollback_to(&mut self, sp: Savepoint) -> Result<(), StoreError>;
    fn put_session(&mut self, s: &SessionWrite) -> Result<SessionRid, StoreError>;
    fn insert_memories(&mut self, m: &[NewMemory]) -> Result<Vec<MemRid>, StoreError>;
    fn update_memories(&mut self, c: &[MemoryChange]) -> Result<u64, StoreError>;
    fn delete_memories(&mut self, rids: &[MemRid], t: &Tombstone) -> Result<u64, StoreError>;
    fn put_details(&mut self, d: &[DetailWrite]) -> Result<(), StoreError>;
    fn put_nodes(&mut self, n: &[NewNode]) -> Result<Vec<NodeRid>, StoreError>;
    fn put_mentions(&mut self, m: &[MentionWrite]) -> Result<(), StoreError>;
    fn put_signals(&mut self, s: &[SignalWrite]) -> Result<(), StoreError>;
    fn enqueue(&mut self, jobs: &[NewJob]) -> Result<(), StoreError>;
    fn claim(&mut self, w: &WorkerId, kinds: &[JobKind], now: Millis, lease: Millis, max: u32) -> Result<Vec<Lease>, StoreError>;
    /// False when the lease was lost: the caller must apply nothing.
    fn finish(&mut self, job: JobRid, token: &LeaseToken, outcome: &JobOutcome) -> Result<bool, StoreError>;
    fn append_events(&mut self, e: &[NewEvent]) -> Result<EventSeq, StoreError>;
    fn append_ops(&mut self, e: &OpsEntry) -> Result<Revision, StoreError>;
    /// Drop = rollback.
    fn commit(self: Box<Self>) -> Result<Revision, StoreError>;
}
