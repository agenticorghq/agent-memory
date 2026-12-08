//! Threads and provenance (T1, migration 0004): session thread fields, episodes by short ref and
//! the message hashes a forked session's capture checks.

use agent_memory_core::model::thread::{ForkOf, SessionInfo, SessionKind, ThreadMeta};
use agent_memory_core::storage::*;
use rusqlite::{params, params_from_iter, Connection};

use crate::rows::{err, integrity};

/// Upserts a session. Thread fields absent from the write keep the session's; a fork point is
/// set once and never moved.
pub fn put_session(c: &Connection, s: &SessionWrite) -> Result<SessionRid, StoreError> {
    let t = &s.thread;
    let fork = t.fork_of.as_ref();
    let rid: i64 = c
        .prepare_cached(
            "INSERT INTO sessions(id, parent_rid, label, model, started_at, last_seen_at, kind, title, link,
                                  fork_rid, fork_episode, fork_seq)
             VALUES (?1, (SELECT rid FROM sessions WHERE id = ?2), ?3, ?4, ?5, ?5, ?6, ?7, ?8,
                     (SELECT rid FROM sessions WHERE id = ?9), ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET last_seen_at = excluded.last_seen_at,
               parent_rid = excluded.parent_rid, label = excluded.label, model = excluded.model,
               kind = COALESCE(excluded.kind, kind), title = COALESCE(excluded.title, title),
               link = COALESCE(excluded.link, link),
               fork_episode = CASE WHEN fork_rid IS NULL THEN excluded.fork_episode ELSE fork_episode END,
               fork_seq = CASE WHEN fork_rid IS NULL THEN excluded.fork_seq ELSE fork_seq END,
               fork_rid = COALESCE(fork_rid, excluded.fork_rid)
             RETURNING rid",
        )
        .and_then(|mut st| {
            st.query_row(
                params![
                    s.id,
                    s.parent,
                    s.label,
                    s.model,
                    s.now,
                    t.kind.map(|k| k as i64),
                    t.title,
                    t.link,
                    fork.map(|f| f.session.as_str()),
                    fork.and_then(|f| f.episode.as_deref()),
                    fork.and_then(|f| f.seq).map(i64::from),
                ],
                |r| r.get(0),
            )
        })
        .map_err(|e| err("put_session", e))?;
    Ok(SessionRid(rid as u64))
}

/// The thread fields of a session row by rid (export).
pub fn thread_of(c: &Connection, rid: SessionRid) -> Result<ThreadMeta, StoreError> {
    c.query_row(
        "SELECT s.kind, s.title, s.link, f.id, s.fork_episode, s.fork_seq FROM sessions s
         LEFT JOIN sessions f ON f.rid = s.fork_rid WHERE s.rid = ?",
        [rid.0 as i64],
        |r| Ok(meta(r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
    )
    .map_err(|e| err("thread_of", e))?
}

fn meta(
    kind: Option<i64>,
    title: Option<String>,
    link: Option<String>,
    fork: Option<String>,
    fork_episode: Option<String>,
    fork_seq: Option<i64>,
) -> Result<ThreadMeta, StoreError> {
    Ok(ThreadMeta {
        kind: kind
            .map(|k| SessionKind::from_int(k).ok_or_else(|| integrity("session kind")))
            .transpose()?,
        title,
        link,
        fork_of: fork.map(|session| ForkOf {
            session,
            episode: fork_episode,
            seq: fork_seq.map(|s| s as u32),
        }),
    })
}

pub fn session_infos(c: &Connection, ids: &[String]) -> Result<Vec<SessionInfo>, StoreError> {
    let mut st = c
        .prepare_cached(
            "SELECT s.rid, p.id, s.label, s.kind, s.title, s.link, f.id, s.fork_episode, s.fork_seq, s.started_at,
                    s.last_seen_at,
                    (SELECT count(*) FROM memories m WHERE m.session_rid = s.rid),
                    (SELECT count(*) FROM episodes e WHERE e.session_rid = s.rid)
             FROM sessions s LEFT JOIN sessions p ON p.rid = s.parent_rid LEFT JOIN sessions f ON f.rid = s.fork_rid
             WHERE s.id = ?",
        )
        .map_err(|e| err("session_infos", e))?;
    let mut out = Vec::new();
    for id in ids {
        let mut rows = st.query([id]).map_err(|e| err("session_infos", e))?;
        let Some(r) = rows.next().map_err(|e| err("session_infos", e))? else {
            continue;
        };
        let g = |e| err("session_infos", e);
        out.push(SessionInfo {
            id: id.clone(),
            parent: r.get(1).map_err(g)?,
            label: r.get(2).map_err(g)?,
            thread: meta(
                r.get(3).map_err(g)?,
                r.get(4).map_err(g)?,
                r.get(5).map_err(g)?,
                r.get(6).map_err(g)?,
                r.get(7).map_err(g)?,
                r.get(8).map_err(g)?,
            )?,
            started_at: r.get(9).map_err(g)?,
            last_seen_at: r.get(10).map_err(g)?,
            memories: r.get::<_, i64>(11).map_err(g)? as u64,
            episodes: r.get::<_, i64>(12).map_err(g)? as u64,
        });
    }
    Ok(out)
}

pub fn episodes_by_ref(c: &Connection, r: &str) -> Result<Vec<EpisodeRid>, StoreError> {
    let mut st = c
        .prepare_cached("SELECT rid FROM episodes WHERE ref = ? ORDER BY rid")
        .map_err(|e| err("episodes_by_ref", e))?;
    let rows = st
        .query_map([r], |r| r.get::<_, i64>(0))
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("episodes_by_ref", e))?;
    Ok(rows.into_iter().map(|r| EpisodeRid(r as u64)).collect())
}

pub fn seen_messages(c: &Connection, sessions: &[SessionRid], hashes: &[i64]) -> Result<Vec<i64>, StoreError> {
    if sessions.is_empty() || hashes.is_empty() {
        return Ok(vec![]);
    }
    let marks = |n: usize| vec!["?"; n].join(",");
    let sql = format!(
        "SELECT DISTINCT m.hash FROM episode_messages m JOIN episodes e ON e.rid = m.episode_rid
         WHERE m.hash IN ({}) AND e.session_rid IN ({})",
        marks(hashes.len()),
        marks(sessions.len())
    );
    let args: Vec<i64> = hashes.iter().copied().chain(sessions.iter().map(|s| s.0 as i64)).collect();
    let mut st = c.prepare(&sql).map_err(|e| err("seen_messages", e))?;
    let rows = st
        .query_map(params_from_iter(args), |r| r.get::<_, i64>(0))
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("seen_messages", e))?;
    Ok(rows)
}
