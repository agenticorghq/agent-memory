//! The identity layer's records (storage §3.6, §7.4; model §8): core memories with their facets,
//! the identity log (the admin's change feed) with its lineage, and `entity_stats`.

use agent_memory_proto::v1 as wire;

use crate::model::enums::Trust;
use crate::model::memory::{MemRid, Millis, NodeRid};
use crate::ports::Uuid;

/// A core memory's row id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CoreRid(pub u64);

/// The six facets (storage ints 1-6, the wire's `Facet` numbers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Facet {
    Purpose = 1,
    Value = 2,
    Relationship = 3,
    Lesson = 4,
    Style = 5,
    SelfKnowledge = 6,
}

impl Facet {
    pub const ALL: [Facet; 6] = [
        Facet::Purpose,
        Facet::Value,
        Facet::Relationship,
        Facet::Lesson,
        Facet::Style,
        Facet::SelfKnowledge,
    ];

    pub fn as_int(self) -> i64 {
        self as i64
    }

    pub fn from_int(i: i64) -> Option<Facet> {
        Self::ALL.into_iter().find(|f| f.as_int() == i)
    }

    pub fn from_wire(w: i32) -> Option<Facet> {
        match wire::Facet::try_from(w).ok()? {
            wire::Facet::Unspecified => None,
            _ => Facet::from_int(i64::from(w)),
        }
    }

    pub fn to_wire(self) -> i32 {
        self as i32
    }

    /// The word of the CLI and the self-model (`self_knowledge`).
    pub fn word(self) -> &'static str {
        match self {
            Facet::Purpose => "purpose",
            Facet::Value => "value",
            Facet::Relationship => "relationship",
            Facet::Lesson => "lesson",
            Facet::Style => "style",
            Facet::SelfKnowledge => "self_knowledge",
        }
    }
}

/// A core memory's state (storage ints 0-5; the wire's `CoreStatus` is one more).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CoreStatus {
    Candidate = 0,
    Probation = 1,
    Active = 2,
    Demoted = 3,
    Superseded = 4,
    Reverted = 5,
}

impl CoreStatus {
    pub fn as_int(self) -> i64 {
        self as i64
    }

    pub fn from_int(i: i64) -> Option<CoreStatus> {
        Some(match i {
            0 => CoreStatus::Candidate,
            1 => CoreStatus::Probation,
            2 => CoreStatus::Active,
            3 => CoreStatus::Demoted,
            4 => CoreStatus::Superseded,
            5 => CoreStatus::Reverted,
            _ => return None,
        })
    }

    pub fn to_wire(self) -> i32 {
        self as i32 + 1
    }

    /// In the self-model: active, and probation (rendered with `(new)`).
    pub fn in_self_model(self) -> bool {
        matches!(self, CoreStatus::Active | CoreStatus::Probation)
    }
}

/// A core memory: an ordinary memory that became part of the identity, with one facet.
#[derive(Debug, Clone, PartialEq)]
pub struct CoreMemory {
    pub rid: CoreRid,
    pub id: Uuid,
    /// `c-` and the last 10 hex digits of the id.
    pub r#ref: String,
    pub memory: MemRid,
    pub facet: Facet,
    /// The relationship facet's person, agent, team or project.
    pub counterpart: Option<NodeRid>,
    pub status: CoreStatus,
    pub strength: f32,
    pub evidence_count: u32,
    /// The version it evolved from (or the one an edit re-worded).
    pub supersedes: Option<CoreRid>,
    /// `identity_log.seq` of its latest change.
    pub last_change: Option<u64>,
    pub proposed_at: Millis,
    pub activated_at: Option<Millis>,
    pub probation_until: Option<Millis>,
    pub ended_at: Option<Millis>,
}

/// A core memory to insert: the store assigns `rid`.
pub type NewCore = CoreMemory;

/// A change of a core memory's state.
#[derive(Debug, Clone, PartialEq)]
pub struct CoreChange {
    pub rid: CoreRid,
    pub status: Option<CoreStatus>,
    pub last_change: Option<u64>,
    /// `Some(None)` clears it.
    pub ended_at: Option<Option<Millis>>,
    pub activated_at: Option<Option<Millis>>,
}

impl CoreChange {
    /// A change of `rid` that changes nothing yet.
    pub fn of(rid: CoreRid) -> Self {
        Self {
            rid,
            status: None,
            last_change: None,
            ended_at: None,
            activated_at: None,
        }
    }
}

/// The kinds of identity change (`identity_log.change`; the wire's `IdentityChangeKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IdentityChangeKind {
    Form = 1,
    Activate = 2,
    Evolve = 3,
    Demote = 4,
    Revert = 5,
    Edit = 6,
}

impl IdentityChangeKind {
    pub fn as_int(self) -> i64 {
        self as i64
    }

    pub fn from_int(i: i64) -> Option<IdentityChangeKind> {
        Some(match i {
            1 => IdentityChangeKind::Form,
            2 => IdentityChangeKind::Activate,
            3 => IdentityChangeKind::Evolve,
            4 => IdentityChangeKind::Demote,
            5 => IdentityChangeKind::Revert,
            6 => IdentityChangeKind::Edit,
            _ => return None,
        })
    }

