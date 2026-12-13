//! The knowledge clock and the historical assertion projection of one SQLite snapshot.

use agent_memory_core::storage::*;
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};

use crate::read::filter_sql;
use crate::rows::{err, memory};

pub const SCHEMA_VERSION: u32 = 10;
const HISTORY_WINDOW_WIDTH: i64 = 512;

pub fn seed(c: &Connection) -> Result<(), StoreError> {
    let (agent, store): (String, String) = c
        .query_row(
            "SELECT (SELECT value FROM store_meta WHERE key = 'agent_id'),
                    (SELECT value FROM store_meta WHERE key = 'store_id')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| err("knowledge seed", e))?;
    let cutover = knowledge_revision_seed(&agent, &store);
    c.execute(
        "INSERT INTO knowledge_clock VALUES (1, ?1, ?1, (SELECT coalesce(max(rid), 0) FROM memories))",
        [cutover.0 as i64],
    )
    .map_err(|e| err("knowledge seed", e))?;
    Ok(())
}

pub fn advance(c: &Connection) -> Result<(), StoreError> {
    let advanced = c
        .prepare_cached("UPDATE knowledge_clock SET latest = latest + 1 WHERE latest - cutover < 4294967295")
        .and_then(|mut s| s.execute([]))
        .map_err(|e| err("advance knowledge revision", e))?;
    if advanced == 1 {
        return Ok(());
    }
    Err(StoreError::new(StoreErrorKind::Integrity, "knowledge revision clock exhausted"))
}

pub fn bounds(c: &Connection) -> Result<(Revision, Revision), StoreError> {
    c.prepare_cached("SELECT cutover, latest FROM knowledge_clock")
        .and_then(|mut s| {
            s.query_row([], |r| {
                Ok((Revision(r.get::<_, i64>(0)? as u64), Revision(r.get::<_, i64>(1)? as u64)))
            })
        })
        .map_err(|e| err("knowledge revision", e))
}

pub fn episode_revision(c: &Connection, episode: EpisodeRid) -> Result<Option<Revision>, StoreError> {
    c.prepare_cached(
        "SELECT coalesce(k.known_from, (SELECT cutover FROM knowledge_clock))
         FROM episodes e LEFT JOIN episode_knowledge k ON k.episode_rid = e.rid
         WHERE e.rid = ? AND e.purged_at IS NULL",
    )
    .and_then(|mut s| {
        s.query_row([episode.0 as i64], |r| Ok(Revision(r.get::<_, i64>(0)? as u64)))
            .optional()
    })
    .map_err(|e| err("episode knowledge revision", e))
}

pub fn episode_at(c: &Connection, rid: EpisodeRid, revision: Revision) -> Result<Option<(Episode, Vec<EpisodeMessage>)>, StoreError> {
    if !episode_revision(c, rid)?.is_some_and(|k| k <= revision) {
        return Ok(None);
    }
    let Some((episode, mut messages)) = crate::episodes::episode(c, rid)? else {
        return Ok(None);
    };
    let newer: std::collections::BTreeSet<u32> = c
        .prepare_cached(
            "SELECT m.seq FROM episode_messages m JOIN episode_message_knowledge k ON k.message_rid = m.rid
             WHERE m.episode_rid = ? AND k.known_from > ?",
        )
        .and_then(|mut s| s.query_map(params![rid.0 as i64, revision.0 as i64], |r| r.get(0))?.collect())
        .map_err(|e| err("historical episode", e))?;
    messages.retain(|m| !newer.contains(&m.seq));
    Ok(Some((episode, messages)))
}

pub fn evidence(c: &Connection, rids: &[MemRid], revision: Revision) -> Result<Vec<Evidence>, StoreError> {
    let mut statement = c
        .prepare_cached(
            "SELECT e.episode_rid, e.seq FROM memory_evidence e
             LEFT JOIN evidence_knowledge k
               ON k.memory_rid = e.memory_rid AND k.episode_rid = e.episode_rid AND k.seq = e.seq
             WHERE e.memory_rid = ? AND coalesce(k.known_from, 0) <= ? ORDER BY e.episode_rid, e.seq",
        )
        .map_err(|e| err("historical evidence", e))?;
    let mut out = Vec::new();
    for &memory in rids {
        let rows = statement
            .query_map(params![memory.0 as i64, revision.0 as i64], |r| {
                Ok(Evidence {
                    memory,
                    episode: EpisodeRid(r.get::<_, i64>(0)? as u64),
                    seq: r.get::<_, i64>(1)? as u32,
                })
            })
            .map_err(|e| err("historical evidence", e))?;
        for row in rows {
            out.push(row.map_err(|e| err("historical evidence", e))?);
        }
    }
    Ok(out)
}

