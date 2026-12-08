//! Threads and provenance (T1): the in-memory twin of the SQLite store's `threads`.

use std::collections::HashSet;

use agent_memory_core::model::thread::{message_hash, SessionInfo};
use agent_memory_core::storage::*;

use crate::state::State;

/// The session row a write leaves: a fork point names a session the store knows (SQLite resolves
/// it to a row); over an existing row, the start instant stays, thread fields the write leaves out
/// keep the row's, and a fork point is set once.
pub(crate) fn merged(st: &State, s: &SessionWrite, old: Option<&SessionWrite>) -> SessionWrite {
    let mut w = s.clone();
    if w.thread.fork_of.as_ref().is_some_and(|f| !st.sessions.contains_key(&f.session)) {
        w.thread.fork_of = None;
    }
    if let Some(old) = old {
        let (t, o) = (&mut w.thread, &old.thread);
        t.kind = t.kind.or(o.kind);
        t.title = t.title.take().or(o.title.clone());
        t.link = t.link.take().or(o.link.clone());
        t.fork_of = o.fork_of.clone().or(t.fork_of.take());
        w.now = old.now;
    }
    w
}

pub(crate) fn episodes_by_ref(st: &State, r: &str) -> Vec<EpisodeRid> {
    st.episodes.iter().filter(|(_, (e, _))| e.r#ref == r).map(|(rid, _)| *rid).collect()
}

pub(crate) fn session_infos(st: &State, ids: &[String]) -> Vec<SessionInfo> {
    ids.iter()
        .filter_map(|id| {
            let (_, w) = st.sessions.get(id)?;
            let parent = w.parent.clone().filter(|p| st.sessions.contains_key(p));
            Some(SessionInfo {
                id: id.clone(),
                parent,
                label: w.label.clone(),
                thread: w.thread.clone(),
                started_at: w.now,
                last_seen_at: w.now,
                memories: st.memories.values().filter(|m| m.session.as_ref() == Some(id)).count() as u64,
                episodes: st.episodes.values().filter(|(e, _)| e.session.as_ref() == Some(id)).count() as u64,
            })
        })
        .collect()
}

pub(crate) fn seen_messages(st: &State, sessions: &[SessionRid], hashes: &[i64]) -> Vec<i64> {
    let ids: HashSet<&String> = st
        .sessions
        .iter()
        .filter(|(_, (rid, _))| sessions.contains(rid))
        .map(|(id, _)| id)
        .collect();
    let want: HashSet<i64> = hashes.iter().copied().collect();
    let mut out: Vec<i64> = st
        .episodes
        .values()
        .filter(|(e, _)| e.session.as_ref().is_some_and(|s| ids.contains(s)))
        .flat_map(|(_, ms)| ms.iter().map(|m| message_hash(&m.role, &m.text)))
        .filter(|h| want.contains(h))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}
