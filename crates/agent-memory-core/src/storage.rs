//! The storage port (storage §5): object-safe traits a backend implements. It declares the
//! methods the built operations and stages use, with the spec's signatures (E1b adds lexical
//! search, an entity's mentions, and the recent and salient sets); the rest of §5 (sources,
//! identity, notes, episodes, export, ...) arrives with the operations that need them.
//!
//! Rules for every backend (storage §5): one store per call; the filter applied exactly; typed
//! failures, never empty results; text arrives redacted; short write transactions opened only by
//! the store's writer lane; idempotent `put_*` and `enqueue`; object-safe; no generic methods.

use std::sync::Arc;
use std::time::Duration;

mod types;
pub use types::*;

use crate::model::enums::RuleScope;
pub use crate::model::episode::*;
pub use crate::model::export::{
    ConflictPolicy, ExportCursor, ExportOpts, ExportRecord, ExportSection, ExportStats, ExportTable, ImportEffect, RecordSink, SessionRec,
    TombstoneRec,
};
pub use crate::model::feedback::{FeedbackMark, MarkVerdict};
pub use crate::model::forget::*;
pub use crate::model::graph::*;
pub use crate::model::identity::*;
pub use crate::model::jobs::*;
pub use crate::model::lexical::*;
pub use crate::model::memory::*;
pub use crate::model::notes::*;
pub use crate::model::query::*;
pub use crate::model::registry::*;
pub use crate::model::source::{MemSource, Source, SourceAuthority, SourceChunk, SourceKind};
pub use crate::model::utility::Utility;
pub use crate::model::vectors::*;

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
    /// No connection within the wait (storage §7.2); retryable.
    Busy,
    /// The store's schema is newer than this build (storage §13: never written to).
    VersionUnsupported,
    /// The input names something outside its grammar (an attached store's `agent_id`, AM-ADR-79).
    Invalid,
}

/// The message of a [`StoreErrorKind::Busy`] from a reader pool that had no connection in time.
pub const READER_BUSY_MESSAGE: &str = "no read connection came free in time; retry";
/// How long a read waits for a connection (storage §7.2).
pub const READER_WAIT: Duration = Duration::from_millis(100);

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

/// A storage driver: an embedded data root, a Postgres database, or memory.
pub trait Backend: Send + Sync + 'static {
    fn capabilities(&self) -> Capabilities;
    fn registry(&self) -> &dyn Registry;
    /// Opens one agent store. The store manager owns caching of open handles.
    fn open(&self, id: &StoreId) -> Result<Arc<dyn Store>, StoreError>;
    /// Creates the store and registers it.
    fn create(&self, spec: &NewStore) -> Result<StoreId, StoreError>;
    fn archive(&self, id: &StoreId, mode: ArchiveMode) -> Result<(), StoreError>;
    // P1a-A3: the background migrator (storage §13). The agents whose store is on an older schema
    // than this build, by agent id after `after` (registry `schema_version`); none for a backend
    // that has no schema versions of its own.
    fn pending_migrations(&self, _after: Option<&AgentId>, _limit: u32) -> Result<Vec<AgentId>, StoreError> {
        Ok(Vec::new())
    }
    // P1a-A11: file-level moves between data roots (storage §12). The caller has closed the
    // store's handle (drained its lane) before `detach`.
    /// Checkpoints (`wal_checkpoint(TRUNCATE)`) and closes the store's file, registry `detached`;
    /// returns the directory holding the store, ready to copy.
    fn detach(&self, _id: &StoreId) -> Result<std::path::PathBuf, StoreError> {
        Err(StoreError::new(
            StoreErrorKind::Unsupported,
            "this backend has no store files to detach",
        ))
    }
    /// Takes over the store directory `path` (from `trash/`, another data root, or a store detached
    /// here): verifies `store_meta` and the schema version, registers or reactivates the agent
    /// (`agent` must be the store's own when given) and returns its record.
    fn attach(&self, _path: &std::path::Path, _agent: Option<&AgentId>) -> Result<StoreRecord, StoreError> {
        Err(StoreError::new(
            StoreErrorKind::Unsupported,
            "this backend has no store files to attach",
        ))
    }
    // P1a-A11 end
}

pub trait Registry: Send + Sync {
    fn store_by_agent(&self, agent: &AgentId) -> Result<Option<StoreRecord>, StoreError>;
    fn apply(&self, change: RegistryChange) -> Result<(), StoreError>;
    /// `agent list`: stores ordered by agent id, after the given one (round 13).
    fn stores(&self, after: Option<&AgentId>, limit: u32) -> Result<Vec<StoreRecord>, StoreError>;
    // P1a-A1: credentials (storage §5). Lookups return the stored state; the changes go through
    // `apply(RegistryChange::Credentials(..))`.
    /// An access token by the blake3 hash of its text, with its credential's state.
    fn token(&self, hash: &crate::credentials::TokenHash) -> Result<Option<crate::credentials::AccessToken>, StoreError>;
    /// A device or an admin key by id.
    fn credential(&self, id: &CredentialId) -> Result<Option<crate::credentials::Credential>, StoreError>;
    /// An enrollment by the blake3 hash of its user code.
    fn enrollment(&self, code_hash: &crate::credentials::CodeHash) -> Result<Option<crate::credentials::EnrollmentRec>, StoreError>;
    /// Every credential record (a server's start).
    fn credential_snapshot(&self) -> Result<crate::credentials::CredentialSnapshot, StoreError>;
    /// `auth_log` rows with `seq` above `after`, oldest first.
    fn auth_log(&self, after: i64, limit: u32) -> Result<Vec<crate::credentials::AuthLogRow>, StoreError>;
    // P1b-B5: the indexes (changes go through `apply(RegistryChange::RuleKey | Identities)`).
    // SPEC: storage §5 returns `Vec<StoreId>`; the callers need the agent, so these return agent ids.
    /// The agents whose store holds a current rule with the key, by agent id.
    fn stores_with_rule(&self, key: &RuleKey) -> Result<Vec<AgentId>, StoreError>;
    /// The agents whose store knows the external identity `ns:id`, by agent id.
    fn stores_knowing(&self, identity: &str) -> Result<Vec<AgentId>, StoreError>;
    // P1b-B5 end
}