/// Keep the two knowledge intervals separate until after their indexed restrictions. Stable
/// content is read from the live logical row so a physical deletion also removes every version.
const SNAPSHOTS: &str = "
WITH versions AS (
  SELECT m.rid, m.valid_to, m.status, m.retired_reason, m.retired_at, m.stage, m.tier, m.subject_rid,
         m.predicate, m.object_rid, h.triple AS raw_triple,
         m.supersedes_rid, m.epoch, m.salience, m.valence, m.surprise, m.emotion, m.emotion2, m.stale, m.row_version
  FROM memories m
  LEFT JOIN memory_knowledge k ON k.memory_rid = m.rid
  LEFT JOIN memory_link_hints h ON h.memory_rid = m.rid
  WHERE m.rid BETWEEN ?3 AND ?1 AND coalesce(k.known_from, 0) <= ?2 AND m.authority <> 4
  UNION ALL
  SELECT v.memory_rid, v.valid_to, v.status, v.retired_reason, v.retired_at, v.stage, v.tier, v.subject_rid,
         v.predicate, v.object_rid, v.raw_triple, v.supersedes_rid, v.epoch,
         v.salience, v.valence, v.surprise, v.emotion, v.emotion2, v.stale, v.row_version
  FROM assertion_versions v
  WHERE v.memory_rid BETWEEN ?3 AND ?1 AND v.known_from <= ?2 AND v.known_to > ?2
), snapshot AS (
  SELECT v.*, r.id, r.ref, r.authority, r.kind, r.origin, r.trust, r.sensitivity, r.polarity,
         r.rule_scope, r.rule_key, r.text, r.text_hash, r.search_extra, r.confidence, r.stack,
         r.session_rid, r.trajectory_id, r.valid_from, r.recorded_at, r.tags, r.created_by,
         r.source_rid, r.source_anchor, r.source_hash
  FROM versions v JOIN memories r ON r.rid = v.rid
  WHERE r.retired_reason IS NOT 'retracted'
)
SELECT m.rid, m.id, m.ref, m.authority, m.kind, m.origin, m.trust, m.status,
  m.retired_reason, m.stage, m.tier, m.sensitivity, m.polarity, m.rule_scope, m.rule_key, m.text, m.text_hash,
  m.search_extra, m.subject_rid, m.predicate, m.object_rid,
  coalesce((SELECT name FROM node_name_versions WHERE node_rid = m.subject_rid AND known_to > ?2 ORDER BY known_to LIMIT 1),
           ns.name),
  coalesce((SELECT name FROM node_name_versions WHERE node_rid = m.object_rid AND known_to > ?2 ORDER BY known_to LIMIT 1),
           no.name),
  m.raw_triple,
  m.confidence, m.stack, m.epoch, s.id, m.trajectory_id, m.supersedes_rid, m.valid_from, m.valid_to, m.recorded_at,
  m.retired_at, m.salience, m.valence, m.surprise, m.emotion, m.emotion2, m.tags, m.created_by,
  0, m.stale, m.row_version, m.source_rid, src.uri, m.source_anchor, m.source_hash
FROM snapshot m
LEFT JOIN nodes ns ON ns.rid = m.subject_rid
LEFT JOIN nodes no ON no.rid = m.object_rid
LEFT JOIN sessions s ON s.rid = m.session_rid
LEFT JOIN sources src ON src.rid = m.source_rid
WHERE 1";

