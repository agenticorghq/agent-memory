//! The records of `agent-memory-export/1` (storage §14; P1a A11) as typed values, with ids in
//! place of row ids so a stream moves between stores and backends. The JSON lines form is the
//! server's (`agent-memory-server/src/export_json.rs`); the stores and the core speak these types.

use std::collections::BTreeMap;

use crate::model::enums::*;
use crate::model::episode::EpisodeState;
use crate::model::graph::{LinkType, SpanTarget};
use crate::model::memory::{Appraisal, LinkHints, Millis, RawTriple};
use crate::model::notes::WatchSchedule;
use crate::model::vectors::SpaceState;
use crate::ports::Uuid;

pub use crate::model::export_p1b::*;

/// `header.format`.
pub const FORMAT: &str = "agent-memory-export";
/// `header.version`.
pub const VERSION: u32 = 1;

/// What a stream carries beyond the memory itself.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Includes {
    pub episodes: bool,
    pub vectors: bool,
    pub events: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub exported_at: Millis,
    pub engine: String,
    pub backend: String,
    pub schema_version: u32,
    pub store_id: String,
    pub agent_id: String,
    pub display_name: String,
    pub includes: Includes,
}

/// The last line: the records written by type, and the blake3 of every byte before this line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Footer {
    pub counts: BTreeMap<String, u64>,
    pub blake3: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRec {
    pub id: String,
    pub parent: Option<String>,
    pub label: Option<String>,
    pub model: Option<String>,
    /// T1: kind, title, link and fork point (written to the export only when set).
    pub thread: crate::model::thread::ThreadMeta,
    pub started_at: Millis,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NodeRec {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub is_self: bool,
    pub disambig: String,
    pub aliases: Vec<String>,
    /// `namespace:external_id`.
    pub identities: Vec<String>,
    pub summary: Option<String>,
    pub trust: Trust,
    pub created_at: Millis,
    pub updated_at: Millis,
}

/// A mention edge of a memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MentionRec {
    pub node: Uuid,
    /// Wire `MentionRole` number.
    pub role: i32,
    pub at: Millis,
}

/// Where a node's name occurs in the memory's gist or detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanRec {
    pub target: SpanTarget,
    pub node: Uuid,
    pub start: u32,
    pub len: u32,
}

/// A memory with the rows that hang off it (mentions, spans, detail, link hints).
#[derive(Debug, Clone, PartialEq)]
pub struct MemoryRec {
    pub id: Uuid,
    pub authority: Authority,
    pub stored_kind: StoredKind,
    pub origin: crate::model::memory::Origin,
    pub trust: Trust,
    pub status: Status,
    pub retired_reason: Option<RetiredReason>,
    pub stage: Stage,
    pub tier: Tier,
    pub sensitivity: Sensitivity,
    pub polarity: Option<Polarity>,
    pub rule_scope: Option<RuleScope>,
    pub rule_key: Option<String>,
    pub text: String,
    pub search_extra: String,
    pub triple: Option<RawTriple>,
    /// The claim edge's subject and object nodes, once linked.
    pub claim: Option<(Uuid, Uuid)>,
    pub confidence: f32,
    pub stack: Option<String>,
    pub epoch: u32,
    pub session: Option<String>,
    pub trajectory: Option<String>,
    pub valid_from: Millis,
    pub valid_to: Option<Millis>,
    pub recorded_at: Millis,
    pub retired_at: Option<Millis>,
    pub appraisal: Appraisal,
    pub tags: Vec<String>,
    pub created_by: String,
    pub stale: bool,
    pub detail: Option<String>,
    pub mentions: Vec<MentionRec>,
    pub spans: Vec<SpanRec>,
    pub link_hints: LinkHints,
    /// C4a: the memory's anchor in a source, with what recreates the source in a store that lacks
    /// it (absent in exports made before C4).
    pub source: Option<AnchorRec>,
}

