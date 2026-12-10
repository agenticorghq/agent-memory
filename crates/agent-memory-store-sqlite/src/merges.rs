//! C6b: entity merges in SQLite (ingestion §11). A merge sets `merged_into` on the duplicate and
//! rewrites nothing else: reads follow it to the surviving node and gather the nodes merged into
//! one through the `nodes_merged` index (migration 0006). Merges are kept flat: the nodes merged
//! into the duplicate are re-pointed to the survivor, and the caller keeps them for an undo.

use std::collections::HashMap;

use agent_memory_core::storage::*;
use rusqlite::{params, Connection};

use crate::rows::{err, marks};

/// The node and the nodes merged into it.
pub fn group(c: &Connection, node: i64) -> Result<Vec<i64>, StoreError> {
    let mut st = c
        .prepare_cached("SELECT rid FROM nodes WHERE merged_into = ? ORDER BY rid")
        .map_err(|e| err("merge group", e))?;
    let members = st
        .query_map([node], |r| r.get::<_, i64>(0))
        .and_then(|it| it.collect::<Result<Vec<i64>, _>>())
        .map_err(|e| err("merge group", e))?;
    Ok(std::iter::once(node).chain(members).collect())
}

/// The surviving node of each merged node among `rids` (unmerged ones are left out).
pub fn canon(c: &Connection, rids: &[i64]) -> Result<HashMap<i64, i64>, StoreError> {
    let mut out = HashMap::new();
    let mut ids = rids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    for chunk in ids.chunks(500) {
        let sql = format!(
            "SELECT rid, merged_into FROM nodes WHERE rid IN ({}) AND merged_into IS NOT NULL",
            marks(chunk.len())
        );
        let mut st = c.prepare_cached(&sql).map_err(|e| err("merge canon", e))?;
        let rows = st
            .query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            })
            .and_then(|it| it.collect::<Result<Vec<_>, _>>())
            .map_err(|e| err("merge canon", e))?;
        out.extend(rows);
    }
    Ok(out)
}

/// Merges `from` into `into`; returns the nodes that were merged into `from` (now into `into`).
pub fn merge(c: &Connection, from: i64, into: i64, now: Millis) -> Result<Vec<NodeRid>, StoreError> {
    let moved: Vec<i64> = group(c, from)?.into_iter().skip(1).collect();
    c.execute(
        "UPDATE nodes SET merged_into = ?1, updated_at = ?3 WHERE merged_into = ?2",
        params![into, from, now],
    )
    .map_err(|e| err("merge", e))?;
    let n = c
        .execute(
            "UPDATE nodes SET merged_into = ?2, updated_at = ?3 WHERE rid = ?1 AND merged_into IS NULL",
            params![from, into, now],
        )
        .map_err(|e| err("merge", e))?;
    if n != 1 {
        return Err(StoreError::new(StoreErrorKind::NotFound, "no such unmerged node"));
    }
    Ok(moved.into_iter().map(|r| NodeRid(r as u64)).collect())
}

/// Undoes [`merge`]: `from` stands alone again and `moved` point to it again.
pub fn unmerge(c: &Connection, from: i64, moved: &[NodeRid], now: Millis) -> Result<(), StoreError> {
    let n = c
        .execute(
            "UPDATE nodes SET merged_into = NULL, updated_at = ?2 WHERE rid = ?1 AND merged_into IS NOT NULL",
            params![from, now],
        )
        .map_err(|e| err("unmerge", e))?;
    if n != 1 {
        return Err(StoreError::new(StoreErrorKind::NotFound, "no such merged node"));
    }
    for m in moved {
        c.execute(
            "UPDATE nodes SET merged_into = ?1, updated_at = ?3 WHERE rid = ?2",
            params![from, m.0 as i64, now],
        )
        .map_err(|e| err("unmerge", e))?;
    }
    Ok(())
}
