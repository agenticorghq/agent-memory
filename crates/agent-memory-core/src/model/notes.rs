//! Working memory (P1a A9, interfaces §8.10): notes with per-session deltas, and watchpoints.
//!
//! The merge rules live here, once, so every backend commits notes the same way: a store only
//! reads and writes rows and calls [`commit`] and [`project`].

use crate::model::enums::Trust;
use crate::model::memory::{Millis, NodeRid, SessionRid};
use crate::ports::Uuid;

/// Whose text a note is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NoteScope {
    /// Private to the session that wrote it.
    Session,
    /// Shared by every instance of the agent; committed text appears in the pinned context.
    Agent,
}

/// What a delta does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteOp {
    Set = 1,
    Append = 2,
    Clear = 3,
}

impl NoteOp {
    pub fn from_int(i: i64) -> Option<NoteOp> {
        Some(match i {
            1 => NoteOp::Set,
            2 => NoteOp::Append,
            3 => NoteOp::Clear,
            _ => return None,
        })
    }
}

/// A staged change by one session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteDelta {
    pub scope: NoteScope,
    pub section: String,
    pub session: SessionRid,
    pub op: NoteOp,
    pub text: String,
    /// `set` and `clear`: the committed etag the session saw.
    pub if_etag: Option<String>,
    pub created_at: Millis,
}

/// A section: its committed text and the calling session's staged view of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub scope: NoteScope,
    pub section: String,
    pub committed: String,
    /// The text after this session's deltas, when it has any for the section.
    pub staged: Option<String>,
    pub etag: String,
    pub updated_at: Millis,
    pub updated_by: String,
}

/// What `commit_notes` did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoteCommitReport {
    /// Sections whose committed text changed.
    pub changed: Vec<String>,
    /// Sections where a `set` or `clear` found another etag, or the text would pass the limit.
    pub conflicts: Vec<String>,
}

/// The etag of a committed text: the first 16 hex digits of its blake3.
pub fn etag(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex()[..16].to_string()
}

/// Appends `add` to `text` on a new line.
fn appended(text: &str, add: &str) -> String {
    if text.is_empty() {
        add.to_string()
    } else {
        format!("{text}\n{add}")
    }
}

/// The result of applying one section's deltas to its committed text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merged {
    pub text: String,
    /// A `set` or `clear` whose `if_etag` was not the committed etag was skipped.
    pub conflict: bool,
}

/// Applies a section's deltas, in order, to `committed`. Appends always merge; a `set` or `clear`
/// with an `if_etag` other than the committed text's etag **at the start** is skipped and flagged.
pub fn merge(committed: &str, deltas: &[&NoteDelta]) -> Merged {
    let start_etag = etag(committed);
    let mut text = committed.to_string();
    let mut conflict = false;
    for d in deltas {
        match d.op {
            NoteOp::Append => text = appended(&text, &d.text),
            NoteOp::Set | NoteOp::Clear => {
                if d.if_etag.as_deref().is_some_and(|e| e != start_etag) {
                    conflict = true;
                    continue;
                }
                text = if d.op == NoteOp::Set { d.text.clone() } else { String::new() };
            }
        }
    }
    Merged { text, conflict }
}

/// The session's view of a section without conflict handling (what `get` shows as staged).
pub fn project(committed: &str, deltas: &[&NoteDelta]) -> String {
    let mut text = committed.to_string();
    for d in deltas {
        match d.op {
            NoteOp::Append => text = appended(&text, &d.text),
            NoteOp::Set => text = d.text.clone(),
            NoteOp::Clear => text.clear(),
        }
    }
    text
}

/// A committed row as a store holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteRow {
    pub section: String,
    pub committed: String,
    pub updated_at: Millis,
    pub updated_by: String,
}

