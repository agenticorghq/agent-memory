//! Threads and provenance (T1, round 27): a session of the agent is a thread of one persistent
//! agent. Every session writes to the one store; a session only records what kind of thread it is,
//! a human title, the host's link to reopen it, and the message of its parent it was forked from.
//! Memories keep pointing at their session, so each memory's thread and link come by join.

use agent_memory_proto::v1 as wire;

use crate::error::ApiError;

/// The most bytes of a thread title and of a link.
pub const MAX_TITLE: usize = 128;
pub const MAX_LINK: usize = 512;

/// What a session is to its agent (absent on the wire: `Main`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SessionKind {
    #[default]
    Main = 0,
    Thread = 1,
    Subagent = 2,
    Task = 3,
}

impl SessionKind {
    pub fn from_word(w: &str) -> Option<Self> {
        Some(match w {
            "main" => Self::Main,
            "thread" => Self::Thread,
            "subagent" => Self::Subagent,
            "task" => Self::Task,
            _ => return None,
        })
    }

    pub fn from_int(i: i64) -> Option<Self> {
        Some(match i {
            0 => Self::Main,
            1 => Self::Thread,
            2 => Self::Subagent,
            3 => Self::Task,
            _ => return None,
        })
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Thread => "thread",
            Self::Subagent => "subagent",
            Self::Task => "task",
        }
    }
}

/// Where a forked session came from: its parent session and the parent's message it copied up to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkOf {
    pub session: String,
    /// The parent's episode ref (`e-…`) holding the fork point.
    pub episode: Option<String>,
    pub seq: Option<u32>,
}

/// The thread fields of a session; every field absent keeps what the session already has.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ThreadMeta {
    pub kind: Option<SessionKind>,
    pub title: Option<String>,
    pub link: Option<String>,
    pub fork_of: Option<ForkOf>,
}

impl ThreadMeta {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// The thread fields of a request's session, validated.
    pub fn from_wire(s: &wire::Session) -> Result<Self, ApiError> {
        let kind = match s.kind.as_deref().filter(|k| !k.is_empty()) {
            None => None,
            Some(k) => Some(
                SessionKind::from_word(k)
                    .ok_or_else(|| ApiError::invalid("meta.session.kind", "a session kind is main, thread, subagent or task"))?,
            ),
        };
        let title = clean(s.title.as_deref(), MAX_TITLE, "meta.session.title")?;
        let link = clean(s.link.as_deref(), MAX_LINK, "meta.session.link")?;
        let fork_of = match &s.fork_of {
            None => None,
            Some(f) => {
                if f.session.is_empty() || f.session.len() > 128 {
                    return Err(ApiError::invalid("meta.session.fork_of.session", "1 to 128 bytes"));
                }
                if f.session == s.id {
                    return Err(ApiError::invalid(
                        "meta.session.fork_of.session",
                        "a session is not forked from itself",
                    ));
                }
                let episode = f.episode.clone().filter(|e| !e.is_empty());
                if let Some(e) = &episode {
                    if !e.starts_with("e-") || e.len() > 64 {
                        return Err(ApiError::invalid("meta.session.fork_of.episode", "an episode ref (e-…)"));
                    }
                }
                Some(ForkOf {
                    session: f.session.clone(),
                    episode,
                    seq: f.seq,
                })
            }
        };
        Ok(Self {
            kind,
            title,
            link,
            fork_of,
        })
    }
}

fn clean(v: Option<&str>, max: usize, field: &str) -> Result<Option<String>, ApiError> {
    let Some(v) = v.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    if v.len() > max {
        return Err(ApiError::invalid(field, format!("at most {max} bytes")));
    }
    if v.chars().any(char::is_control) {
        return Err(ApiError::invalid(field, "no control characters"));
    }
    Ok(Some(v.to_string()))
}

/// A session as provenance (`get --trace`, `get --session`, `context`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: String,
    pub parent: Option<String>,
    pub label: Option<String>,
    pub thread: ThreadMeta,
    pub started_at: i64,
    pub last_seen_at: i64,
    /// Memories written in the session (any status).
    pub memories: u64,
    pub episodes: u64,
}

impl SessionInfo {
    pub fn to_wire(&self) -> wire::SessionInfo {
        wire::SessionInfo {
            id: self.id.clone(),
            kind: self.thread.kind.map(|k| k.word().to_string()),
            title: self.thread.title.clone(),
            link: self.thread.link.clone(),
            fork_of: self.thread.fork_of.as_ref().map(|f| wire::ForkPoint {
                session: f.session.clone(),
                episode: f.episode.clone(),
                seq: f.seq,
            }),
            parent: self.parent.clone(),
            label: self.label.clone(),
            started_at: Some(agent_memory_proto::time::ms_timestamp(self.started_at)),
            last_seen_at: Some(agent_memory_proto::time::ms_timestamp(self.last_seen_at)),
            memories: self.memories,
            episodes: self.episodes,
            sketch: None,
        }
    }

    /// `thread 'Billing retry' (forked from main)`: how a line names where a memory was learned.
    pub fn name(&self) -> String {
        let kind = self.thread.kind.unwrap_or_default();
        match &self.thread.title {
            Some(t) => format!("{} '{}'", kind.word(), crate::sanitize::for_render(t)),
            None => format!("{} {}", kind.word(), crate::sanitize::for_render(&self.id)),
        }
    }
}

/// The stable hash of a captured message (role and text), used to leave out what a forked
/// session's parent lineage already holds. Positive, so it fits an SQLite integer.
pub fn message_hash(role: &str, text: &str) -> i64 {
    let mut h = blake3::Hasher::new();
    h.update(role.as_bytes());
    h.update(&[0]);
    h.update(text.split_whitespace().collect::<Vec<_>>().join(" ").as_bytes());
    let b = h.finalize();
    let mut x = [0u8; 8];
    x.copy_from_slice(&b.as_bytes()[..8]);
    (u64::from_le_bytes(x) >> 1) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_fields_are_checked() {
        let mut s = wire::Session {
            id: "t1".into(),
            kind: Some("thread".into()),
            title: Some(" Billing retry ".into()),
            link: Some("agentic-org://conv/c1/thread/m9".into()),
            fork_of: Some(wire::ForkPoint {
                session: "main".into(),
                episode: Some("e-0123456789".into()),
                seq: Some(4),
            }),
            ..Default::default()
        };
        let t = ThreadMeta::from_wire(&s).unwrap();
        assert_eq!(t.kind, Some(SessionKind::Thread));
        assert_eq!(t.title.as_deref(), Some("Billing retry"));
        assert_eq!(t.fork_of.as_ref().unwrap().seq, Some(4));
        s.kind = Some("forum".into());
        assert!(ThreadMeta::from_wire(&s).is_err());
        s.kind = None;
        s.fork_of.as_mut().unwrap().session = "t1".into();
        assert!(ThreadMeta::from_wire(&s).is_err());
        s.fork_of = None;
        s.title = Some("a\u{7}b".into());
        assert!(ThreadMeta::from_wire(&s).is_err());
    }

    #[test]
    fn message_hash_ignores_spacing_but_not_role() {
        assert_eq!(message_hash("user", "fix the  build\n"), message_hash("user", "fix the build"));
        assert_ne!(message_hash("user", "fix the build"), message_hash("assistant", "fix the build"));
        assert!(message_hash("user", "x") >= 0);
    }
}
