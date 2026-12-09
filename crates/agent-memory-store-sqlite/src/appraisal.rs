//! P1b-B2: calibration statistics, the tag window and `store_meta` values (model §4.3-§4.4).

use agent_memory_core::storage::*;
use rusqlite::{params, Connection, OptionalExtension};

use crate::rows::err;

pub fn self_report_stats(c: &Connection, model: &str, dimension: &str) -> Result<Option<SelfReportStat>, StoreError> {
    c.prepare_cached("SELECT n, mean, m2, updated_at FROM self_report_stats WHERE model = ?1 AND dimension = ?2")
        .and_then(|mut st| {
            st.query_row(params![model, dimension], |r| {
                Ok(SelfReportStat {
                    n: r.get::<_, i64>(0)? as u64,
                    mean: r.get(1)?,
                    m2: r.get(2)?,
                    updated_at: r.get(3)?,
                })
            })
            .optional()
        })
        .map_err(|e| err("self_report_stats", e))
}

pub fn put_self_report_stats(c: &Connection, model: &str, dimension: &str, s: &SelfReportStat) -> Result<(), StoreError> {
    c.prepare_cached(
        "INSERT INTO self_report_stats(model, dimension, n, mean, m2, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(model, dimension) DO UPDATE SET n = excluded.n, mean = excluded.mean, m2 = excluded.m2,
                                                      updated_at = excluded.updated_at",
    )
    .and_then(|mut st| st.execute(params![model, dimension, s.n as i64, s.mean, s.m2, s.updated_at]))
    .map(|_| ())
    .map_err(|e| err("put_self_report_stats", e))
}

/// C2: staged memories (status 1, `mem_staged`), of one trajectory or of all, by row id.
pub fn staged(c: &Connection, trajectory: Option<&str>, limit: u32) -> Result<Vec<MemRid>, StoreError> {
    let mut st = c
        .prepare_cached("SELECT rid FROM memories WHERE status = 1 AND (?1 IS NULL OR trajectory_id = ?1) ORDER BY rid LIMIT ?2")
        .map_err(|e| err("staged", e))?;
    let rows = st
        .query_map(params![trajectory, i64::from(limit)], |r| r.get::<_, i64>(0))
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("staged", e))?;
    Ok(rows.into_iter().map(|r| MemRid(r as u64)).collect())
}

pub fn trajectory_window(c: &Connection, trajectory: &str, from: Millis, to: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError> {
    let mut st = c
        .prepare_cached(
            "SELECT rid FROM memories WHERE trajectory_id = ?1 AND recorded_at BETWEEN ?2 AND ?3
             ORDER BY recorded_at, rid LIMIT ?4",
        )
        .map_err(|e| err("trajectory_window", e))?;
    let rows = st
        .query_map(params![trajectory, from, to, i64::from(limit)], |r| r.get::<_, i64>(0))
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("trajectory_window", e))?;
    Ok(rows.into_iter().map(|r| MemRid(r as u64)).collect())
}

pub fn meta_value(c: &Connection, key: &str) -> Result<Option<String>, StoreError> {
    c.query_row("SELECT value FROM store_meta WHERE key = ?", [key], |r| r.get(0))
        .optional()
        .map_err(|e| err("meta_value", e))
}

pub fn set_meta_value(c: &Connection, key: &str, value: &str) -> Result<(), StoreError> {
    c.prepare_cached("INSERT INTO store_meta(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
        .and_then(|mut st| st.execute(params![key, value]))
        .map(|_| ())
        .map_err(|e| err("set_meta_value", e))
}
