//! C4: sources (storage §3.6, ingestion §9): documents and files the agent read. The store keeps
//! the reference, its hashes and the memories anchored to its chunks, never the text.

use super::enums::Trust;
use super::memory::{Millis, NodeRid, SourceRid};
use crate::ports::Uuid;

/// The longest source URI and anchor (storage §7.4).
pub const URI_MAX: usize = 1024;
pub const ANCHOR_MAX: usize = 256;
/// The anchor of a whole-document memory.
pub const WHOLE: &str = "#";

/// What a source is (`sources.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Document,
    File,
    Web,
    Other,
}

impl SourceKind {
    pub fn word(self) -> &'static str {
        match self {
            SourceKind::Document => "document",
            SourceKind::File => "file",
            SourceKind::Web => "web",
            SourceKind::Other => "other",
        }
    }

    pub fn from_word(w: &str) -> Option<SourceKind> {
        Some(match w {
            "document" => SourceKind::Document,
            "file" => SourceKind::File,
            "web" => SourceKind::Web,
            "other" => SourceKind::Other,
            _ => return None,
        })
    }

    /// The kind a URI implies when nobody says: `file:` and `repo:` are files, `http(s):` web
    /// pages, anything else a document.
    pub fn of_uri(uri: &str) -> SourceKind {
        if uri.starts_with("file:") || uri.starts_with("repo:") {
            SourceKind::File
        } else if uri.starts_with("https:") || uri.starts_with("http:") {
            SourceKind::Web
        } else {
            SourceKind::Document
        }
    }

    /// The node kind of the source's entity.
    pub fn node_kind(self) -> &'static str {
        match self {
            SourceKind::File => "file",
            _ => "document",
        }
    }
}

/// The authority an admin client asserted for a source (`sources.authority`): only an admin
/// asserts `system` or `admin`; everything else is `none`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SourceAuthority {
    None = 0,
    System = 1,
    Admin = 2,
}

/// One source row.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub rid: SourceRid,
    pub id: Uuid,
    /// `s-` and the last 10 hex digits of the id.
    pub r#ref: String,
    pub node: NodeRid,
    pub uri: String,
    pub kind: SourceKind,
    pub version: Option<String>,
    /// blake3 of the version last read ("" when nobody gave one).
    pub content_hash: String,
    pub authority: SourceAuthority,
    /// 0 ignore, 1 propose, 2 adopt.
    pub rule_policy: u8,
    pub asserted_by: Option<String>,
    /// 0 current, 1 changed, 2 gone.
    pub state: u8,
    pub reads: u32,
    pub first_read_at: Millis,
    pub last_read_at: Millis,
}

/// One chunk of a source's manifest (`source_chunks`): no text, only its hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceChunk {
    pub anchor: String,
    pub hash: String,
    pub seen_version: Option<String>,
    /// 0 current, 1 changed, 2 removed.
    pub state: u8,
}

/// A memory's anchor in a source: the chunk it came from and the chunk's hash when read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemSource {
    pub source: SourceRid,
    /// The source's URI (read with the memory, never written from here).
    pub uri: String,
    pub anchor: String,
    pub hash: Option<String>,
}

/// Checks a URI: 1 to 1,024 bytes, no whitespace or control characters.
pub fn valid_uri(uri: &str) -> bool {
    !uri.is_empty() && uri.len() <= URI_MAX && !uri.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Checks an anchor: 1 to 256 bytes, no control characters.
pub fn valid_anchor(a: &str) -> bool {
    !a.is_empty() && a.len() <= ANCHOR_MAX && !a.chars().any(char::is_control)
}

/// The entity name of a source: its last path segment without extension, words joined by `_`
/// (`https://x/docs/engineering-handbook.md` → `engineering_handbook`), else the whole URI.
pub fn node_name(uri: &str) -> String {
    let tail = uri.trim_end_matches('/').rsplit(['/', ':']).next().unwrap_or(uri);
    let stem = tail.split(['?', '#']).next().unwrap_or(tail);
    let stem = stem.rsplit_once('.').map_or(stem, |(a, _)| if a.is_empty() { stem } else { a });
    let name: String = stem
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect::<String>()
        .split('_')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("_");
    if name.is_empty() {
        uri.chars().take(128).collect()
    } else {
        name.chars().take(128).collect()
    }
}

/// The trust a source's node gets: the writer's.
pub fn node_trust(writer: Trust) -> Trust {
    writer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_kinds() {
        assert_eq!(node_name("https://x.org/docs/engineering-handbook.md"), "engineering_handbook");
        assert_eq!(node_name("repo:acme/billing/src/rounding.rs"), "rounding");
        assert_eq!(node_name("acme:doc/42"), "42");
        assert_eq!(SourceKind::of_uri("repo:acme/x.rs"), SourceKind::File);
        assert_eq!(SourceKind::of_uri("https://x"), SourceKind::Web);
        assert_eq!(SourceKind::of_uri("acme:doc/1"), SourceKind::Document);
        assert!(valid_uri("acme:doc/1") && !valid_uri("a b") && !valid_uri(""));
    }
}