// P1a-A10: maintenance, purge and the outbox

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
    /// A snapshot for Recall evidence collection. Backends may limit concurrent long reads.
    fn read_recall(&self) -> Result<Box<dyn ReadTxn + '_>, StoreError> {
        self.read()
    }
    /// A Recall snapshot with a bounded checkout wait. The flag reports pressure on the backend's
    /// Recall slots. Backends without split Recall checkout return false and use their usual read.
    fn read_recall_with_wait(&self, _wait: Duration) -> Result<(Box<dyn ReadTxn + '_>, bool), StoreError> {
        Ok((self.read_recall()?, false))
    }
    /// Advisory early release during cold embedding, before Recall slots are exhausted.
    fn prefers_split_recall(&self) -> bool {
        false
    }
    /// Called only by the store's writer lane.
    fn write(&self, opts: WriteOpts) -> Result<Box<dyn WriteTxn + '_>, StoreError>;
    fn close(&self) -> Result<(), StoreError>;
    /// P1b B7: physical erasure after a person was forgotten: merge the lexical indexes, compact
    /// the file, truncate the WAL (storage rule 8). A backend without files has nothing to do.
    fn secure_cleanup(&self) -> Result<(), StoreError> {
        Ok(())
    }
    // P1a-A3: the background migrator and the store manager's tuning (storage §7.2, §13).
    /// Applies pending schema steps, each in its own short transaction on the writer connection
    /// (so it waits for the store's current batch and runs between batches). A store opened on an
    /// older schema because every pending step is `servable_before` is migrated this way; an
    /// up-to-date store reports nothing applied.
    fn migrate(&self, _plan: &MigrationPlan) -> Result<MigrationReport, StoreError> {
        let v = self.schema_version()?;
        Ok(MigrationReport {
            from: v,
            to: v,
            applied: Vec::new(),
            remaining: 0,
        })
    }
    /// Settings the store manager changes while a store is open (mmap for the most recently used
    /// stores). A backend without such knobs ignores them.
    fn tune(&self, _tuning: &StoreTuning) -> Result<(), StoreError> {
        Ok(())
    }
    /// The memories still in the pipeline (`PipelineDepth::pending_memories`), for the back-pressure
    /// check on every write. A backend that can keeps it as a counter; the default runs the real count.
    fn pending_memories(&self) -> Result<u64, StoreError> {
        Ok(self.read()?.pipeline_depth()?.pending_memories)
    }
    /// Sets that counter from the real count again (the manager calls it every 30 s).
    fn reconcile_pending(&self) -> Result<(), StoreError> {
        Ok(())
    }
    // P1a-A10: maintenance
    /// Integrity check (`PRAGMA integrity_check` and `foreign_key_check` on SQLite).
    fn check(&self) -> Result<CheckReport, StoreError>;
    /// A consistent copy of the store into `dest` (`VACUUM INTO`); `unsupported` where there is no file.
    fn backup_into(&self, dest: &std::path::Path) -> Result<(), StoreError>;
    /// Compacts the store file.
    fn vacuum(&self) -> Result<(), StoreError>;
    /// Optional, best-effort progress on the write-ahead log from a pipeline worker.
    /// Foreground durability and explicit checkpoints must never depend on this call.
    fn background_checkpoint(&self) {}
    /// Moves the write-ahead log into the file (`wal_checkpoint(TRUNCATE)`).
    fn checkpoint(&self) -> Result<(), StoreError>;
    // P1a-A10 end
}

