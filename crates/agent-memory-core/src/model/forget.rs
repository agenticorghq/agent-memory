//! The privacy epoch and records of forgetting a person (P1b B7; ingestion §14.1, storage §5).

use crate::model::memory::Millis;
use crate::storage::{ReadTxn, StoreError, StoreErrorKind};

pub(crate) const PRIVACY_EPOCH_KEY: &str = "privacy_epoch";

/// Missing metadata is the original store generation. Malformed metadata cannot be reset safely.
pub(crate) fn privacy_epoch(txn: &dyn ReadTxn) -> Result<Option<u64>, StoreError> {
    txn.meta_value(PRIVACY_EPOCH_KEY)?
        .map(|value| {
            value
                .parse()
                .ok()
                .filter(|_| value.bytes().all(|b| b.is_ascii_digit()))
                .ok_or_else(|| StoreError::new(StoreErrorKind::Integrity, "invalid privacy epoch"))
        })
        .transpose()
}

pub(crate) fn next_privacy_epoch(txn: &dyn ReadTxn) -> Result<u64, StoreError> {
    privacy_epoch(txn)?
        .unwrap_or_default()
        .checked_add(1)
        .ok_or_else(|| StoreError::new(StoreErrorKind::Integrity, "privacy epoch exhausted"))
}

/// The kinds of stored text a person's name can be in (the residual pass's scan order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TextKind {
    /// A memory's gist (and its `search_extra`).
    Gist = 1,
    /// A memory's detail.
    Detail = 2,
    /// An episode message (and the name of who said it).
    Message = 3,
    /// A committed note (`rid` is the notes scope, `key` its section).
    Note = 4,
    /// A staged note delta.
    NoteDelta = 5,
    /// A watchpoint's text.
    Watchpoint = 6,
    /// An identity-log row's reason (`rid` is its `seq`).
    IdentityReason = 7,
    /// A forget-log row's reason (`rid` is its `seq`).
    ForgetReason = 8,
    /// A stored response kept for idempotent replay (`ops_log`); a match is dropped, not rewritten.
    OpsResponse = 9,
}

impl TextKind {
    pub const ALL: [TextKind; 9] = [
        TextKind::Gist,
        TextKind::Detail,
        TextKind::Message,
        TextKind::Note,
        TextKind::NoteDelta,
        TextKind::Watchpoint,
        TextKind::IdentityReason,
        TextKind::ForgetReason,
        TextKind::OpsResponse,
    ];

    pub fn as_int(self) -> u8 {
        self as u8
    }

    pub fn from_int(i: u8) -> Option<TextKind> {
        Self::ALL.into_iter().find(|k| k.as_int() == i)
    }
}

/// A stored text a scan found, with the key that finds the row again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextRow {
    pub kind: TextKind,
    pub rid: u64,
    /// A note's section; empty for every other kind.
    pub key: String,
    pub text: String,
    /// A gist's `search_extra`, which names entities for the lexical index, or the name of who said a message.
    pub extra: Option<String>,
}

/// A text to replace. For a gist or detail the store updates the hash and the lexical rows,
/// deletes the memory's vectors and bumps its `row_version`.
pub type TextRewrite = TextRow;

/// What one call of `repoint_node` did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RepointReport {
    /// Rows moved by this call (at most the call's limit).
    pub rows: u32,
    /// Nothing refers to the old node any more.
    pub done: bool,
}

/// The state of a `forget_log` row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForgetState {
    Running,
    Completed,
    Failed,
}

impl ForgetState {
    pub fn word(self) -> &'static str {
        match self {
            ForgetState::Running => "running",
            ForgetState::Completed => "completed",
            ForgetState::Failed => "failed",
        }
    }

    pub fn from_word(w: &str) -> Option<ForgetState> {
        Some(match w {
            "running" => ForgetState::Running,
            "completed" => ForgetState::Completed,
            "failed" => ForgetState::Failed,
            _ => return None,
        })
    }
}

/// A row of `forget_log`: never holds an erased name, alias, identity or a hash of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForgetLogEntry {
    /// 0 for a row to insert; the store assigns it.
    pub seq: u64,
    pub at: Millis,
    /// The placeholder node's row id.
    pub placeholder: Option<u64>,
    /// `Person A (forgotten)`.
    pub label: Option<String>,
    pub requested_by: String,
    pub attribution: Option<String>,
    pub reason: String,
    /// A flat JSON object of counts.
    pub counts: String,
    pub state: ForgetState,
    pub start_revision: u64,
    pub checkpoint: Option<String>,
}
