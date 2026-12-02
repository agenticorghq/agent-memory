//! Graph records of the storage port (storage §3.1, §3.4, §3.5): claim edges, memory links and
//! mention spans.

use crate::model::enums::{Status, Trust};
use crate::model::memory::{MemRid, Millis, NodeRid};

/// Which way a hop goes from the given nodes (or memories, for links).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Claims whose subject is one of the nodes (links from the memories).
    Out,
    /// Claims whose object is one of the nodes (links to the memories).
    In,
    Both,
}

/// A claim edge: a memory row with subject, predicate and object (storage §3.1), with the
/// columns the covering indexes `mem_edges_out` / `mem_edges_in` carry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub memory: MemRid,
    pub subject: NodeRid,
    pub predicate: String,
    pub object: NodeRid,
    pub valid_from: Millis,
    pub valid_to: Option<Millis>,
    pub recorded_at: Millis,
    pub trust: Trust,
    pub status: Status,
}

/// Memory link types (storage §3.4, `links.type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LinkType {
    DerivedFrom = 1,
    Supports = 2,
    Contradicts = 3,
    Supersedes = 4,
    SameEvent = 5,
    FollowedBy = 6,
    Exemplifies = 7,
    Related = 8,
}

impl LinkType {
    pub fn as_int(self) -> i64 {
        self as i64
    }

    pub fn from_int(i: i64) -> Option<LinkType> {
        Some(match i {
            1 => LinkType::DerivedFrom,
            2 => LinkType::Supports,
            3 => LinkType::Contradicts,
            4 => LinkType::Supersedes,
            5 => LinkType::SameEvent,
            6 => LinkType::FollowedBy,
            7 => LinkType::Exemplifies,
            8 => LinkType::Related,
            _ => return None,
        })
    }
}

/// A typed memory → memory link.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub from: MemRid,
    pub kind: LinkType,
    pub to: MemRid,
    pub weight: f32,
    pub created_at: Millis,
}

pub type LinkWrite = Link;

/// The text a mention span points into (`mention_spans.target`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SpanTarget {
    Gist = 1,
    Detail = 2,
    Message = 3,
}

impl SpanTarget {
    pub fn from_int(i: i64) -> Option<SpanTarget> {
        Some(match i {
            1 => SpanTarget::Gist,
            2 => SpanTarget::Detail,
            3 => SpanTarget::Message,
            _ => return None,
        })
    }
}

/// Where a name or alias of a node occurs: byte offsets, never the text (storage §3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct MentionSpan {
    pub node: NodeRid,
    pub target: SpanTarget,
    /// `memories.rid` (gist, detail) or `episode_messages.rid`.
    pub target_rid: u64,
    pub start: u32,
    pub len: u32,
}

/// The spans of one text; `put_spans` replaces every span of that text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanWrite {
    pub target: SpanTarget,
    pub target_rid: u64,
    /// `(node, start, len)`.
    pub spans: Vec<(NodeRid, u32, u32)>,
}
