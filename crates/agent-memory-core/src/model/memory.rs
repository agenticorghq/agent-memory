//! The records of one agent store, as the storage port reads and writes them (storage §4, §7.4).

use crate::model::enums::*;
use crate::ports::Uuid;

/// Unix milliseconds on the engine's clock.
pub type Millis = i64;

macro_rules! rid {
    ($($(#[$m:meta])* $name:ident),+) => {$(
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
        pub struct $name(pub u64);
    )+};
}

rid!(
    /// A memory's internal row id (never on the wire).
    MemRid,
    /// A node's internal row id.
    NodeRid,
    /// A session's internal row id.
    SessionRid,
    /// A pipeline job's row id.
    JobRid,
    /// An episode's internal row id.
    EpisodeRid,
    /// A store revision: the `ops_log` sequence (meta.revision).
    Revision,
    /// A `memory_events` sequence number.
    EventSeq,
    /// A `memory_vectors` row id: the resident code index's key and the rerank's primary key.
    VecRid,
    /// C4: a source's internal row id.
    SourceRid
);

/// A claim triple as written (names, not nodes): the link stage resolves it to nodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawTriple {
    pub subject: String,
    pub predicate: String,
    pub object: String,
}

/// Inputs of the link stage recorded at intake (`memory_link_hints`; storage §5, round 13): the
/// `about` names, n- refs and identities as written, and the kind hints of `entity_kinds`
/// (interfaces §8.1). The link stage reads them and clears them in its applying transaction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinkHints {
    pub about: Vec<String>,
    pub entity_kinds: Vec<(String, String)>,
}

impl LinkHints {
    pub fn is_empty(&self) -> bool {
        self.about.is_empty() && self.entity_kinds.is_empty()
    }

    /// The kind hint for a name (compared by name key).
    pub fn kind_of(&self, name: &str) -> Option<&str> {
        let key = crate::text::name_key(name);
        self.entity_kinds
            .iter()
            .find(|(n, _)| crate::text::name_key(n) == key)
            .map(|(_, k)| k.as_str())
    }
}

/// Appraisal columns (model §4). Emotions are wire `Emotion` numbers (0 = none yet).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Appraisal {
    pub salience: f32,
    pub valence: f32,
    pub surprise: f32,
    pub emotion: i32,
    pub emotion2: i32,
}

/// Where a memory came from (storage §7.4 `origin`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Remember = 1,
    Capture = 2,
    Extracted = 3,
    Reflection = 4,
    Projection = 5,
    Import = 6,
    Manifest = 7,
    Admin = 8,
}

/// One memory row. `rid` and `row_version` are assigned by the store on insert.
#[derive(Debug, Clone, PartialEq)]
pub struct Memory {
    pub rid: MemRid,
    pub id: Uuid,
    pub r#ref: String,
    pub authority: Authority,
    pub stored_kind: StoredKind,
    pub origin: Origin,
    pub trust: Trust,
    pub status: Status,
    pub retired_reason: Option<RetiredReason>,
    pub stage: Stage,
    pub tier: Tier,
    pub sensitivity: Sensitivity,
    pub polarity: Option<Polarity>,
    pub rule_scope: Option<RuleScope>,
    pub rule_key: Option<String>,
    /// The gist (≤ 2,000 bytes), redacted and sanitized.
    pub text: String,
    /// 64-bit blake3 of the normalized gist (duplicates, ingestion §3.7).
    pub text_hash: u64,
    /// Entity names, split identifiers and tags, searched with the gist.
    pub search_extra: String,
    /// The triple: as written until the link stage, then the claim edge's node names.
    pub triple: Option<RawTriple>,
    /// Claim endpoints, set by the link stage.
    pub subject_rid: Option<NodeRid>,
    pub object_rid: Option<NodeRid>,
    pub confidence: f32,
    pub stack: Option<String>,
    pub epoch: u32,
    /// The session id (not its rid) and trajectory of the write.
    pub session: Option<String>,
    pub trajectory: Option<String>,
    pub supersedes: Option<MemRid>,
    pub valid_from: Millis,
    pub valid_to: Option<Millis>,
    pub recorded_at: Millis,
    pub retired_at: Option<Millis>,
    pub appraisal: Appraisal,
    pub tags: Vec<String>,
    /// The credential id of the writer (or a worker id).
    pub created_by: String,
    pub has_detail: bool,
    pub stale: bool,
    pub row_version: u64,
    /// C4: the document or file chunk the memory came from (storage §3.6).
    pub source: Option<crate::model::source::MemSource>,
}

/// A memory to insert: the store assigns `rid` and `row_version`; `link_hints` are written to
/// `memory_link_hints` when non-empty (storage §5, round 13).
#[derive(Debug, Clone, PartialEq)]
pub struct NewMemory {
    pub memory: Memory,
    pub link_hints: LinkHints,
}

