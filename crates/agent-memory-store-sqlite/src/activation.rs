//! P1b-B3: activation columns, due tier checks, pinned memories, exposures and detail archiving
//! (model §6, ingestion §3.8, §6).

use agent_memory_core::model::activation::Activation;
use agent_memory_core::storage::*;
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection};

use crate::rows::err;

fn marks(n: usize) -> String {
    vec!["?"; n].join(",")
}

pub fn activations(c: &Connection, rids: &[MemRid]) -> Result<Vec<(MemRid, Activation)>, StoreError> {
    let mut out = Vec::with_capacity(rids.len());
    for chunk in rids.chunks(500) {
        let sql = format!(
            "SELECT rid, act_events, act_old_n, act_old_first, decay, tier_check_at FROM memories WHERE rid IN ({}) ORDER BY rid",
            marks(chunk.len())
        );
        let mut st = c.prepare_cached(&sql).map_err(|e| err("activations", e))?;
        let ids: Vec<i64> = chunk.iter().map(|r| r.0 as i64).collect();
        let rows = st
            .query_map(params_from_iter(ids.iter()), |r| {
                let blob: Option<Vec<u8>> = r.get(1)?;
                Ok((
                    MemRid(r.get::<_, i64>(0)? as u64),
                    Activation {
                        events: blob.map(|b| Activation::decode_events(&b)).unwrap_or_default(),
                        old_n: r.get(2)?,
                        old_first: r.get(3)?,
                        decay: r.get::<_, f64>(4)? as f32,
                        tier_check_at: r.get(5)?,
                    },
                ))
            })
            .map_err(|e| err("activations", e))?;
        for row in rows {
            out.push(row.map_err(|e| err("activations", e))?);
        }
    }
    Ok(out)
}

/// P1b-gaps: the support counts of the memories that exist.
pub fn support_counts(c: &Connection, rids: &[MemRid]) -> Result<Vec<(MemRid, u32)>, StoreError> {
    let mut out = Vec::with_capacity(rids.len());
    for chunk in rids.chunks(500) {
        let sql = format!(
            "SELECT rid, support_count FROM memories WHERE rid IN ({}) ORDER BY rid",
            marks(chunk.len())
        );
        let mut st = c.prepare_cached(&sql).map_err(|e| err("support_counts", e))?;
        let ids: Vec<i64> = chunk.iter().map(|r| r.0 as i64).collect();
        let rows = st
            .query_map(params_from_iter(ids.iter()), |r| {
                Ok((MemRid(r.get::<_, i64>(0)? as u64), r.get::<_, i64>(1)?.max(0) as u32))
            })
            .map_err(|e| err("support_counts", e))?;
        for row in rows {
            out.push(row.map_err(|e| err("support_counts", e))?);
        }
    }
    Ok(out)
}

pub fn put_activation(c: &Connection, rid: MemRid, a: &Activation) -> Result<(), StoreError> {
    let n = c
        .prepare_cached(
            "UPDATE memories SET act_events = ?1, act_old_n = ?2, act_old_first = ?3, decay = ?4, tier_check_at = ?5 WHERE rid = ?6",
        )
        .and_then(|mut st| {
            st.execute(params![
                a.encode_events(),
                a.old_n,
                a.old_first,
                f64::from(a.decay),
                a.tier_check_at,
                rid.0 as i64
            ])
        })
        .map_err(|e| err("put_activation", e))?;
    if n == 0 {
        return Err(StoreError::new(StoreErrorKind::NotFound, "unknown memory"));
    }
    Ok(())
}

pub fn tier_due(c: &Connection, now: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError> {
    let mut st = c
        .prepare_cached(
            "SELECT rid FROM memories WHERE tier_check_at IS NOT NULL AND tier_check_at <= ?1 ORDER BY tier_check_at, rid LIMIT ?2",
        )
        .map_err(|e| err("tier_due", e))?;
    let rows = st
        .query_map(params![now, i64::from(limit)], |r| r.get::<_, i64>(0))
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("tier_due", e))?;
    Ok(rows.into_iter().map(|r| MemRid(r as u64)).collect())
}

