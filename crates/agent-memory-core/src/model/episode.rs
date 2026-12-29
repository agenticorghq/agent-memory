//! Episodes (ingestion §4): a captured conversation with its messages, the unit of extraction.
//! The evidence an extraction cites is recorded per memory: which messages of which episode
//! support it (`memory_evidence`), and which memories a message was also written as
//! (`episode_message_memories`, the raw turns of a host that stores both).

use crate::model::enums::Trust;
use crate::model::memory::{EpisodeRid, MemRid, Millis};
use crate::ports::Uuid;

/// Where an episode is in its life (storage §7.4: stored, queued, done, dead).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EpisodeState {
    Stored = 0,
    Queued = 1,
    Done = 2,
    Dead = 3,
}

impl EpisodeState {
    pub fn from_int(i: i64) -> Option<Self> {
        Some(match i {
            0 => Self::Stored,
            1 => Self::Queued,
            2 => Self::Done,
            3 => Self::Dead,
            _ => return None,
        })
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Stored => "stored",
            Self::Queued => "queued",
            Self::Done => "done",
            Self::Dead => "dead",
        }
    }
}

/// One episode row.
#[derive(Debug, Clone, PartialEq)]
pub struct Episode {
    pub rid: EpisodeRid,
    pub id: Uuid,
    pub r#ref: String,
    pub session: Option<String>,
    pub trajectory: Option<String>,
    pub created_by: String,
    /// The lowest message trust.
    pub min_trust: Trust,
    pub bytes: u64,
    pub occurred_at: Millis,
    pub recorded_at: Millis,
    pub state: EpisodeState,
    pub extracted_at: Option<Millis>,
}

/// One message of an episode. `memories` are the memories the same text was also written as.
#[derive(Debug, Clone, PartialEq)]
pub struct EpisodeMessage {
    pub seq: u32,
    /// `user`, `assistant`, `tool` or `system`.
    pub role: String,
    pub source: Trust,
    /// A tool's name.
    pub name: Option<String>,
    pub text: String,
    pub memories: Vec<MemRid>,
    /// T1: host-injected text (a carry-over document, a compaction summary): searchable, never
    /// extracted and never evidence.
    pub injected: bool,
}

impl EpisodeMessage {
    /// What the agent asked of a tool, as the hooks write it down. Nobody said it.
    pub fn is_tool_call(&self) -> bool {
        self.role == "assistant" && self.text.starts_with("[tool_use ")
    }
}

/// An episode to insert: the store assigns `rid`.
#[derive(Debug, Clone, PartialEq)]
pub struct NewEpisode {
    pub episode: Episode,
    pub messages: Vec<EpisodeMessage>,
}

/// A memory's evidence: message `seq` of an episode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Evidence {
    pub memory: MemRid,
    pub episode: EpisodeRid,
    pub seq: u32,
}

/// A message found by the episode generator (recall §3.1 `E`).
#[derive(Debug, Clone, PartialEq)]
pub struct EpisodeHit {
    pub episode: EpisodeRid,
    pub episode_ref: String,
    pub seq: u32,
    pub author: Option<crate::model::memory::NodeRid>,
    /// BM25, times 1.5 for a seed's message.
    pub score: f64,
    /// The episode's `occurred_at`.
    pub at: crate::model::memory::Millis,
    pub text: String,
}

/// Eligibility of episode evidence in an already authorized agent store snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EpisodeEvidenceScope {
    pub effective_at: Millis,
    pub knowledge_revision: crate::storage::Revision,
    pub include_untrusted: bool,
}

impl EpisodeEvidenceScope {
    pub fn admits_episode(self, episode: &Episode, known_from: crate::storage::Revision) -> bool {
        episode.occurred_at <= self.effective_at && known_from <= self.knowledge_revision
    }

    pub fn admits_message(self, message: &EpisodeMessage) -> bool {
        !message.injected && (self.include_untrusted || (message.role != "tool" && message.source != Trust::External))
    }
}