/// `get`: the committed rows with the session's staged view, sections in key order. A section
/// with deltas and no committed row appears with empty committed text.
pub fn view(scope: NoteScope, rows: Vec<NoteRow>, deltas: &[NoteDelta]) -> Vec<Note> {
    let mut sections: Vec<String> = rows.iter().map(|r| r.section.clone()).collect();
    for d in deltas {
        if d.scope == scope && !sections.contains(&d.section) {
            sections.push(d.section.clone());
        }
    }
    sections.sort();
    sections
        .into_iter()
        .map(|s| {
            let row = rows.iter().find(|r| r.section == s);
            let committed = row.map(|r| r.committed.clone()).unwrap_or_default();
            let mine: Vec<&NoteDelta> = deltas.iter().filter(|d| d.scope == scope && d.section == s).collect();
            Note {
                scope,
                staged: (!mine.is_empty()).then(|| project(&committed, &mine)),
                etag: etag(&committed),
                updated_at: row.map_or(0, |r| r.updated_at),
                updated_by: row.map(|r| r.updated_by.clone()).unwrap_or_default(),
                section: s,
                committed,
            }
        })
        .collect()
}

/// `commit`: per section with deltas, the new committed text (`None`: unchanged) and whether a
/// conflict was found. `max_tokens` bounds the result; a section over it is left as it was and
/// reported as a conflict.
pub fn commit(rows: &[NoteRow], deltas: &[NoteDelta], max_tokens: u32) -> Vec<(String, Option<String>, bool)> {
    let mut sections: Vec<String> = deltas.iter().map(|d| d.section.clone()).collect();
    sections.sort();
    sections.dedup();
    let mut out = Vec::new();
    for s in sections {
        let committed = rows.iter().find(|r| r.section == s).map(|r| r.committed.as_str()).unwrap_or("");
        let mine: Vec<&NoteDelta> = deltas.iter().filter(|d| d.section == s).collect();
        let m = merge(committed, &mine);
        if crate::text::estimate_tokens(&m.text) > max_tokens {
            out.push((s, None, true));
            continue;
        }
        let new = (m.text != committed).then_some(m.text);
        out.push((s, new, m.conflict));
    }
    out
}

// ---- watchpoints -------------------------------------------------------------------------------

/// A watchpoint's internal row id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct WatchRid(pub u64);

/// A confirmed, time-triggered watchpoint occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchSchedule {
    pub due_at: Millis,
    pub revision: u64,
    pub acknowledged_at: Option<Millis>,
    pub cancelled: bool,
}

/// A prospective-memory trigger or scheduled commitment (interfaces §8.10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watchpoint {
    pub rid: WatchRid,
    pub id: Uuid,
    pub r#ref: String,
    pub on_entity: Option<NodeRid>,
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

/// A watchpoint to insert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewWatchpoint {
    pub id: Uuid,
    pub r#ref: String,
    pub on_entity: Option<NodeRid>,
    pub on_file_glob: Option<String>,
    pub on_tool: Option<String>,
    pub text: String,
    pub one_shot: bool,
    pub trust: Trust,
    pub created_at: Millis,
    pub created_by: String,
    pub schedule: Option<WatchSchedule>,
}

/// What a call touched or spotted.
#[derive(Debug, Default, Clone)]
pub struct Touch<'a> {
    pub entities: &'a [NodeRid],
    pub files: &'a [String],
    pub tools: &'a [String],
}

/// The active watchpoints that match, oldest first, at most `limit` (REMINDERS shows 5).
pub fn fired<'a>(all: &'a [Watchpoint], t: &Touch, limit: usize) -> Vec<&'a Watchpoint> {
    let mut hits: Vec<&Watchpoint> = all
        .iter()
        .filter(|w| w.done_at.is_none() && w.schedule.is_none())
        .filter(|w| {
            w.on_entity.is_some_and(|e| t.entities.contains(&e))
                || w.on_file_glob.as_deref().is_some_and(|g| t.files.iter().any(|f| glob(g, f)))
                || w.on_tool.as_deref().is_some_and(|tool| t.tools.iter().any(|x| x == tool))
        })
        .collect();
    hits.sort_by_key(|w| (w.created_at, w.rid));
    hits.truncate(limit);
    hits
}