/// Rules, current time-bounded memories, memories of an active or probation core memory, and
/// memories that mention an entity under an open touch watchpoint (model §6.2).
pub fn pinned(c: &Connection, rids: &[MemRid], now: Millis) -> Result<Vec<MemRid>, StoreError> {
    let mut out = Vec::new();
    for chunk in rids.chunks(500) {
        let sql = format!(
            "SELECT m.rid FROM memories m WHERE m.rid IN ({}) AND (
               m.authority = 4
               OR instr(m.tags, '\"{PINNED_TAG}\"') > 0
               OR (m.valid_to IS NOT NULL AND m.valid_to > ?)
               OR EXISTS (SELECT 1 FROM core_memories k WHERE k.memory_rid = m.rid AND k.status IN (1,2))
               OR EXISTS (SELECT 1 FROM mentions x JOIN watchpoints w ON w.on_entity_rid = x.node_rid
                          WHERE x.memory_rid = m.rid AND w.done_at IS NULL
                            AND NOT EXISTS (SELECT 1 FROM watch_schedules s WHERE s.watch_rid = w.rid))) ORDER BY m.rid",
            marks(chunk.len())
        );
        let mut args: Vec<Value> = chunk.iter().map(|r| Value::Integer(r.0 as i64)).collect();
        args.push(Value::Integer(now));
        let mut st = c.prepare_cached(&sql).map_err(|e| err("pinned", e))?;
        let rows = st
            .query_map(params_from_iter(args.iter()), |r| r.get::<_, i64>(0))
            .and_then(|it| it.collect::<Result<Vec<_>, _>>())
            .map_err(|e| err("pinned", e))?;
        out.extend(rows.into_iter().map(|r| MemRid(r as u64)));
    }
    Ok(out)
}

pub fn exposures_of(c: &Connection, rids: &[MemRid]) -> Result<Vec<Exposure>, StoreError> {
    let mut out = Vec::new();
    for chunk in rids.chunks(500) {
        let sql = format!(
            "SELECT scope, memory_rid, first_rank, shown_at FROM exposures WHERE memory_rid IN ({}) ORDER BY memory_rid, scope",
            marks(chunk.len())
        );
        let ids: Vec<i64> = chunk.iter().map(|r| r.0 as i64).collect();
        let mut st = c.prepare_cached(&sql).map_err(|e| err("exposures_of", e))?;
        let rows = st
            .query_map(params_from_iter(ids.iter()), |r| {
                Ok(Exposure {
                    scope: ExposureScope(r.get(0)?),
                    memory: MemRid(r.get::<_, i64>(1)? as u64),
                    first_rank: r.get::<_, i64>(2)? as u32,
                    shown_at: r.get(3)?,
                })
            })
            .map_err(|e| err("exposures_of", e))?;
        for row in rows {
            out.push(row.map_err(|e| err("exposures_of", e))?);
        }
    }
    Ok(out)
}

pub fn log_exposures(c: &Connection, scope: &ExposureScope, rows: &[(MemRid, u32)], now: Millis) -> Result<(), StoreError> {
    let mut st = c
        .prepare_cached(
            "INSERT INTO exposures(scope, memory_rid, first_rank, shown_at)
             SELECT ?1, rid, ?3, ?4 FROM memories WHERE rid = ?2
             ON CONFLICT(scope, memory_rid) DO NOTHING",
        )
        .map_err(|e| err("log_exposures", e))?;
    for (rid, rank) in rows {
        st.execute(params![scope.0, rid.0 as i64, i64::from(*rank), now])
            .map_err(|e| err("log_exposures", e))?;
    }
    Ok(())
}

pub fn archive_due(c: &Connection, now: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError> {
    let mut st = c
        .prepare_cached("SELECT memory_rid FROM memory_details WHERE archived = 0 AND archive_at IS NOT NULL AND archive_at <= ?1 ORDER BY archive_at, memory_rid LIMIT ?2")
        .map_err(|e| err("archive_due", e))?;
    let rows = st
        .query_map(params![now, i64::from(limit)], |r| r.get::<_, i64>(0))
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("archive_due", e))?;
    Ok(rows.into_iter().map(|r| MemRid(r as u64)).collect())
}

