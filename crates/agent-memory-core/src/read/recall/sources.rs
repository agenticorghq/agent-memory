//! T1-A6 (round 29): where a recalled memory was learned. A memory written in another session
//! than the caller's names that session when the session is a thread: it has a title, a kind other
//! than `main`, or a fork point, `(from thread 'Billing retry')`. Sessions that carry none of
//! these (a store without threads, every benchmark corpus) add nothing, so their text is exactly
//! as before. The tag is engine text after the gist, like the feedback note; `get --trace` opens
//! the thread.

use std::collections::{BTreeSet, HashMap};

use crate::model::thread::{SessionInfo, SessionKind};
use crate::read::said_by::SaidBy;
use crate::sanitize::for_render;
use crate::storage::{Direction, LinkType, MemRid, Memory, Millis, ReadTxn, StoreError};

/// The most distinct sessions looked up for one recall.
const MAX_SESSIONS: usize = 32;
/// The most bytes of a title in a tag.
const TITLE_CUT: usize = 48;

/// Whether a session is worth naming: a thread, a sub-agent, a task, a fork or a titled session.
fn named(s: &SessionInfo) -> bool {
    s.thread.title.is_some() || s.thread.fork_of.is_some() || s.thread.kind.is_some_and(|k| k != SessionKind::Main)
}

/// `(from thread 'Billing retry')`.
pub fn tag_text(s: &SessionInfo) -> String {
    let kind = s.thread.kind.unwrap_or(if s.thread.fork_of.is_some() {
        SessionKind::Thread
    } else {
        SessionKind::Main
    });
    match &s.thread.title {
        Some(t) => {
            let mut end = t.len().min(TITLE_CUT);
            while !t.is_char_boundary(end) {
                end -= 1;
            }
            let dots = if end < t.len() { "..." } else { "" };
            format!("(from {} '{}{dots}')", kind.word(), for_render(&t[..end]).replace('\'', "’"))
        }
        None => format!("(from a {})", kind.word()),
    }
}

/// Adds the tags of the first `k` ranked memories to `notes`, after any note already there.
pub fn tag(
    txn: &dyn ReadTxn,
    ranked: &[(Memory, f64)],
    k: usize,
    own: Option<&str>,
    notes: &mut HashMap<MemRid, String>,
) -> Result<(), StoreError> {
    let head = &ranked[..ranked.len().min(k)];
    let ids: BTreeSet<&str> = head
        .iter()
        .filter_map(|(m, _)| m.session.as_deref())
        .filter(|s| Some(*s) != own)
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = ids.into_iter().take(MAX_SESSIONS).map(str::to_string).collect();
    let tags: HashMap<String, String> = txn
        .session_infos(&ids)?
        .into_iter()
        .filter(named)
        .map(|s| (s.id.clone(), tag_text(&s)))
        .collect();
    for (m, _) in head {
        let Some(t) = m.session.as_ref().and_then(|s| tags.get(s)) else {
            continue;
        };
        let n = notes.entry(m.rid).or_default();
        if n.is_empty() {
            n.push_str(t);
        } else {
            n.insert_str(0, &format!("{t} "));
        }
    }
    Ok(())
}

/// Says who said each of the first `k` memories, where that is known, before any other note.
pub fn speakers(txn: &dyn ReadTxn, ranked: &[(Memory, f64)], k: usize, notes: &mut HashMap<MemRid, String>) -> Result<(), StoreError> {
    let rids: Vec<MemRid> = ranked.iter().take(k).map(|(m, _)| m.rid).collect();
    let said_by = SaidBy::load(txn, &rids)?;
    for rid in rids {
        let Some(note) = said_by.note(rid) else { continue };
        let n = notes.entry(rid).or_default();
        *n = if n.is_empty() { note } else { format!("{note} {n}") };
    }
    Ok(())
}

/// When each of the first `k` memories was last told, of those that were told again by `now`: copies of a memory are merged into
/// it and keep their own day.
pub fn told_again(txn: &dyn ReadTxn, ranked: &[(Memory, f64)], k: usize, now: Millis) -> Result<HashMap<MemRid, Millis>, StoreError> {
    let rids: Vec<MemRid> = ranked.iter().take(k).map(|(m, _)| m.rid).collect();
    let copies = txn.links(&rids, Direction::In, Some(&[LinkType::SameEvent]), u32::MAX)?;
    let into: HashMap<MemRid, MemRid> = copies.iter().map(|l| (l.from, l.to)).collect();
    let mut last: HashMap<MemRid, Millis> = HashMap::new();
    for copy in txn.memories(&into.keys().copied().collect::<Vec<_>>())? {
        if copy.valid_from <= now {
            let day = last.entry(into[&copy.rid]).or_insert(copy.valid_from);
            *day = copy.valid_from.max(*day);
        }
    }
    // A conversation that was imported later can be the older one.
    last.retain(|rid, day| ranked.iter().any(|(m, _)| m.rid == *rid && m.valid_from < *day));
    Ok(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::thread::{ForkOf, ThreadMeta};

    fn info(kind: Option<SessionKind>, title: Option<&str>, fork: bool) -> SessionInfo {
        SessionInfo {
            id: "s".into(),
            parent: None,
            label: None,
            thread: ThreadMeta {
                kind,
                title: title.map(str::to_string),
                link: None,
                fork_of: fork.then(|| ForkOf {
                    session: "main".into(),
                    episode: None,
                    seq: None,
                }),
            },
            started_at: 0,
            last_seen_at: 0,
            memories: 0,
            episodes: 0,
        }
    }

    #[test]
    fn only_threads_are_named_and_titles_are_short() {
        assert!(!named(&info(None, None, false)));
        assert!(!named(&info(Some(SessionKind::Main), None, false)));
        assert!(named(&info(Some(SessionKind::Main), Some("Orchestrator"), false)));
        assert!(named(&info(None, None, true)));
        assert_eq!(
            tag_text(&info(Some(SessionKind::Thread), Some("Billing retry"), true)),
            "(from thread 'Billing retry')"
        );
        assert_eq!(tag_text(&info(None, None, true)), "(from a thread)");
        assert_eq!(tag_text(&info(Some(SessionKind::Subagent), None, false)), "(from a subagent)");
        let long = "x".repeat(80);
        assert_eq!(
            tag_text(&info(Some(SessionKind::Thread), Some(&long), false)),
            format!("(from thread '{}...')", "x".repeat(48))
        );
    }
}