/// C4a2: a source with its manifest (after its node; before the memories anchored to it).
#[derive(Debug, Clone, PartialEq)]
pub struct SourceRec {
    pub id: Uuid,
    pub node: Uuid,
    pub uri: String,
    pub kind: crate::model::source::SourceKind,
    pub version: Option<String>,
    pub content_hash: String,
    pub authority: crate::model::source::SourceAuthority,
    pub rule_policy: u8,
    pub asserted_by: Option<String>,
    pub state: u8,
    pub reads: u32,
    pub first_read_at: Millis,
    pub last_read_at: Millis,
    pub chunks: Vec<crate::model::source::SourceChunk>,
}

/// C4a: a memory's source anchor in the stream.
#[derive(Debug, Clone, PartialEq)]
pub struct AnchorRec {
    /// The source's id (its `s-` ref).
    pub id: Uuid,
    /// The source's `document` or `file` node (an earlier record).
    pub node: Uuid,
    pub uri: String,
    pub kind: crate::model::source::SourceKind,
    pub version: Option<String>,
    pub anchor: String,
    pub hash: Option<String>,
}

/// `supersedes_rid` of a memory: written after every memory, so the target exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupersedeRec {
    pub memory: Uuid,
    pub supersedes: Uuid,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SignalRec {
    pub memory: Uuid,
    pub channel: String,
    pub value: f32,
    pub valence: Option<f32>,
    pub tags: Vec<String>,
    pub source_kind: String,
    pub source_trust: Trust,
    pub at: Millis,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LinkRec {
    pub from: Uuid,
    pub kind: LinkType,
    pub to: Uuid,
    pub weight: f32,
    pub created_at: Millis,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRec {
    pub seq: u32,
    pub role: String,
    pub source: Trust,
    pub name: Option<String>,
    pub text: String,
    /// The memories the same text was also written as.
    pub memories: Vec<Uuid>,
    /// Who said it: a person or agent node (round 22).
    pub author: Option<Uuid>,
    /// T1: host-injected text, never extracted (written to the export only when true).
    pub injected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeRec {
    pub id: Uuid,
    pub session: Option<String>,
    pub trajectory: Option<String>,
    pub created_by: String,
    pub min_trust: Trust,
    pub bytes: u64,
    pub occurred_at: Millis,
    pub recorded_at: Millis,
    pub state: EpisodeState,
    pub extracted_at: Option<Millis>,
    pub messages: Vec<MessageRec>,
}

/// The messages of an episode that support a memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceRec {
    pub memory: Uuid,
    pub episode: Uuid,
    pub seqs: Vec<u32>,
}

/// A committed note section of the agent (`session` none) or of one session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteRec {
    pub session: Option<String>,
    pub section: String,
    pub committed: String,
    pub updated_at: Millis,
    pub updated_by: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchRec {
    pub id: Uuid,
    pub on_entity: Option<Uuid>,
    pub on_file_glob: Option<String>,
    pub on_tool: Option<String>,
    pub text: String,
    pub one_shot: bool,
    pub trust: Trust,
    pub created_at: Millis,
    pub created_by: String,
    pub done_at: Option<Millis>,
    pub schedule: Option<WatchSchedule>,
}

impl WatchRec {
    /// Validates portable schedule data before it can become a persisted occurrence.
    pub fn validate_schedule(&self) -> Result<(), &'static str> {
        let Some(schedule) = &self.schedule else { return Ok(()) };
        if self.on_entity.is_none() || self.on_file_glob.is_some() || self.on_tool.is_some() || !self.one_shot {
            return Err("a scheduled watchpoint must be one-shot, with an owner and no touch trigger");
        }
        if schedule.revision == 0 {
            return Err("a scheduled watchpoint must have a positive revision");
        }
        // Protobuf Timestamp and the portable JSON codec use years 0001 through 9999.
        let range = -62_135_596_800_000..=253_402_300_799_999;
        if !range.contains(&schedule.due_at)
            || schedule
                .acknowledged_at
                .is_some_and(|at| !range.contains(&at) || at < schedule.due_at)
        {
            return Err("a watchpoint schedule has an invalid due or acknowledgment time");
        }
        if schedule.cancelled && self.done_at.is_none() {
            return Err("a cancelled watchpoint must have a completion timestamp");
        }
        Ok(())
    }
}

/// An embedding space of the stream; its vectors follow, named by `name`.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceRec {
    pub name: String,
    pub model: String,
    pub weights_hash: String,
    pub dims: u32,
    pub pooling: String,
    pub query_prefix: String,
    pub doc_prefix: String,
    pub max_tokens: u32,
    pub code_center: Vec<f32>,
    pub center_hash: String,
    pub state: SpaceState,
    pub created_at: Millis,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VectorRec {
    pub memory: Uuid,
    /// `SpaceRec::name`.
    pub space: String,
    pub vec: Vec<f32>,
}

/// A deletion record (`kind`: `memory`, `episode`, ...): imports cannot resurrect what it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TombstoneRec {
    pub id: String,
    pub kind: String,
    pub deleted_at: Millis,
    pub reason: String,
}