pub fn set_archive(c: &Connection, rid: MemRid, archive_at: Option<Millis>, archived: bool) -> Result<(), StoreError> {
    c.prepare_cached("UPDATE memory_details SET archive_at = ?1, archived = ?2 WHERE memory_rid = ?3")
        .and_then(|mut st| st.execute(params![archive_at, i64::from(archived), rid.0 as i64]))
        .map(|_| ())
        .map_err(|e| err("set_archive", e))
}

/// Whether the memory's detail is archived (`None` without a detail).
pub fn detail_archived(c: &Connection, rids: &[MemRid]) -> Result<Vec<(MemRid, bool)>, StoreError> {
    let mut out = Vec::new();
    for chunk in rids.chunks(500) {
        let sql = format!(
            "SELECT memory_rid, archived FROM memory_details WHERE memory_rid IN ({}) ORDER BY memory_rid",
            marks(chunk.len())
        );
        let ids: Vec<i64> = chunk.iter().map(|r| r.0 as i64).collect();
        let mut st = c.prepare_cached(&sql).map_err(|e| err("detail_archived", e))?;
        let rows = st
            .query_map(params_from_iter(ids.iter()), |r| {
                Ok((MemRid(r.get::<_, i64>(0)? as u64), r.get::<_, i64>(1)? != 0))
            })
            .map_err(|e| err("detail_archived", e))?;
        for row in rows {
            out.push(row.map_err(|e| err("detail_archived", e))?);
        }
    }
    Ok(out)
}

/// F1: the open feedback marks of the memories, by memory, then `at`.
pub fn feedback_marks(c: &Connection, rids: &[MemRid]) -> Result<Vec<FeedbackMark>, StoreError> {
    use agent_memory_core::model::feedback::decode_terms;
    let mut out = Vec::new();
    for chunk in rids.chunks(500) {
        let sql = format!(
            "SELECT memory_rid, verdict, any_query, terms, at FROM feedback_marks WHERE memory_rid IN ({}) ORDER BY memory_rid, at, rid",
            marks(chunk.len())
        );
        let mut st = c.prepare_cached(&sql).map_err(|e| err("feedback_marks", e))?;
        let ids: Vec<i64> = chunk.iter().map(|r| r.0 as i64).collect();
        let rows = st
            .query_map(params_from_iter(ids.iter()), |r| {
                Ok((
                    MemRid(r.get::<_, i64>(0)? as u64),
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)? == 1,
                    r.get::<_, Vec<u8>>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })
            .map_err(|e| err("feedback_marks", e))?;
        for row in rows {
            let (memory, v, any, terms, at) = row.map_err(|e| err("feedback_marks", e))?;
            if let Some(verdict) = MarkVerdict::from_i64(v) {
                out.push(FeedbackMark {
                    memory,
                    verdict,
                    any,
                    terms: decode_terms(&terms),
                    at,
                });
            }
        }
    }
    out.sort_by_key(|m| (m.memory, m.at));
    Ok(out)
}

/// F1: adds marks; a mark on a memory that does not exist is skipped.
pub fn put_feedback_marks(c: &Connection, m: &[FeedbackMark]) -> Result<(), StoreError> {
    use agent_memory_core::model::feedback::encode_terms;
    let mut st = c
        .prepare_cached(
            "INSERT INTO feedback_marks (memory_rid, verdict, any_query, terms, at)
             SELECT ?1, ?2, ?3, ?4, ?5 WHERE EXISTS (SELECT 1 FROM memories WHERE rid = ?1)",
        )
        .map_err(|e| err("put_feedback_marks", e))?;
    for x in m {
        st.execute(params![
            x.memory.0 as i64,
            x.verdict.to_i64(),
            i64::from(x.any),
            encode_terms(&x.terms),
            x.at
        ])
        .map_err(|e| err("put_feedback_marks", e))?;
    }
    Ok(())
}

/// F1: deletes every mark of the memories.
pub fn clear_feedback_marks(c: &Connection, rids: &[MemRid]) -> Result<u64, StoreError> {
    let mut n = 0;
    for chunk in rids.chunks(500) {
        let sql = format!("DELETE FROM feedback_marks WHERE memory_rid IN ({})", marks(chunk.len()));
        let ids: Vec<Value> = chunk.iter().map(|r| Value::Integer(r.0 as i64)).collect();
        n += c
            .execute(&sql, params_from_iter(ids.iter()))
            .map_err(|e| err("clear_feedback_marks", e))? as u64;
    }
    Ok(n)
}

/// F1: deletes every `query` mark holding any of `terms`.
pub fn drop_feedback_terms(c: &Connection, terms: &[u64]) -> Result<u64, StoreError> {
    use agent_memory_core::model::feedback::decode_terms;
    if terms.is_empty() {
        return Ok(0);
    }
    let mut st = c
        .prepare_cached("SELECT rid, terms FROM feedback_marks WHERE any_query = 0")
        .map_err(|e| err("drop_feedback_terms", e))?;
    let rows = st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))
        .map_err(|e| err("drop_feedback_terms", e))?;
    let mut gone = Vec::new();
    for row in rows {
        let (rid, b) = row.map_err(|e| err("drop_feedback_terms", e))?;
        if decode_terms(&b).iter().any(|t| terms.contains(t)) {
            gone.push(rid);
        }
    }
    drop(st);
    let mut del = c
        .prepare_cached("DELETE FROM feedback_marks WHERE rid = ?1")
        .map_err(|e| err("drop_feedback_terms", e))?;
    for rid in &gone {
        del.execute(params![rid]).map_err(|e| err("drop_feedback_terms", e))?;
    }
    Ok(gone.len() as u64)
}

