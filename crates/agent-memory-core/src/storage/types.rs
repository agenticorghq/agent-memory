//! Transaction, commit and maintenance records shared by storage backends.

use std::sync::Arc;

use super::{CredentialId, Millis, Revision, SchemaVersion, StoreError};

// P1a-A3
/// What `Store::migrate` may do in one call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MigrationPlan {
    /// Steps to apply now (each its own transaction); 0 means every pending step.
    pub max_steps: u32,
}

// P1a-A3
/// What `Store::migrate` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    pub from: SchemaVersion,
    pub to: SchemaVersion,
    /// The names of the steps applied, in order.
    pub applied: Vec<String>,
    /// Steps still pending after this call.
    pub remaining: u32,
}

// P1a-A3
/// Per-store settings the store manager changes while the store is open.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StoreTuning {
    /// `mmap_size` per connection. Zero disables mapping. See storage §7.2
    /// for the default mapping budget and the hot-store policy.
    pub mmap_bytes: u64,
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

/// Store-scoped starting point for the persisted knowledge clock. The upper bits bind a
/// revision to its store; the lower 32 bits are reserved for ordered commits.
pub fn knowledge_revision_seed(agent: &str, store: &str) -> Revision {
    let mut hash = blake3::Hasher::new_derive_key("agent-memory knowledge revision");
    hash.update(&(agent.len() as u64).to_le_bytes());
    hash.update(agent.as_bytes());
    hash.update(store.as_bytes());
    let prefix = u32::from_le_bytes(hash.finalize().as_bytes()[..4].try_into().expect("four bytes"));
    Revision(u64::from((prefix & 0x7fff_ffff).max(1)) << 32)
}

/// A savepoint inside a write transaction (per-operation isolation in a batch).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Savepoint(pub u64);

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

/// The second half of a commit (storage §7.3, design A): a foreground batch's `COMMIT` with
/// `synchronous = FULL` runs on the commit pool, off the CPU lane thread, and its operations are
/// answered only when it returns.
pub enum CommitStep {
    /// Already committed (background batches, non-durable backends).
    Committed(Revision),
    /// Run on the commit pool; returns the batch's revision once durable.
    Durable(Box<dyn FnOnce() -> Result<Revision, StoreError> + Send>),
    // P1a-A4 (design B, storage §7.3): committed with `synchronous = NORMAL`; the batch is
    // answered once the store's WAL-sync stage has made `wal` durable. The writer connection is
    // free again, so the store's next batch commits while this one syncs.
    Synced {
        revision: Revision,
        wal: WalTicket,
    },
}

// P1a-A4
/// A backend's WAL-sync stage: makes a store's commits up to a sequence number durable
/// (`fdatasync` of its `-wal`, or a file-system round), applying the stage's three rules.
pub trait WalSync: Send + Sync {
    /// Blocks until every commit up to `seq` is durable; an error means they are not.
    fn wait_durable(&self, seq: u64) -> Result<(), StoreError>;
}

// P1a-A4
/// The claim on a batch's durability: resolved by the core's sync stage before it answers.
#[derive(Clone)]
pub struct WalTicket {
    pub stage: Arc<dyn WalSync>,
    pub seq: u64,
}

impl std::fmt::Debug for WalTicket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WalTicket({})", self.seq)
    }
}
