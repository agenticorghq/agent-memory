//! P1b-B11: the episode generator's lexical search (recall §3.1 `E`): the query's terms against
//! `episode_fts`, messages of purged episodes left out, the score of a message authored by a seed
//! person or agent multiplied by 1.5.

use agent_memory_core::storage::*;
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection};

use crate::lexical::match_expr;
use crate::rows::{err, marks};

/// The multiplier of a message authored by a seed (recall §3.1).
pub const AUTHOR_BOOST: f64 = 1.5;

pub fn lexical_episodes(c: &Connection, q: &LexQuery, authors: &[NodeRid], limit: u32) -> Result<Vec<EpisodeHit>, StoreError> {
    if q.terms.is_empty() || limit == 0 {
        return Ok(vec![]);
    }
    // The top `4 × limit` by BM25 are candidates: the boost may lift an author's message from
    // behind the first `limit`.
    let n = limit.saturating_mul(4).max(16);
    let mut st = c
        .prepare_cached("SELECT rowid, -bm25(episode_fts) FROM episode_fts WHERE episode_fts MATCH ?1 ORDER BY bm25(episode_fts) LIMIT ?2")
        .map_err(|e| err("lexical_episodes", e))?;
    let rows = st
        .query_map(params![match_expr(&q.terms), i64::from(n)], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?))
        })
        .and_then(|it| it.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|e| err("lexical_episodes", e))?;
    let mut hits = Vec::new();
    for chunk in rows.chunks(500) {
        let sql = format!(
            "SELECT m.rid, m.episode_rid, m.seq, m.author_rid, m.text, e.ref, e.occurred_at
             FROM episode_messages m JOIN episodes e ON e.rid = m.episode_rid
             WHERE e.purged_at IS NULL AND m.rid IN ({})",
            marks(chunk.len())
        );
        let ids: Vec<Value> = chunk.iter().map(|r| Value::Integer(r.0)).collect();
        let mut st = c.prepare_cached(&sql).map_err(|e| err("lexical_episodes", e))?;
        let found = st
            .query_map(params_from_iter(ids.iter()), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    EpisodeHit {
                        episode: EpisodeRid(r.get::<_, i64>(1)? as u64),
                        seq: r.get::<_, i64>(2)? as u32,
                        author: r.get::<_, Option<i64>>(3)?.map(|a| NodeRid(a as u64)),
                        text: r.get(4)?,
                        episode_ref: r.get(5)?,
                        at: r.get(6)?,
                        score: 0.0,
                    },
                ))
            })
            .map_err(|e| err("lexical_episodes", e))?;
        for f in found {
            let (rid, mut hit) = f.map_err(|e| err("lexical_episodes", e))?;
            let base = chunk.iter().find(|r| r.0 == rid).map_or(0.0, |r| r.1);
            hit.score = if hit.author.is_some_and(|a| authors.contains(&a)) {
                base * AUTHOR_BOOST
            } else {
                base
            };
            hits.push(hit);
        }
    }
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.episode.cmp(&b.episode)).then(a.seq.cmp(&b.seq)));
    hits.truncate(limit as usize);
    Ok(hits)
}

pub fn message_authors(c: &Connection, episode: EpisodeRid) -> Result<Vec<(u32, NodeRid)>, StoreError> {
    let mut st = c
        .prepare_cached("SELECT seq, author_rid FROM episode_messages WHERE episode_rid = ? AND author_rid IS NOT NULL ORDER BY seq")
        .map_err(|e| err("message_authors", e))?;
    let rows = st
        .query_map([episode.0 as i64], |r| {
            Ok((r.get::<_, i64>(0)? as u32, NodeRid(r.get::<_, i64>(1)? as u64)))
        })
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("message_authors", e))?;
    Ok(rows)
}

pub fn set_message_authors(c: &Connection, episode: EpisodeRid, authors: &[(u32, NodeRid)]) -> Result<(), StoreError> {
    let mut st = c
        .prepare_cached("UPDATE episode_messages SET author_rid = ?1 WHERE episode_rid = ?2 AND seq = ?3")
        .map_err(|e| err("set_message_authors", e))?;
    for (seq, node) in authors {
        st.execute(params![node.0 as i64, episode.0 as i64, i64::from(*seq)])
            .map_err(|e| err("set_message_authors", e))?;
    }
    Ok(())
}
