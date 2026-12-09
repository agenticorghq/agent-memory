//! The records of `agent-memory-export/1` that carry what P1b added (storage §14, round 22): the
//! activation columns, core memories, the identity log with its lineage, `entity_stats`, the forget
//! log, the `store_meta` keys that forgetting a person keeps (`forgotten_seq`, `privacy_epoch`),
//! events and staged note deltas. Row references are ids, as in the other records, so a stream
//! moves between stores and backends.

use crate::model::activation::Activation;
use crate::model::forget::ForgetState;
use crate::model::identity::{CoreStatus, EntityStats, Facet, IdentityChangeKind, LineageRow};
use crate::model::memory::Millis;
use crate::model::notes::{NoteOp, NoteScope};
use crate::ports::Uuid;

/// The activation columns of one memory (after the memories, in memory row order).
#[derive(Debug, Clone, PartialEq)]
pub struct ActivationRec {
    pub memory: Uuid,
    pub activation: Activation,
}

impl ActivationRec {
    /// A memory no use event reached: there is nothing to carry (the `decay` column's default is a
    /// backend's own and is recomputed from the salience at the first use).
    pub fn untouched(a: &Activation) -> bool {
        a.events.is_empty() && a.old_n == 0.0 && a.old_first.is_none() && a.tier_check_at.is_none()
    }
}

/// F1: one open feedback mark of a memory (in the activation pass, after the memory's activation).
#[derive(Debug, Clone, PartialEq)]
pub struct FeedbackMarkRec {
    pub memory: Uuid,
    pub verdict: crate::model::feedback::MarkVerdict,
    pub any: bool,
    /// The question's term hashes (never its text); empty for `any`.
    pub terms: Vec<u64>,
    pub at: Millis,
}

/// C2: a rated memory's utility (in the activation pass, after its feedback marks).
#[derive(Debug, Clone, PartialEq)]
pub struct UtilityRec {
    pub memory: Uuid,
    pub utility: crate::model::utility::Utility,
}

/// A core memory (in row order; the memory and the counterpart come earlier in the stream).
#[derive(Debug, Clone, PartialEq)]
pub struct CoreRec {
    pub id: Uuid,
    pub memory: Uuid,
    pub facet: Facet,
    pub counterpart: Option<Uuid>,
    pub status: CoreStatus,
    pub strength: f32,
    pub evidence_count: u32,
    /// The core memory it evolved from or re-worded (an earlier record).
    pub supersedes: Option<Uuid>,
    /// `identity_log.seq` of its latest change (log sequence numbers are kept).
    pub last_change: Option<u64>,
    pub proposed_at: Millis,
    pub activated_at: Option<Millis>,
    pub probation_until: Option<Millis>,
    pub ended_at: Option<Millis>,
}

/// A row of the identity log. `seq` is kept: an import into an empty store reproduces it.
#[derive(Debug, Clone, PartialEq)]
pub struct IdentityLogRec {
    pub seq: u64,
    pub at: Millis,
    pub change: IdentityChangeKind,
    pub core: Option<Uuid>,
    pub facet: Facet,
    pub actor: String,
    pub reason: String,
    pub text_before: Option<Uuid>,
    pub text_after: Option<Uuid>,
    pub etag_before: String,
    pub etag_after: String,
}

/// A memory behind an identity change (`identity_lineage`), after the log rows.
#[derive(Debug, Clone, PartialEq)]
pub struct LineageRec {
    /// `IdentityLogRec::seq`.
    pub change: u64,
    pub row: LineageRow,
}

/// `entity_stats` of a node (derived, but kept: rebuilding it is not part of an import).
#[derive(Debug, Clone, PartialEq)]
pub struct EntityStatsRec {
    pub node: Uuid,
    pub stats: EntityStats,
}

/// A `forget_log` row; the placeholder node is named by id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForgetRec {
    pub seq: u64,
    pub at: Millis,
    pub placeholder: Option<Uuid>,
    pub label: Option<String>,
    pub requested_by: String,
    pub attribution: Option<String>,
    pub reason: String,
    pub counts: String,
    pub state: ForgetState,
    pub start_revision: u64,
    pub checkpoint: Option<String>,
}

/// A `store_meta` key the engine keeps across a move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaRec {
    pub key: String,
    pub value: String,
}

/// The `store_meta` keys an export carries: the next placeholder number and the privacy epoch.
pub const META_KEYS: [&str; 4] = ["forgotten_seq", "privacy_epoch", crate::model::utility::EVENTS_KEY, "epoch"];

/// An outbox event (only with `includes.events`); `seq` is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRec {
    pub seq: u64,
    pub at: Millis,
    pub kind: i32,
    pub subject: String,
    pub session: Option<String>,
    pub data: Vec<(String, String)>,
}

/// A staged note delta of a session that has not committed (`session` is the staging session).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteDeltaRec {
    pub session: String,
    pub scope: NoteScope,
    pub section: String,
    pub op: NoteOp,
    pub text: String,
    pub if_etag: Option<String>,
    pub created_at: Millis,
}
