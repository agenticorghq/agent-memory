//! P1b-B11: the episode generator's lexical search (recall §3.1 `E`): the query's terms against
//! `episode_fts`, messages of purged episodes left out, the score of a message authored by a seed
//! person or agent multiplied by 1.5.

use agent_memory_core::model::enums::Trust;
use agent_memory_core::storage::*;
use rusqlite::{params, Connection};

use crate::lexical::match_expr;
use crate::rows::err;

/// The multiplier of a message authored by a seed (recall §3.1).
pub const AUTHOR_BOOST: f64 = 1.5;

pub fn lexical_episodes(
    c: &Connection,
    q: &LexQuery,
    authors: &[NodeRid],
    limit: u32,
    scope: Option<EpisodeEvidenceScope>,
) -> Result<Vec<EpisodeHit>, StoreError> {
    if q.terms.is_empty() || limit == 0 {
        return Ok(vec![]);
    }
    // The top `4 × limit` eligible messages by BM25 leave room for the author boost.
    let n = limit.saturating_mul(4).max(16);
    let (knowledge_joins, eligible) = if scope.is_some() {
        (
            "LEFT JOIN episode_knowledge ek ON ek.episode_rid = e.rid
             LEFT JOIN episode_message_knowledge mk ON mk.message_rid = m.rid",
            "AND e.occurred_at <= ?3 AND coalesce(ek.known_from, 0) <= ?4 AND coalesce(mk.known_from, 0) <= ?4
             AND m.injected = 0 AND (?5 OR (m.role != 'tool' AND m.source != ?6))",
        )
    } else {
        ("", "")
    };
    let sql = format!(
        "SELECT m.episode_rid, e.ref, m.seq, m.author_rid, -bm25(episode_fts), e.occurred_at, m.text
         FROM episode_fts
         JOIN episode_messages m ON m.rid = episode_fts.rowid
         JOIN episodes e ON e.rid = m.episode_rid
         {knowledge_joins}
         WHERE episode_fts MATCH ?1 AND e.purged_at IS NULL
         {eligible}
         ORDER BY bm25(episode_fts), m.episode_rid, m.seq
         LIMIT ?2"
    );
    let mut st = c.prepare_cached(&sql).map_err(|e| err("lexical_episodes", e))?;
    let mut args = vec![rusqlite::types::Value::Text(match_expr(&q.terms)), i64::from(n).into()];
    if let Some(scope) = scope {
        args.extend([
            scope.effective_at.into(),
            (scope.knowledge_revision.0.min(i64::MAX as u64) as i64).into(),
            i64::from(scope.include_untrusted).into(),
            Trust::External.as_int().into(),
        ]);
    }
    let mut hits = st
        .query_map(rusqlite::params_from_iter(args), |r| {
            let author = r.get::<_, Option<i64>>(3)?.map(|a| NodeRid(a as u64));
            let base = r.get::<_, f64>(4)?;
            let score = if author.is_some_and(|a| authors.contains(&a)) {
                base * AUTHOR_BOOST
            } else {
                base
            };
            Ok(EpisodeHit {
                episode: EpisodeRid(r.get::<_, i64>(0)? as u64),
                episode_ref: r.get(1)?,
                seq: r.get::<_, i64>(2)? as u32,
                author,
                score,
                at: r.get(5)?,
                text: r.get(6)?,
            })
        })
        .and_then(|it| it.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|e| err("lexical_episodes", e))?;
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