pub fn memories(c: &Connection, revision: Revision, filter: &MemoryFilter, through: MemRid, limit: u32) -> Result<Vec<Memory>, StoreError> {
    let (cutover, latest) = bounds(c)?;
    if revision < cutover || revision > latest {
        return Err(StoreError::new(StoreErrorKind::Invalid, "knowledge revision is unavailable"));
    }
    if limit == 0 || (filter.statuses.is_empty() && filter.own_trajectory.is_none()) {
        return Ok(Vec::new());
    }
    // Row IDs increase by insertion order among surviving rows. Seek directly to the right
    // boundary of the old snapshot so many later inserts cannot consume the historical scan.
    let head: i64 = c
        .prepare_cached(
            "SELECT max(legacy_max_rid, coalesce(
                (SELECT memory_rid FROM memory_knowledge WHERE inserted_revision <= ?1
                 ORDER BY inserted_revision DESC, memory_rid DESC LIMIT 1), 0))
             FROM knowledge_clock",
        )
        .and_then(|mut s| s.query_row([revision.0 as i64], |r| r.get(0)))
        .map_err(|e| err("historical memory range", e))?;
    let mut upper = head.min(i64::try_from(through.0).unwrap_or(i64::MAX));
    let mut sql = SNAPSHOTS.to_string();
    let mut args = vec![Value::Null, Value::Integer(revision.0 as i64), Value::Null];
    filter_sql(filter, &mut sql, &mut args);
    sql.push_str(" ORDER BY m.rid DESC LIMIT ?");
    let limit_arg = args.len();
    args.push(Value::Null);

    let mut statement = c.prepare_cached(&sql).map_err(|e| err("historical memories", e))?;
    let mut out = Vec::new();
    let limit = limit as usize;
    loop {
        let lower = upper.saturating_sub(HISTORY_WINDOW_WIDTH - 1);
        args[0] = Value::Integer(upper);
        args[2] = Value::Integer(lower);
        args[limit_arg] = Value::Integer((limit - out.len()) as i64);
        for row in statement
            .query_map(params_from_iter(&args), memory)
            .map_err(|e| err("historical memories", e))?
        {
            out.push(row.map_err(|e| err("historical memories", e))?);
        }
        if out.len() == limit {
            break;
        }

        // A short batch exhausts this range. Use the live row's primary key to skip deletion
        // gaps before continuing the same page. Both version arms require a live logical row.
        let next = c
            .prepare_cached("SELECT rid FROM memories WHERE rid < ? ORDER BY rid DESC LIMIT 1")
            .and_then(|mut s| s.query_row([lower], |r| r.get(0)).optional())
            .map_err(|e| err("historical memory range", e))?;
        let Some(next) = next else { break };
        upper = next;
    }
    Ok(out)
}

/// Rewrite a source's effective history boundary without retaining the previous representation.
pub fn invalidate_memory(c: &Connection, memory: i64) -> Result<(), StoreError> {
    c.prepare_cached("DELETE FROM assertion_versions WHERE memory_rid = ?")
        .and_then(|mut s| s.execute([memory]))
        .map_err(|e| err("invalidate knowledge", e))?;
    c.prepare_cached(
        "INSERT INTO memory_knowledge SELECT m.rid, 0, k.latest + 1 FROM memories m CROSS JOIN knowledge_clock k WHERE m.rid = ?
         ON CONFLICT (memory_rid) DO UPDATE SET known_from = excluded.known_from",
    )
    .and_then(|mut s| s.execute([memory]))
    .map_err(|e| err("invalidate knowledge", e))?;
    Ok(())
}

pub fn invalidate_message(c: &Connection, message: i64) -> Result<(), StoreError> {
    let id: Option<(i64, i64)> = c
        .query_row("SELECT episode_rid, seq FROM episode_messages WHERE rid = ?", [message], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()
        .map_err(|e| err("invalidate source knowledge", e))?;
    let Some((episode, seq)) = id else { return Ok(()) };
    c.prepare_cached(
        "INSERT INTO episode_message_knowledge SELECT ?1, latest + 1 FROM knowledge_clock WHERE slot = 1
         ON CONFLICT (message_rid) DO UPDATE SET known_from = excluded.known_from",
    )
    .and_then(|mut s| s.execute([message]))
    .map_err(|e| err("invalidate source knowledge", e))?;
    let rids: Vec<i64> = c
        .prepare_cached(
            "SELECT memory_rid FROM memory_evidence WHERE episode_rid = ?1 AND seq = ?2
             UNION SELECT memory_rid FROM episode_message_memories WHERE episode_rid = ?1 AND seq = ?2",
        )
        .and_then(|mut s| s.query_map(params![episode, seq], |r| r.get(0))?.collect())
        .map_err(|e| err("invalidate source knowledge", e))?;
    for rid in rids {
        invalidate_memory(c, rid)?;
    }
    Ok(())
}

pub fn purge(c: &Connection) -> Result<(), StoreError> {
    // The self node survives a content purge. Remove its old labels along with all other names.
    // The cutover row bound is also obsolete once all pre-migration memories have been erased.
    c.execute_batch("DELETE FROM node_name_versions; UPDATE knowledge_clock SET legacy_max_rid = 0")
        .map_err(|e| err("purge knowledge history", e))
}

#[cfg(test)]
mod tests;