/// The core glob matcher (recall §14): `*` within a path segment, `**` across segments, `?` one
/// character, `[...]` a class (`!` or `^` negates, `a-z` ranges). Paths are workspace-relative
/// with `/`; a leading `./` is ignored.
pub fn glob(pattern: &str, path: &str) -> bool {
    let p: Vec<char> = pattern.trim_start_matches("./").chars().collect();
    let s: Vec<char> = path.trim_start_matches("./").chars().collect();
    glob_at(&p, &s)
}

fn glob_at(p: &[char], s: &[char]) -> bool {
    match p.first() {
        None => s.is_empty(),
        Some('*') => {
            let double = p.get(1) == Some(&'*');
            if double {
                let mut rest = &p[2..];
                // `**/` also matches zero segments.
                if rest.first() == Some(&'/') {
                    if glob_at(&rest[1..], s) {
                        return true;
                    }
                    rest = &p[2..];
                }
                (0..=s.len()).any(|i| glob_at(rest, &s[i..]))
            } else {
                let rest = &p[1..];
                let mut i = 0;
                loop {
                    if glob_at(rest, &s[i..]) {
                        return true;
                    }
                    if i >= s.len() || s[i] == '/' {
                        return false;
                    }
                    i += 1;
                }
            }
        }
        Some('?') => !s.is_empty() && s[0] != '/' && glob_at(&p[1..], &s[1..]),
        Some('[') => {
            let Some(close) = p.iter().skip(2).position(|c| *c == ']').map(|i| i + 2) else {
                return !s.is_empty() && s[0] == '[' && glob_at(&p[1..], &s[1..]);
            };
            if s.is_empty() || s[0] == '/' {
                return false;
            }
            let mut class = &p[1..close];
            let negate = matches!(class.first(), Some('!') | Some('^'));
            if negate {
                class = &class[1..];
            }
            let mut hit = false;
            let mut i = 0;
            while i < class.len() {
                if i + 2 < class.len() && class[i + 1] == '-' {
                    hit |= class[i] <= s[0] && s[0] <= class[i + 2];
                    i += 3;
                } else {
                    hit |= class[i] == s[0];
                    i += 1;
                }
            }
            hit != negate && glob_at(&p[close + 1..], &s[1..])
        }
        Some(c) => !s.is_empty() && s[0] == *c && glob_at(&p[1..], &s[1..]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(op: NoteOp, text: &str, if_etag: Option<&str>) -> NoteDelta {
        NoteDelta {
            scope: NoteScope::Agent,
            section: "plan".into(),
            session: SessionRid(1),
            op,
            text: text.into(),
            if_etag: if_etag.map(str::to_string),
            created_at: 0,
        }
    }

    #[test]
    fn appends_merge_and_a_stale_set_conflicts() {
        let a = d(NoteOp::Append, "two", None);
        let m = merge("one", &[&a]);
        assert_eq!(m.text, "one\ntwo");
        assert!(!m.conflict);
        let stale = d(NoteOp::Set, "mine", Some("0000000000000000"));
        let m = merge("one", &[&stale, &a]);
        assert_eq!(m.text, "one\ntwo", "the stale set is skipped, the append merges");
        assert!(m.conflict);
        let fresh = d(NoteOp::Set, "mine", Some(&etag("one")));
        assert_eq!(merge("one", &[&fresh, &a]).text, "mine\ntwo");
        let clear = d(NoteOp::Clear, "", None);
        assert_eq!(merge("one", &[&clear]).text, "");
    }

    #[test]
    fn globs() {
        assert!(glob("src/*.rs", "src/main.rs"));
        assert!(!glob("src/*.rs", "src/a/main.rs"));
        assert!(glob("src/**/*.rs", "src/a/b/main.rs"));
        assert!(glob("src/**/*.rs", "src/main.rs"));
        assert!(glob("**/Cargo.toml", "crates/x/Cargo.toml"));
        assert!(glob("**/Cargo.toml", "Cargo.toml"));
        assert!(glob("a?c", "abc") && !glob("a?c", "a/c"));
        assert!(glob("file[0-9].txt", "file7.txt") && !glob("file[0-9].txt", "filex.txt"));
        assert!(glob("file[!0-9].txt", "filex.txt"));
        assert!(glob("./docs/**", "docs/a/b.md"));
        assert!(!glob("docs/*", "docs"));
    }
}