impl TombstoneRec {
    /// The `kind` as the store's static word (`memory`, `episode`, `node`, `watchpoint`, `core`,
    /// `source`); `None` for any other.
    pub fn static_kind(kind: &str) -> Option<&'static str> {
        ["memory", "episode", "node", "watchpoint", "core", "source"]
            .into_iter()
            .find(|k| *k == kind)
    }
}

/// One line of the stream.
#[derive(Debug, Clone, PartialEq)]
pub enum ExportRecord {
    Header(Header),
    Session(SessionRec),
    Node(NodeRec),
    Memory(Box<MemoryRec>),
    /// C4a2.
    Source(Box<SourceRec>),
    Supersede(SupersedeRec),
    Signal(SignalRec),
    Activation(ActivationRec),
    /// F1.
    FeedbackMark(FeedbackMarkRec),
    /// C2.
    Utility(UtilityRec),
    Link(LinkRec),
    Episode(Box<EpisodeRec>),
    Evidence(EvidenceRec),
    Note(NoteRec),
    NoteDelta(NoteDeltaRec),
    Watchpoint(WatchRec),
    Core(CoreRec),
    IdentityLog(IdentityLogRec),
    IdentityLineage(LineageRec),
    EntityStats(EntityStatsRec),
    ForgetLog(ForgetRec),
    Meta(MetaRec),
    Space(SpaceRec),
    Vector(VectorRec),
    Event(EventRec),
    Tombstone(TombstoneRec),
    Footer(Footer),
}

impl ExportRecord {
    /// The record's `type` word.
    pub fn type_name(&self) -> &'static str {
        match self {
            ExportRecord::Header(_) => "header",
            ExportRecord::Session(_) => "session",
            ExportRecord::Node(_) => "node",
            ExportRecord::Memory(_) => "memory",
            ExportRecord::Source(_) => "source",
            ExportRecord::Supersede(_) => "supersede",
            ExportRecord::Signal(_) => "signal",
            ExportRecord::Activation(_) => "activation",
            ExportRecord::FeedbackMark(_) => "feedback_mark",
            ExportRecord::Utility(_) => "utility",
            ExportRecord::Link(_) => "link",
            ExportRecord::Episode(_) => "episode",
            ExportRecord::Evidence(_) => "evidence",
            ExportRecord::Note(_) => "note",
            ExportRecord::NoteDelta(_) => "note_delta",
            ExportRecord::Watchpoint(w) if w.schedule.is_some() => "scheduled_watchpoint",
            ExportRecord::Watchpoint(_) => "watchpoint",
            ExportRecord::Core(_) => "core",
            ExportRecord::IdentityLog(_) => "identity_log",
            ExportRecord::IdentityLineage(_) => "identity_lineage",
            ExportRecord::EntityStats(_) => "entity_stats",
            ExportRecord::ForgetLog(_) => "forget_log",
            ExportRecord::Meta(_) => "meta",
            ExportRecord::Space(_) => "space",
            ExportRecord::Vector(_) => "vector",
            ExportRecord::Event(_) => "event",
            ExportRecord::Tombstone(_) => "tombstone",
            ExportRecord::Footer(_) => "footer",
        }
    }
}