pub trait ReadTxn {
    fn revision(&self) -> Result<Revision, StoreError>;
    /// The latest commit of the knowledge clock visible from this transaction.
    fn knowledge_revision(&self) -> Result<Revision, StoreError> {
        self.revision()
    }
    /// The oldest reproducible knowledge revision. Rows that existed during migration are
    /// first visible at this revision.
    fn knowledge_cutover(&self) -> Result<Revision, StoreError> {
        self.knowledge_revision()
    }
    /// The knowledge revision that introduced a live episode.
    fn episode_knowledge_revision(&self, _episode: EpisodeRid) -> Result<Option<Revision>, StoreError> {
        Ok(None)
    }
    /// An episode's live messages that already existed in their current form by K.
    fn historical_episode(&self, episode: EpisodeRid, revision: Revision) -> Result<Option<(Episode, Vec<EpisodeMessage>)>, StoreError> {
        if self.episode_knowledge_revision(episode)?.is_some_and(|k| k <= revision) {
            self.episode(episode)
        } else {
            Ok(None)
        }
    }
    /// Non-policy memory versions visible at K, in descending logical row-id order, applying
    /// the validity and authorization filter and requiring that the logical row still exists.
    fn historical_memories(
        &self,
        _revision: Revision,
        _filter: &MemoryFilter,
        _through: MemRid,
        _limit: u32,
    ) -> Result<Vec<Memory>, StoreError> {
        Err(StoreError::new(StoreErrorKind::Unsupported, "knowledge history is unavailable"))
    }
    // memories
    fn memories(&self, rids: &[MemRid]) -> Result<Vec<Memory>, StoreError>;
    // P1a-A9: working memory
    /// The session's rid, if the store has seen it.
    fn session_rid(&self, id: &str) -> Result<Option<SessionRid>, StoreError>;
    /// The scope's sections, committed, with `session`'s staged view (`Session`: the notes whose
    /// owner is `session`; `Agent`: the shared ones), by section.
    fn notes(&self, scope: NoteScope, session: SessionRid) -> Result<Vec<Note>, StoreError>;
    /// `session`'s staged deltas in a scope, in the order staged.
    fn note_deltas(&self, scope: NoteScope, session: SessionRid) -> Result<Vec<NoteDelta>, StoreError>;
    /// Watchpoints, oldest first. With `active_only`, excludes completed and cancelled rows.
    fn watchpoints(&self, active_only: bool) -> Result<Vec<Watchpoint>, StoreError>;
    /// Touch-triggered watchpoints, in the same order as `watchpoints`.
    fn touch_watchpoints(&self, active_only: bool) -> Result<Vec<Watchpoint>, StoreError>;
    /// Active, unacknowledged schedules, earliest deadline then ref first.
    fn pending_watches(&self, limit: u32) -> Result<Vec<Watchpoint>, StoreError> {
        self.pending_watches_window(None, None, 0, limit)
    }
    /// The same pending schedules, filtered by exclusive lower and inclusive upper
    /// deadlines and paged within this transaction's snapshot.
    fn pending_watches_window(
        &self,
        after_due: Option<Millis>,
        through_due: Option<Millis>,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<Watchpoint>, StoreError>;
    // P1a-A9 end
    // P1a-A10: the outbox
    /// Events after `seq`, in order, at most `limit` (interfaces §10).
    fn events_since(&self, seq: EventSeq, limit: u32) -> Result<Vec<(EventSeq, NewEvent)>, StoreError>;
    // P1a-A10 end
    /// Several on a short-ref collision.
    fn by_ref(&self, short: &ShortRef) -> Result<Vec<MemRid>, StoreError>;
    /// Inputs take a ref or an id (interfaces §3.3).
    fn by_id(&self, id: &crate::ports::Uuid) -> Result<Option<MemRid>, StoreError>;
    /// Details by memory (`get --detail`, packing); `memories` never loads them.
    fn details(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, String)>, StoreError>;
    /// `about` names and kind hints awaiting the link stage (`memory_link_hints`).
    fn link_hints(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, LinkHints)>, StoreError>;
    // SPEC: storage §5 names H23 (dedupe on link, `mem_dedupe (text_hash)`) but no port method;
    // E1a adds `by_text_hash`: rows with the hash and status staged, active, probation or suspect.
    fn by_text_hash(&self, hash: u64) -> Result<Vec<MemRid>, StoreError>;
    fn query(&self, q: &MemoryQuery) -> Result<Page<Memory>, StoreError>;
    fn count(&self, q: &MemoryQuery, by: GroupBy) -> Result<Vec<(String, u64)>, StoreError>;
    fn rules(&self, scope: Option<RuleScope>) -> Result<Vec<Memory>, StoreError>;
    fn rule_by_key(&self, key: &RuleKey) -> Result<Option<Memory>, StoreError>;
    /// H11: memories recorded at or after `since`, newest first (the short-term set).
    fn recent(&self, f: &MemoryFilter, since: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError>;
    /// H13: memories of salience at least `min`, most salient first, then newest.
    fn salient(&self, f: &MemoryFilter, min: f32, limit: u32) -> Result<Vec<MemRid>, StoreError>;
    // lexical search (storage §10.3, H16)
    /// An index's BM25 statistics (FTS5's averages record: indexed rows and their tokens).
    fn lexical_stats(&self, index: LexIndex) -> Result<LexStats, StoreError>;
    /// Document counts of the given stems (terms as the index has them; fts5vocab `term = ?`).
    fn term_docs(&self, index: LexIndex, stems: &[String]) -> Result<Vec<u64>, StoreError>;
    // SPEC: storage §5 has `lexical` and `lexical_details` with an opaque `LexQuery`; E1b has one
    // method with the index in the query, its shape chosen by the core (frequent terms, §10.3),
    // and hits carrying the memory row (the core scores frequent terms on the candidates' text).
    /// The candidates of an OR-ed `MATCH` of `q.terms`: for `Ranked`, the top `4 × limit` by FTS5's
    /// BM25 (column weights 1.0 / 0.6), retried at 16× and 64× while fewer than `limit` pass the
    /// filter; for `Newest(n)`, the newest `n` matches without BM25. Every candidate that passes
    /// the filter is returned, best (or newest) first.
    fn lexical(&self, f: &MemoryFilter, q: &LexQuery, limit: u32) -> Result<Vec<LexHit>, StoreError>;
    /// P2 C7a: the memories queued for lexical indexing (not yet in the memory index) that pass the
    /// filter, newest first, at most `limit`, with their text columns (`text`, `search_extra`) and
    /// score 0; rules left out when `exclude_rules`. Empty for a backend that indexes on write.
    fn lexical_pending(&self, f: &MemoryFilter, exclude_rules: bool, limit: u32) -> Result<Vec<LexHit>, StoreError> {
        let _ = (f, exclude_rules, limit);
        Ok(vec![])
    }
    // graph
    // SPEC: storage §5's `mentions_of(node, order, &MentionFilter, PageReq)`; E1b takes the read's
    // `MemoryFilter` (applied to the memory rows) and a limit, and returns the total in the page.
    /// An entity's mentions whose memories pass the filter (H8 recent, H9 salient), at most `limit`,
    /// with the total count of such mentions (the node's fan, recall §3.1).
    fn mentions_of(&self, node: NodeRid, order: MentionOrder, f: &MemoryFilter, limit: u32) -> Result<Page<Mention>, StoreError>;
    /// Claim edges of the nodes (H5, H6): the filter applied exactly, ordered by node, predicate,
    /// then newest `valid_from`; `per_node_limit: None` returns every edge (`check`).
    fn edges(
        &self,
        f: &MemoryFilter,
        nodes: &[NodeRid],
        preds: Option<&[String]>,
        dir: Direction,
        per_node_limit: Option<u32>,
    ) -> Result<Vec<Edge>, StoreError>;
    fn mentions_in(&self, memories: &[MemRid]) -> Result<Vec<Mention>, StoreError>;
    /// Links of the memories (H30): `Out` from them, `In` to them; newest first per memory.
    fn links(
        &self,
        memories: &[MemRid],
        dir: Direction,
        types: Option<&[LinkType]>,
        per_memory_limit: u32,
    ) -> Result<Vec<Link>, StoreError>;
    // entities
    fn nodes(&self, rids: &[NodeRid]) -> Result<Vec<Node>, StoreError>;
    /// Names and aliases (H1, H2), unmerged nodes.
    fn nodes_by_key(&self, keys: &[NameKey]) -> Result<Vec<Node>, StoreError>;
    /// n- refs; several on a collision (H24).
    fn node_by_ref(&self, short: &ShortRef) -> Result<Vec<Node>, StoreError>;
    /// C6: fuzzy candidates for a name (ingestion §11 step 3): unmerged nodes other than the self
    /// node whose name or an alias shares character trigrams with the name's key, of a kind in
    /// `only` (any when empty) and not in `except`, best first, at most `limit` (the caller scores
    /// them exactly with [`crate::text::name_similarity`]).
    fn nodes_fuzzy(&self, name: &str, only: &[&str], except: &[&str], limit: u32) -> Result<Vec<Node>, StoreError>;
    /// C6: unmerged nodes of a kind in `only` (any when empty) and not in `except`, after `after`,
    /// by rid (`review`'s and `consolidate_entities`' scans).
    fn nodes_of_kinds(&self, only: &[&str], except: &[&str], after: Option<NodeRid>, limit: u32) -> Result<Vec<Node>, StoreError>;
    /// C6b: the surviving node of each merged node among `rids` (unmerged ones are left out),
    /// by rid. Reads follow merges themselves: `nodes_by_key`, `node_by_ref` and
    /// `node_by_identity` answer the survivor; `edges`, `mentions_of`, `spans_of` and the key
    /// filters of `query` gather the nodes merged into a node; `edges` and `mentions_in` name
    /// survivors. `nodes` and a memory's claim rids stay as written.
    fn merged_into(&self, rids: &[NodeRid]) -> Result<Vec<(NodeRid, NodeRid)>, StoreError>;
    /// C6b: the nodes merged into `node`, by rid.
    fn merged_members(&self, node: NodeRid) -> Result<Vec<NodeRid>, StoreError>;
    /// An external identity `ns:id` (H3).
    fn node_by_identity(&self, id: &str) -> Result<Option<Node>, StoreError>;
    fn self_node(&self) -> Result<Option<Node>, StoreError>;
    /// Where the node's names occur (pseudonymisation, ingestion §14.1).
    fn spans_of(&self, node: NodeRid) -> Result<Vec<MentionSpan>, StoreError>;
    // vectors (storage §10.3)
    fn spaces(&self) -> Result<Vec<EmbeddingSpace>, StoreError>;
    /// The whole code table of a space: the resident code index's source, one sequential read.
    fn codes(&self, space: SpaceId) -> Result<Vec<CodeRow>, StoreError>;
    /// The same rows in `rid` order, handed to `f` one at a time without a row allocated (the
    /// cold open of a large store, round 45).
    fn scan_codes(&self, space: SpaceId, f: &mut dyn FnMut(VecRid, &[u8], u8)) -> Result<(), StoreError> {
        for r in self.codes(space)? {
            f(r.rid, &r.code, r.flags);
        }
        Ok(())
    }
    /// The code rows of the given memories (to refresh resident flags after a change).
    fn codes_of(&self, space: SpaceId, memories: &[MemRid]) -> Result<Vec<(MemRid, CodeRow)>, StoreError>;
    /// Canonical vectors by primary key (the exact rerank of H17).
    fn vectors(&self, space: SpaceId, rids: &[VecRid]) -> Result<Vec<VectorRow>, StoreError>;
    /// Scores the same rows as `vectors`, preserving their order and omitting missing rows.
    /// Ascending, unique rids allow a batched read. The dot product sums the shared dimensions
    /// from left to right in f32.
    fn score_vectors(&self, space: SpaceId, rids: &[VecRid], query: &[f32]) -> Result<Vec<(MemRid, f32)>, StoreError> {
        let dot = |v: &[f32]| v.iter().zip(query).map(|(a, b)| a * b).sum::<f32>();
        Ok(self.vectors(space, rids)?.iter().map(|r| (r.memory, dot(&r.vec))).collect())
    }
    // pipeline and idempotency
    fn pipeline_depth(&self) -> Result<PipelineDepth, StoreError>;
    fn has_pending_lex(&self) -> Result<bool, StoreError> {
        Ok(true)
    }
    fn has_claimable_jobs(&self, _kinds: &[JobKind], _now: Millis) -> Result<bool, StoreError> {
        Ok(true)
    }
    /// When the first job of these kinds is due and nobody holds its lease. A store that cannot tell: always.
    fn next_job_at(&self, _kinds: &[JobKind]) -> Result<Option<Millis>, StoreError> {
        Ok(Some(Millis::MIN))
    }
    fn idempotent_response(&self, caller: &CredentialId, key: &str) -> Result<Option<StoredResponse>, StoreError>;
    /// A leased job (any worker) with the token it is leased under; `None` when it is not leased.
    fn leased_job(&self, job: JobRid) -> Result<Option<Lease>, StoreError>;
    /// A lease is live only until its exclusive deadline, even when no replacement
    /// worker has claimed the job. Verify inside the transaction that applies work.
    fn lease_active(&self, job: JobRid, token: &str, now: Millis) -> Result<bool, StoreError>;
    /// The payload stored with a leased job by `set_job_payload` (the extraction's ref mapping);
    /// `None` when the job has none (never set, or the job was finished or claimed again).
    fn job_payload(&self, job: JobRid) -> Result<Option<String>, StoreError>;
    // episodes (ingestion §4)
    /// An episode with its messages in order.
    fn episode(&self, rid: EpisodeRid) -> Result<Option<(Episode, Vec<EpisodeMessage>)>, StoreError>;
    fn episode_by_id(&self, id: &crate::ports::Uuid) -> Result<Option<EpisodeRid>, StoreError>;
    /// The evidence of the memories (extracted memories → messages), ordered by memory, episode, seq.
    fn evidence_of(&self, memories: &[MemRid]) -> Result<Vec<Evidence>, StoreError>;
    /// Evidence links that had already been committed by K.
    fn historical_evidence(&self, _memories: &[MemRid], _revision: Revision) -> Result<Vec<Evidence>, StoreError> {
        Ok(Vec::new())
    }
    /// Captured messages that also exist as the given memories (raw turns → messages).
    fn linked_messages_of(&self, memories: &[MemRid]) -> Result<Vec<Evidence>, StoreError>;
    /// Memories directly supported by these messages (cited or stored as the same turn).
    fn memories_from_messages(&self, authors: &[NodeRid], message_rows: &[u64]) -> Result<Vec<MemRid>, StoreError>;
    /// Memories learned from a conversation that has one of these messages, whichever of its messages they cite.
    fn memories_heard_with(&self, authors: &[NodeRid], message_rows: &[u64]) -> Result<Vec<MemRid>, StoreError>;
    /// The memories whose evidence cites any message of the episode.
    fn evidence_in(&self, episode: EpisodeRid) -> Result<Vec<Evidence>, StoreError>;
    /// The `seq` and row id of the episode's messages.
    fn message_rows(&self, episode: EpisodeRid) -> Result<Vec<(u32, u64)>, StoreError>;
    /// The authors of an episode's messages that have one: `(seq, node)`, by seq.
    fn message_authors(&self, episode: EpisodeRid) -> Result<Vec<(u32, NodeRid)>, StoreError>;
    // T1 (round 27): threads and provenance
    /// Episodes whose short ref is `r` (`e-…`); several on a collision.
    fn episodes_by_ref(&self, r: &str) -> Result<Vec<EpisodeRid>, StoreError>;
    /// Non-purged episodes belonging to `session`, newest first, at most `limit`.
    fn session_episodes(&self, session: &str, limit: u32) -> Result<Vec<EpisodeRid>, StoreError>;
    /// The sessions with these ids, in the order given; unknown ids are left out.
    fn session_infos(&self, ids: &[String]) -> Result<Vec<crate::model::thread::SessionInfo>, StoreError>;
    /// Which of `hashes` (`model::thread::message_hash`) a message of an episode of `sessions` has.
    fn seen_messages(&self, sessions: &[SessionRid], hashes: &[i64]) -> Result<Vec<i64>, StoreError>;
    // P1a-A11: export (storage §14), read in short snapshots from `opts.cursor` in rid order.
    /// Row ids of `table` after `after`, ascending, at most `limit`.
    fn export_rids(&self, table: ExportTable, after: u64, limit: u32) -> Result<Vec<u64>, StoreError>;
    /// Sessions by row id, with their parent's id and start.
    fn session_rows(&self, rids: &[SessionRid]) -> Result<Vec<(SessionRid, SessionRec)>, StoreError>;
    fn node_by_id(&self, id: &crate::ports::Uuid) -> Result<Option<NodeRid>, StoreError>;
    /// The appraisal signals of the memories, in the order written.
    fn signals_in(&self, memories: &[MemRid]) -> Result<Vec<SignalWrite>, StoreError>;
    /// The spans of the given texts of `target`.
    fn spans_in(&self, target: SpanTarget, rids: &[u64]) -> Result<Vec<MentionSpan>, StoreError>;
    /// Canonical vectors of a space after `after`, ascending by row id, at most `limit`.
    fn vector_rows(&self, space: SpaceId, after: VecRid, limit: u32) -> Result<Vec<VectorRow>, StoreError>;
    /// Tombstones ordered by id, skipping `offset`, at most `limit`.
    fn tombstones(&self, offset: u64, limit: u32) -> Result<Vec<TombstoneRec>, StoreError>;
    fn tombstone(&self, id: &str) -> Result<Option<TombstoneRec>, StoreError>;
    fn export(&self, opts: &ExportOpts, sink: &mut dyn RecordSink) -> Result<ExportStats, StoreError>;
    // P1a-A11 end
    // P1b-B6: identity (storage §5, model §8)
    /// Core memories in the given states (all when empty): by facet, strongest first, then ref.
    fn core_memories(&self, statuses: &[CoreStatus]) -> Result<Vec<CoreMemory>, StoreError>;
    /// Core memories by row id.
    fn cores(&self, rids: &[CoreRid]) -> Result<Vec<CoreMemory>, StoreError>;
    /// `c-` refs; several on a collision.
    fn core_by_ref(&self, short: &ShortRef) -> Result<Vec<CoreMemory>, StoreError>;
    /// The agent's relationship core memory for an entity, in probation or active (H27).
    fn relationship(&self, counterpart: NodeRid) -> Result<Option<CoreMemory>, StoreError>;
    // SPEC: storage §5 names only `identity_lineage`; the change feed reads `identity_log`.
    /// The identity log, newest first, filtered and paged by `q`.
    fn identity_log(&self, q: &IdentityQuery) -> Result<Vec<IdentityLogRow>, StoreError>;
    fn identity_change(&self, seq: u64) -> Result<Option<IdentityLogRow>, StoreError>;
    /// The memories behind a change, with their weights.
    fn identity_lineage(&self, change: u64) -> Result<Vec<LineageRow>, StoreError>;
    /// Derived aggregates of an entity (H28).
    fn entity_stats(&self, node: NodeRid) -> Result<Option<EntityStats>, StoreError>;
    // P1b-B6 end
    // P1b-B7: forgetting a person (ingestion §14.1)
    /// Texts of `kind` with a row id after `after` that contain any of `forms` (case-insensitive
    /// substring: the core verifies word boundaries), in row order, at most `limit`. Notes are
    /// keyed by scope and section: all matches come back at once.
    fn texts_containing(&self, forms: &[String], kind: TextKind, after: u64, limit: u32) -> Result<Vec<TextRow>, StoreError>;
    fn forget_log(&self, seq: u64) -> Result<Option<ForgetLogEntry>, StoreError>;
    /// Every `forget_log` row, oldest first.
    fn forget_logs(&self) -> Result<Vec<ForgetLogEntry>, StoreError>;
    // P1b-B7 end
    // P1b-B2: appraisal (model §4)
    /// The calibration statistics of one `(model, dimension)` (model §4.3), once it reported any.
    fn self_report_stats(&self, model: &str, dimension: &str) -> Result<Option<SelfReportStat>, StoreError>;
    /// Memories of one trajectory recorded in `[from, to]`, oldest first, at most `limit`: what tagging looks at (model §4.4).
    fn trajectory_window(&self, trajectory: &str, from: Millis, to: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError>;
    /// A `store_meta` value (the backfill's cursor); no migration, the table is key-value.
    fn meta_value(&self, key: &str) -> Result<Option<String>, StoreError>;
    // P1b-B2 end
    // P1b-B3: activation, tiers, exposures and detail archiving (model §6, ingestion §3.8)
    /// The activation columns of the memories that exist (a memory never used has no events).
    fn activations(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, crate::model::activation::Activation)>, StoreError>;
    /// Memories whose `tier_check_at` is at or before `now`, earliest first, at most `limit`.
    fn tier_due(&self, now: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError>;
    /// Of `rids`, the pinned ones (never cold): rules, current time-bounded memories, core
    /// memories and memories of an entity under an open touch watchpoint.
    fn pinned(&self, rids: &[MemRid], now: Millis) -> Result<Vec<MemRid>, StoreError>;
    /// The exposures of the memories, ordered by memory and scope.
    fn exposures_of(&self, rids: &[MemRid]) -> Result<Vec<Exposure>, StoreError>;
    /// Memories whose detail is due for archiving (`archive_at` reached, not yet archived).
    fn archive_due(&self, now: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError>;
    /// Whether each memory's detail is archived (memories without a detail are left out).
    fn detail_archived(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, bool)>, StoreError>;
    // P1b-B3 end
    // P1b-B11: the episode generator E (recall §3.1)
    /// The messages of episodes (not purged) that match the query's terms, best first, at most
    /// `limit`; a message authored by one of `authors` scores 1.5 times its BM25.
    fn lexical_episodes(&self, q: &LexQuery, authors: &[NodeRid], limit: u32) -> Result<Vec<EpisodeHit>, StoreError>;
    /// Evidence-eligible hits, best first. The boolean indicates that the bounded fallback may
    /// have left eligible results beyond its window.
    fn lexical_episode_evidence(
        &self,
        q: &LexQuery,
        authors: &[NodeRid],
        limit: u32,
        scope: EpisodeEvidenceScope,
    ) -> Result<(Vec<EpisodeHit>, bool), StoreError> {
        if q.terms.is_empty() || limit == 0 {
            return Ok((vec![], false));
        }
        let window = limit.saturating_mul(8).max(64);
        let hits = self.lexical_episodes(q, authors, window)?;
        let filled_window = hits.len() == window as usize;
        let mut episodes = std::collections::BTreeMap::new();
        let mut eligible = Vec::new();
        for hit in hits {
            let episode = match episodes.entry(hit.episode) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let payload = self
                        .historical_episode(hit.episode, scope.knowledge_revision)?
                        .filter(|(ep, _)| ep.occurred_at <= scope.effective_at);
                    let checked = match payload {
                        Some((ep, messages))
                            if self
                                .episode_knowledge_revision(hit.episode)?
                                .is_some_and(|k| scope.admits_episode(&ep, k)) =>
                        {
                            Some(messages)
                        }
                        _ => None,
                    };
                    entry.insert(checked)
                }
            };
            if episode
                .as_ref()
                .is_some_and(|messages| messages.iter().any(|m| m.seq == hit.seq && scope.admits_message(m)))
            {
                eligible.push(hit);
                if eligible.len() == limit as usize {
                    return Ok((eligible, false));
                }
            }
        }
        Ok((eligible, filled_window))
    }
    // P1b-B11 end
    // P1b-gaps
    /// The support counts of the memories that exist (a memory starts at 1; every duplicate merged
    /// into it adds 1, ingestion §3.7).
    fn support_counts(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, u32)>, StoreError>;
    // P1b-gaps end
    // F1: feedback marks
    /// The open feedback marks of the memories, ordered by memory, then `at`.
    fn feedback_marks(&self, rids: &[MemRid]) -> Result<Vec<FeedbackMark>, StoreError>;
    // F1 end
    // C2: utility (recall §11)
    /// The utility columns of the memories that exist, by memory (the prior for an unrated one).
    fn utilities(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, Utility)>, StoreError>;
    /// Staged memories, of one trajectory or of every trajectory (`None`), by row id, at most `limit`.
    fn staged(&self, trajectory: Option<&str>, limit: u32) -> Result<Vec<MemRid>, StoreError>;
    // C2 end
    // C4: sources (storage §3.6)
    fn source_by_uri(&self, uri: &str) -> Result<Option<Source>, StoreError>;
    /// Sources by rid, in rid order (missing ones skipped).
    fn sources(&self, rids: &[SourceRid]) -> Result<Vec<Source>, StoreError>;
    fn source_by_ref(&self, short: &str) -> Result<Vec<Source>, StoreError>;
    /// The sources whose entity is `node`, in rid order.
    fn sources_of_node(&self, node: NodeRid) -> Result<Vec<Source>, StoreError>;
    /// C4a2: a source's manifest, by anchor.
    fn source_chunks(&self, source: SourceRid) -> Result<Vec<SourceChunk>, StoreError>;
    // C4 end
}

pub trait WriteTxn: ReadTxn {
    fn savepoint(&mut self) -> Result<Savepoint, StoreError>;
    fn rollback_to(&mut self, sp: Savepoint) -> Result<(), StoreError>;
    fn put_session(&mut self, s: &SessionWrite) -> Result<SessionRid, StoreError>;
    /// `NewMemory.link_hints` written when non-empty.
    fn insert_memories(&mut self, m: &[NewMemory]) -> Result<Vec<MemRid>, StoreError>;
    /// By the link stage, in its applying transaction.
    fn clear_link_hints(&mut self, rids: &[MemRid]) -> Result<(), StoreError>;
    fn update_memories(&mut self, c: &[MemoryChange]) -> Result<u64, StoreError>;
    /// Permanently drops prior assertion versions before exposing a privacy rewrite.
    fn invalidate_assertion_history(&mut self, _rids: &[MemRid]) -> Result<(), StoreError> {
        Ok(())
    }
    fn delete_memories(&mut self, rids: &[MemRid], t: &Tombstone) -> Result<u64, StoreError>;
    fn put_details(&mut self, d: &[DetailWrite]) -> Result<(), StoreError>;
    /// Idempotent by `(name_key, disambig)`: an existing node's rid is returned unchanged.
    fn put_nodes(&mut self, n: &[NewNode]) -> Result<Vec<NodeRid>, StoreError>;
    // SPEC: ingestion §11 upgrades an existing `concept` node's kind from a hint; storage §5 names
    // no method for it (put_nodes is idempotent); E1a adds `set_node_kind`.
    fn set_node_kind(&mut self, node: NodeRid, kind: &str, at: Millis) -> Result<(), StoreError>;
    fn put_mentions(&mut self, m: &[MentionWrite]) -> Result<(), StoreError>;
    fn put_links(&mut self, l: &[LinkWrite]) -> Result<(), StoreError>;
    /// Replaces the spans of the given texts.
    fn put_spans(&mut self, s: &[SpanWrite]) -> Result<(), StoreError>;
    /// Idempotent by name: an existing space's id is returned.
    fn put_space(&mut self, s: &EmbeddingSpace) -> Result<SpaceId, StoreError>;
    // SPEC: storage §5 has `put_vectors(space, &[(MemRid, &[f32])])`; the codes are computed by the
    // core (one implementation of centring for every backend) and passed with the vectors, and the
    // new rows' ids are returned for the resident index. Replaces a memory's vector in the space.
    fn put_vectors(&mut self, space: SpaceId, rows: &[VectorWrite]) -> Result<Vec<VecRid>, StoreError>;
    fn put_signals(&mut self, s: &[SignalWrite]) -> Result<(), StoreError>;
    fn enqueue(&mut self, jobs: &[NewJob]) -> Result<(), StoreError>;
    fn claim(&mut self, w: &WorkerId, kinds: &[JobKind], now: Millis, lease: Millis, max: u32) -> Result<Vec<Lease>, StoreError>;
    /// P2 C7a: takes up to `max` queued memories (oldest first) off the queue and indexes them in
    /// one batch (a retired one is not indexed); returns how many left the queue. A backend that
    /// indexes on write has none.
    fn index_pending(&mut self, max: u32) -> Result<u64, StoreError> {
        let _ = max;
        Ok(0)
    }
    /// False when the lease was lost: the caller must apply nothing.
    fn finish(&mut self, job: JobRid, token: &LeaseToken, outcome: &JobOutcome) -> Result<bool, StoreError>;
    /// Extends a held lease to `now + lease`; `None` when the lease was lost.
    fn renew_lease(&mut self, job: JobRid, token: &LeaseToken, now: Millis, lease: Millis) -> Result<Option<Millis>, StoreError>;
    /// Stores a payload with a job leased under `token`, durably and in the transaction; false when
    /// the lease is not held. It is dropped when the job is claimed again or finished.
    fn set_job_payload(&mut self, job: JobRid, token: &LeaseToken, payload: &str) -> Result<bool, StoreError>;
    /// Inserts an episode and its messages (and the memories of each message).
    fn put_episode(&mut self, e: &NewEpisode) -> Result<EpisodeRid, StoreError>;
    fn set_episode_state(&mut self, rid: EpisodeRid, state: EpisodeState, extracted_at: Option<Millis>) -> Result<(), StoreError>;
    /// Records that `memory` is supported by messages `seqs` of `episode`.
    fn put_evidence(&mut self, memory: MemRid, episode: EpisodeRid, seqs: &[u32]) -> Result<(), StoreError>;
    fn append_events(&mut self, e: &[NewEvent]) -> Result<EventSeq, StoreError>;
    fn append_ops(&mut self, e: &OpsEntry) -> Result<Revision, StoreError>;
    // P1a-A9: working memory
    /// Stages a delta for its session; deltas of other sessions are never touched.
    fn put_note_delta(&mut self, d: &NoteDelta) -> Result<(), StoreError>;
    /// Applies only `session`'s deltas of the scope, in order, to the committed text (merge rules
    /// of `model::notes`), deletes them, and reports what changed. `max_tokens` bounds a section.
    fn commit_notes(
        &mut self,
        scope: NoteScope,
        session: SessionRid,
        now: Millis,
        by: &str,
        max_tokens: u32,
    ) -> Result<NoteCommitReport, StoreError>;
    fn put_watchpoint(&mut self, w: &NewWatchpoint) -> Result<WatchRid, StoreError>;
    /// Replaces the schedule of an existing scheduled watchpoint in this transaction.
    fn update_watch_schedule(&mut self, w: WatchRid, schedule: &WatchSchedule) -> Result<(), StoreError>;
    /// Marks a watchpoint done; false when it is unknown or already done.
    fn finish_watchpoint(&mut self, w: WatchRid, now: Millis) -> Result<bool, StoreError>;
    /// Deletes the watchpoint and records its tombstone; false when it is unknown.
    fn delete_watchpoint(&mut self, w: WatchRid, t: &Tombstone) -> Result<bool, StoreError>;
    // P1a-A9 end
    // P1a-A10: maintenance and purge
    /// Rebuilds the derived indexes (the full-text tables) from the rows; the result equals a fresh build.
    fn rebuild_derived(&mut self) -> Result<RebuildReport, StoreError>;
    /// The hourly purge (ingestion §12).
    fn purge_expired(&mut self, p: &PurgePolicy) -> Result<PurgeReport, StoreError>;
    /// Frees an idempotency key whose replay window ended, so the key can be used again.
    fn clear_idempotency(&mut self, caller: &CredentialId, key: &str) -> Result<(), StoreError>;
    /// Dead jobs back to ready with their attempts reset; returns how many.
    fn requeue_dead(&mut self, now: Millis) -> Result<u64, StoreError>;
    /// Deletes all of the agent's content (memories, episodes, entities but the self node, notes,
    /// watchpoints, jobs, vectors) with tombstones for memories and episodes; the store, its
    /// sessions, `ops_log` and events remain. Returns how many memories were purged.
    fn purge_all_content(&mut self, now: Millis, reason: &str) -> Result<u64, StoreError>;
    // P1a-A10 end
    // P1a-A2: background runtime
    /// Returns every job leased by `worker` to the ready state (a restart reclaims what the
    /// previous process held; graceful shutdown releases its own). A job whose `(kind, target)`
    /// has a ready job behind it is dropped (ingestion §5). Returns how many were released.
    fn release_leases(&mut self, worker: &WorkerId) -> Result<u64, StoreError>;
    // P1a-A11: import (storage §14)
    /// Records a deletion without deleting anything (an import's tombstones).
    fn put_tombstone(&mut self, t: &TombstoneRec) -> Result<(), StoreError>;
    /// Applies one record of a stream by the policy (idempotent by id): redaction re-runs on its
    /// texts, ids resolve to this store's rows, and nothing is re-appraised or re-linked.
    fn import(&mut self, r: &ExportRecord, policy: ConflictPolicy) -> Result<ImportEffect, StoreError>;
    // P1a-A11 end
    // P1b-B5: entity links (storage §5, ingestion §11)
    /// Adds aliases to nodes (idempotent by alias key and node); the node's trigram names follow.
    fn put_aliases(&mut self, a: &[AliasWrite]) -> Result<(), StoreError>;
    /// C6b: merges `from` (unmerged) into `into` (unmerged) by setting `merged_into`; the nodes
    /// merged into `from` are re-pointed to `into` and returned for an undo. Nothing else changes.
    fn merge_node(&mut self, from: NodeRid, into: NodeRid, now: Millis) -> Result<Vec<NodeRid>, StoreError>;
    /// C6b: undoes [`WriteTxn::merge_node`]: `from` is unmerged and `moved` point to it again.
    fn unmerge_node(&mut self, from: NodeRid, moved: &[NodeRid], now: Millis) -> Result<(), StoreError>;
    /// Links external identities to nodes. An identity another node holds answers `conflict`;
    /// the same node again is a no-op.
    fn put_identities(&mut self, i: &[IdentityLink]) -> Result<(), StoreError>;
    /// Sets a node's display name and name key (the caller keeps the old name as an alias).
    fn set_node_name(&mut self, node: NodeRid, name: &str, name_key: &str, at: Millis) -> Result<(), StoreError>;
    // P1b-B5 end
    // P1b-B6: identity
    /// Inserts a core memory (one live row per memory; a relationship needs its counterpart).
    fn put_core(&mut self, c: &NewCore) -> Result<CoreRid, StoreError>;
    fn update_cores(&mut self, c: &[CoreChange]) -> Result<(), StoreError>;
    /// Appends a row to the identity log with its lineage; returns its `seq`.
    fn log_identity(&mut self, row: &NewIdentityLog, lineage: &[LineageRow]) -> Result<u64, StoreError>;
    /// Adds (or replaces, by memory id) lineage rows of an existing log row (import).
    fn put_lineage(&mut self, change: u64, lineage: &[LineageRow]) -> Result<(), StoreError>;
    /// Folds deltas into the entities' stats (additive counters, extremes for instants and salience).
    fn put_entity_stats(&mut self, s: &[EntityStatsDelta]) -> Result<(), StoreError>;
    // P1b-B6 end
    // P1b-B7: forgetting a person
    /// Replaces texts (pseudonymisation only): hashes and lexical rows follow, the memory's vectors
    /// are deleted, `row_version` is bumped. Returns the rows rewritten.
    fn rewrite_texts(&mut self, t: &[TextRewrite]) -> Result<u64, StoreError>;
    /// Moves up to `limit` rows that refer to `from` (mentions, claim ends, message authors,
    /// counterparts, watchpoints) to `into`, and folds `from`'s stats into `into`'s when done.
    fn repoint_node(&mut self, from: NodeRid, into: NodeRid, limit: u32) -> Result<RepointReport, StoreError>;
    /// Deletes a node with its names, aliases, identities, trigram rows and spans; writes the tombstone.
    fn erase_node(&mut self, node: NodeRid, t: &Tombstone) -> Result<(), StoreError>;
    /// Inserts a `forget_log` row (`seq` 0), or replaces the row with its `seq`; a `seq` the log does
    /// not hold yet is inserted with it when it is the next one (import); returns the `seq`.
    fn log_forget(&mut self, e: &ForgetLogEntry) -> Result<u64, StoreError>;
    // P1b-B7 end
    // P1b-B2: appraisal (model §4)
    /// Upserts the calibration statistics of `(model, dimension)`.
    fn put_self_report_stats(&mut self, model: &str, dimension: &str, s: &SelfReportStat) -> Result<(), StoreError>;
    /// Sets a `store_meta` value.
    fn set_meta_value(&mut self, key: &str, value: &str) -> Result<(), StoreError>;
    // P1b-B2 end
    // P1b-B3
    /// Replaces a memory's activation columns (no `row_version` bump: activation is bookkeeping).
    fn put_activation(&mut self, rid: MemRid, a: &crate::model::activation::Activation) -> Result<(), StoreError>;
    /// Records that memories were shown in a scope at a rank; a repeat keeps the first rank.
    fn log_exposures(&mut self, scope: &ExposureScope, rows: &[(MemRid, u32)], now: Millis) -> Result<(), StoreError>;
    /// Sets when a memory's detail is archived, and whether it is.
    fn set_archive(&mut self, rid: MemRid, archive_at: Option<Millis>, archived: bool) -> Result<(), StoreError>;
    // P1b-B3 end
    // P1b-B11
    /// Records who authored messages of an episode (`episode_messages.author_rid`): `(seq, node)`.
    fn set_message_authors(&mut self, episode: EpisodeRid, authors: &[(u32, NodeRid)]) -> Result<(), StoreError>;
    // P1b-B11 end
    // F1: feedback marks
    /// Adds marks (a mark on a memory that does not exist is skipped).
    fn put_feedback_marks(&mut self, m: &[FeedbackMark]) -> Result<(), StoreError>;
    /// Deletes every mark of the memories; returns how many.
    fn clear_feedback_marks(&mut self, rids: &[MemRid]) -> Result<u64, StoreError>;
    /// Deletes every `query` mark that holds any of `terms` (forgetting a person); returns how many.
    fn drop_feedback_terms(&mut self, terms: &[u64]) -> Result<u64, StoreError>;
    // F1 end
    // C2: utility
    /// Replaces a memory's utility columns (no `row_version` bump: utility is bookkeeping).
    fn put_utility(&mut self, rid: MemRid, u: &Utility) -> Result<(), StoreError>;
    // C2 end
    // C4: sources
    /// Inserts a source, or updates the one with the same URI (version, content hash, authority,
    /// rule policy, asserted_by, state, reads, last read; never its id, ref, node or first read);
    /// returns its rid.
    fn put_source(&mut self, s: &Source) -> Result<SourceRid, StoreError>;
    /// C4a2: upserts chunks of a source's manifest by anchor.
    fn put_source_chunks(&mut self, source: SourceRid, chunks: &[SourceChunk]) -> Result<(), StoreError>;
    // C4 end
    /// Drop = rollback.
    fn commit(self: Box<Self>) -> Result<Revision, StoreError>;
    // SPEC: storage §5 has only `commit`; design A (§7.3) hands the durable commit to a pool, so
    // the port splits it: everything but the durable `COMMIT` happens here, on the lane thread.
    fn prepare_commit(self: Box<Self>) -> Result<CommitStep, StoreError>;
}