impl Memory {
    pub fn kind(&self) -> Kind {
        Kind::of(self.authority, self.stored_kind)
    }

    pub fn is_rule(&self) -> bool {
        self.authority == Authority::Rule
    }

    /// Valid at `t`: `valid_from <= t` and (`valid_to` null or `> t`) (architecture §2.1).
    pub fn valid_at(&self, t: Millis) -> bool {
        self.valid_from <= t && self.valid_to.is_none_or(|to| to > t)
    }
}

/// A change to existing memories (stage, tier, appraisal, status, validity, stale).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MemoryChange {
    pub rid: MemRid,
    pub stage: Option<Stage>,
    pub tier: Option<Tier>,
    /// New status, its retired reason and `retired_at`.
    pub status: Option<(Status, Option<RetiredReason>, Option<Millis>)>,
    /// `Some(None)` clears `valid_to`.
    pub valid_to: Option<Option<Millis>>,
    pub appraisal: Option<Appraisal>,
    pub stale: Option<bool>,
    /// The claim edge written by the link stage (`subject_rid`, `predicate`, `object_rid`).
    pub claim: Option<Option<Claim>>,
    /// `supersedes_rid` (the link stage's supersession).
    pub supersedes: Option<Option<MemRid>>,
    /// Added to `support_count` (a merged duplicate, ingestion §3.7).
    pub support_add: Option<u32>,
    /// C3: re-stamps the memory's epoch (a suspect lesson restored or proven again).
    pub epoch: Option<u32>,
    pub tags: Option<Vec<String>>,
}

/// The tag of a memory its owner pinned: it stays warm, its detail is never archived and no background
/// review closes it.
pub const PINNED_TAG: &str = "pinned";

/// The tag of a memory that says how a user wants the agent to work or answer from now on ("always answer in
/// Spanish"). `context` lists these at the start of every conversation.
pub const WISH_TAG: &str = "standing-wish";

/// A claim edge's ends (storage §3.1): the predicate with its subject and object nodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub subject: NodeRid,
    pub predicate: String,
    pub object: NodeRid,
}

/// A memory's verbatim detail (≤ 64 KiB, redacted).
#[derive(Debug, Clone, PartialEq)]
pub struct DetailWrite {
    pub memory: MemRid,
    pub detail: String,
}

/// A deletion record: imports cannot resurrect what was purged.
#[derive(Debug, Clone, PartialEq)]
pub struct Tombstone {
    pub kind: &'static str,
    pub deleted_at: Millis,
    pub reason: String,
}

/// An entity node (storage §3.1).
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub rid: NodeRid,
    pub id: Uuid,
    pub r#ref: String,
    pub name: String,
    pub name_key: String,
    pub disambig: String,
    pub kind: String,
    pub is_self: bool,
    pub aliases: Vec<String>,
    pub identities: Vec<String>,
    pub summary: Option<String>,
    pub trust: Trust,
    pub created_at: Millis,
    pub updated_at: Millis,
}

/// A node to insert: the store assigns `rid`.
pub type NewNode = Node;

/// A mention edge: memory → node with a role (wire `MentionRole` number).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mention {
    pub node: NodeRid,
    pub memory: MemRid,
    pub role: i32,
    pub at: Millis,
}

pub type MentionWrite = Mention;

/// A session upsert (provenance and working-memory scope).
#[derive(Debug, Clone, PartialEq)]
pub struct SessionWrite {
    pub id: String,
    pub parent: Option<String>,
    pub label: Option<String>,
    pub model: Option<String>,
    /// T1: kind, title, link and fork point; absent fields keep the session's.
    pub thread: crate::model::thread::ThreadMeta,
    pub now: Millis,
}

/// An appraisal signal (model §4.2), e.g. the self-report of `remember`.
#[derive(Debug, Clone, PartialEq)]
pub struct SignalWrite {
    pub memory: MemRid,
    pub channel: String,
    pub value: f32,
    pub valence: Option<f32>,
    pub tags: Vec<String>,
    pub source_kind: String,
    pub source_trust: Trust,
    pub at: Millis,
}

/// Welford statistics of one self-report dimension (model §4.3; `self_report_stats`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SelfReportStat {
    pub n: u64,
    pub mean: f64,
    /// The sum of squared deviations from the running mean.
    pub m2: f64,
    pub updated_at: Millis,
}

/// Where a memory was shown: `t:<trajectory>` or `s:<session id>` (`exposures.scope`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ExposureScope(pub String);

/// One exposure row: the memory was shown at `first_rank` in `scope`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exposure {
    pub scope: ExposureScope,
    pub memory: MemRid,
    pub first_rank: u32,
    pub shown_at: Millis,
}