// ---- the port's types -----------------------------------------------------------------------------

/// Tables whose row ids `ReadTxn::export_rids` enumerates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportTable {
    Session,
    Node,
    Memory,
    Episode,
    /// C4a2: sources, by rid.
    Source,
}

/// The sections of a stream, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExportSection {
    Sessions,
    Nodes,
    /// C4a2: sources with their manifests, after the nodes they name.
    Sources,
    Memories,
    /// Supersession pointers and links, a pass over the memories.
    Links,
    Signals,
    /// The activation columns of the memories (round 22) and their feedback marks (F1).
    Activations,
    Episodes,
    Notes,
    /// Staged note deltas (round 22).
    NoteDeltas,
    Watchpoints,
    /// Core memories, the identity log with its lineage, `entity_stats`, the forget log and the
    /// `store_meta` keys (round 22): after the nodes and memories they name.
    Cores,
    IdentityLog,
    EntityStats,
    ForgetLog,
    Meta,
    Spaces,
    Vectors,
    /// Outbox events (only with `events`).
    Events,
    Tombstones,
    Done,
}

/// Where the next page of an export starts: after row id `after` (a tombstone's position is its
/// rank in id order, `space` the embedding space being read).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportCursor {
    pub section: ExportSection,
    pub after: u64,
    pub space: i64,
}

impl Default for ExportCursor {
    fn default() -> Self {
        ExportCursor {
            section: ExportSection::Sessions,
            after: 0,
            space: 0,
        }
    }
}

/// One page of an export (the reader keeps its snapshot only for the page, so a large store never
/// holds one long read transaction): the records from `cursor` on, until about `max_records`.
#[derive(Debug, Clone, Copy)]
pub struct ExportOpts {
    pub episodes: bool,
    pub vectors: bool,
    pub events: bool,
    pub cursor: ExportCursor,
    pub max_records: u32,
}

impl Default for ExportOpts {
    fn default() -> Self {
        ExportOpts {
            episodes: true,
            vectors: false,
            events: false,
            cursor: ExportCursor::default(),
            max_records: 2_000,
        }
    }
}

/// What a page wrote; `next` is `None` when the stream's records are all written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportStats {
    pub records: u64,
    pub next: Option<ExportCursor>,
}

/// Receives the records of an export in order.
pub trait RecordSink {
    fn record(&mut self, r: ExportRecord) -> Result<(), crate::storage::StoreError>;
}

impl RecordSink for Vec<ExportRecord> {
    fn record(&mut self, r: ExportRecord) -> Result<(), crate::storage::StoreError> {
        self.push(r);
        Ok(())
    }
}

/// What import does with a record whose id the target already holds (storage §14).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictPolicy {
    /// Keep the target's (the default).
    Skip,
    /// Replace the target's mutable state with the stream's.
    Overwrite,
    /// Refuse the import.
    Fail,
}

impl ConflictPolicy {
    pub fn parse(w: &str) -> Option<ConflictPolicy> {
        Some(match w {
            "skip" | "" => ConflictPolicy::Skip,
            "overwrite" => ConflictPolicy::Overwrite,
            "fail" => ConflictPolicy::Fail,
            _ => return None,
        })
    }
}

/// What importing one record did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportEffect {
    Applied,
    Skipped,
    Overwritten,
    /// A node of the stream is the target's node `to` (the self node, or the same name): later
    /// records naming `from` mean `to`.
    Remapped {
        from: Uuid,
        to: Uuid,
    },
}