    pub fn from_wire(w: i32) -> Option<IdentityChangeKind> {
        IdentityChangeKind::from_int(i64::from(w))
    }

    pub fn to_wire(self) -> i32 {
        self as i32
    }

    /// The `identity_log.change` word.
    pub fn word(self) -> &'static str {
        match self {
            IdentityChangeKind::Form => "form",
            IdentityChangeKind::Activate => "activate",
            IdentityChangeKind::Evolve => "evolve",
            IdentityChangeKind::Demote => "demote",
            IdentityChangeKind::Revert => "revert",
            IdentityChangeKind::Edit => "edit",
        }
    }
}

/// One row of the identity log (the admin's change feed).
#[derive(Debug, Clone, PartialEq)]
pub struct IdentityLogRow {
    pub seq: u64,
    pub at: Millis,
    pub change: IdentityChangeKind,
    pub core: Option<CoreRid>,
    pub facet: Facet,
    /// `engine` or an admin credential id.
    pub actor: String,
    pub reason: String,
    /// The texts are memories, never copied into the log.
    pub text_before: Option<MemRid>,
    pub text_after: Option<MemRid>,
    pub etag_before: String,
    pub etag_after: String,
}

/// A log row to append: the store assigns `seq`.
pub type NewIdentityLog = IdentityLogRow;

/// What a memory was to a change (`identity_lineage.role`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineageRole {
    Support = 1,
    Contradict = 2,
    Edit = 3,
}

impl LineageRole {
    pub fn from_int(i: i64) -> Option<LineageRole> {
        Some(match i {
            1 => LineageRole::Support,
            2 => LineageRole::Contradict,
            3 => LineageRole::Edit,
            _ => return None,
        })
    }

    pub fn word(self) -> &'static str {
        match self {
            LineageRole::Support => "support",
            LineageRole::Contradict => "contradict",
            LineageRole::Edit => "edit",
        }
    }
}

/// A memory behind a change, by id (it survives a purge of the memory), with its weight.
#[derive(Debug, Clone, PartialEq)]
pub struct LineageRow {
    pub memory_id: Uuid,
    pub role: LineageRole,
    pub weight: f32,
    pub raw: f32,
    pub trust: Trust,
    pub trigger: bool,
}

/// A read of the identity log, newest first.
#[derive(Debug, Clone, Default)]
pub struct IdentityQuery {
    pub since: Option<Millis>,
    pub facets: Vec<Facet>,
    pub kinds: Vec<IdentityChangeKind>,
    /// Rows with `seq` below this (the cursor).
    pub before: Option<u64>,
    /// Rows with `seq` from this on (a revert reads the changes since the one it undoes).
    pub from: Option<u64>,
    /// Rows at or before this instant (the cross-store cursor).
    pub until: Option<Millis>,
    pub limit: u32,
}

/// Derived per-entity aggregates (storage §7.4 `entity_stats`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EntityStats {
    pub mentions: u32,
    pub interactions: u32,
    pub first_at: Option<Millis>,
    pub last_at: Option<Millis>,
    pub valence_sum: f32,
    pub valence_n: u32,
    pub salience_max: f32,
    /// Counts by emotion label (wire `Emotion` numbers 1-6 at index `n - 1`; index 6 unused).
    pub emotions: [u32; 7],
    pub feedback_pos: u32,
    pub feedback_neg: u32,
}

impl EntityStats {
    pub fn valence_mean(&self) -> f32 {
        if self.valence_n == 0 {
            0.0
        } else {
            self.valence_sum / self.valence_n as f32
        }
    }

    /// Folds a delta in (additive counters, extremes for the instants and the maximum).
    pub fn add(&mut self, d: &EntityStats) {
        self.mentions += d.mentions;
        self.interactions += d.interactions;
        self.first_at = match (self.first_at, d.first_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.last_at = match (self.last_at, d.last_at) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        self.valence_sum += d.valence_sum;
        self.valence_n += d.valence_n;
        self.salience_max = self.salience_max.max(d.salience_max);
        for (a, b) in self.emotions.iter_mut().zip(d.emotions) {
            *a += b;
        }
        self.feedback_pos += d.feedback_pos;
        self.feedback_neg += d.feedback_neg;
    }
}

/// A change to a node's stats: a delta folded in by [`EntityStats::add`].
#[derive(Debug, Clone, PartialEq)]
pub struct EntityStatsDelta {
    pub node: NodeRid,
    pub delta: EntityStats,
}

// P1b-B5
/// An alias to add to a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasWrite {
    pub node: NodeRid,
    pub alias: String,
}

// P1b-B5
/// An external identity (`namespace:id`) to link to a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityLink {
    pub node: NodeRid,
    pub identity: String,
    pub asserted_by: String,
    pub trust: Trust,
    pub at: Millis,
}