/// C2: the utility columns of the memories that exist, by memory.
pub fn utilities(c: &Connection, rids: &[MemRid]) -> Result<Vec<(MemRid, Utility)>, StoreError> {
    let mut out = Vec::with_capacity(rids.len());
    for chunk in rids.chunks(500) {
        let sql = format!(
            "SELECT rid, u_alpha, u_beta, u_obs, u_probation_wins FROM memories WHERE rid IN ({}) ORDER BY rid",
            marks(chunk.len())
        );
        let mut st = c.prepare_cached(&sql).map_err(|e| err("utilities", e))?;
        let ids: Vec<i64> = chunk.iter().map(|r| r.0 as i64).collect();
        let rows = st
            .query_map(params_from_iter(ids.iter()), |r| {
                Ok((
                    MemRid(r.get::<_, i64>(0)? as u64),
                    Utility {
                        alpha: r.get(1)?,
                        beta: r.get(2)?,
                        obs: r.get::<_, i64>(3)? as u32,
                        wins: r.get::<_, i64>(4)? as u32,
                    },
                ))
            })
            .map_err(|e| err("utilities", e))?;
        for row in rows {
            out.push(row.map_err(|e| err("utilities", e))?);
        }
    }
    out.sort_by_key(|x| x.0);
    out.dedup_by_key(|x| x.0);
    Ok(out)
}

/// C2: replaces a memory's utility columns.
pub fn put_utility(c: &Connection, rid: MemRid, u: &Utility) -> Result<(), StoreError> {
    let n = c
        .prepare_cached("UPDATE memories SET u_alpha = ?1, u_beta = ?2, u_obs = ?3, u_probation_wins = ?4 WHERE rid = ?5")
        .and_then(|mut st| st.execute(params![u.alpha, u.beta, i64::from(u.obs), i64::from(u.wins), rid.0 as i64]))
        .map_err(|e| err("put_utility", e))?;
    if n == 0 {
        return Err(StoreError::new(StoreErrorKind::NotFound, "unknown memory"));
    }
    Ok(())
}
