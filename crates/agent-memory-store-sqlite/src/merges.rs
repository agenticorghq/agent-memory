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

fn rid_list(c: &Connection, op: &str, sql: &str, p: impl rusqlite::Params) -> Result<Vec<i64>, StoreError> {
    let mut st = c.prepare_cached(sql).map_err(|e| err(op, e))?;
    let v = st
        .query_map(p, |r| r.get::<_, i64>(0))
        .and_then(|it| it.collect::<Result<Vec<i64>, _>>())
        .map_err(|e| err(op, e))?;
    Ok(v)
}

/// Trigram candidates: each 3-character shingle of the name's key (with `_` and with a space
/// between words, since `node_names` holds the raw names) as an FTS5 phrase, OR'd, ranked by
/// bm25 over `node_names` (name and aliases); merged nodes and the self node left out.
pub fn nodes_fuzzy(c: &Connection, name: &str, only: &[&str], except: &[&str], limit: u32) -> Result<Vec<Node>, StoreError> {
    use rusqlite::types::Value;
    let key = agent_memory_core::text::name_key(name);
    let mut grams: Vec<String> = agent_memory_core::text::shingles(&key)
        .into_iter()
        .chain(agent_memory_core::text::shingles(&key.replace('_', " ")))
        .filter(|g| !g.trim().is_empty())
        .map(|g| format!("\"{}\"", g.replace('"', "\"\"")))
        .collect();
    grams.sort();
    grams.dedup();
    if grams.is_empty() {
        return Ok(vec![]);
    }
    let mut sql = String::from(
        "SELECT f.rowid FROM node_names f JOIN nodes n ON n.rid = f.rowid
         WHERE node_names MATCH ? AND n.merged_into IS NULL AND n.is_self = 0",
    );
    let mut args = vec![Value::Text(grams.join(" OR "))];
    if !only.is_empty() {
        sql.push_str(&format!(" AND n.kind IN ({})", marks(only.len())));
        args.extend(only.iter().map(|k| Value::Text((*k).to_string())));
    }
    if !except.is_empty() {
        sql.push_str(&format!(" AND n.kind NOT IN ({})", marks(except.len())));
        args.extend(except.iter().map(|k| Value::Text((*k).to_string())));
    }
    sql.push_str(" ORDER BY f.rank LIMIT ?");
    args.push(Value::Integer(i64::from(limit)));
    let rids = rid_list(c, "nodes_fuzzy", &sql, rusqlite::params_from_iter(args))?;
    crate::rows::nodes(c, &rids.into_iter().map(|r| NodeRid(r as u64)).collect::<Vec<_>>())
}

pub fn nodes_of_kinds(c: &Connection, only: &[&str], except: &[&str], after: Option<NodeRid>, limit: u32) -> Result<Vec<Node>, StoreError> {
    let mut sql = String::from("SELECT rid FROM nodes WHERE merged_into IS NULL AND rid > ?");
    let mut args: Vec<rusqlite::types::Value> = vec![rusqlite::types::Value::Integer(after.map_or(0, |a| a.0 as i64))];
    if !only.is_empty() {
        sql.push_str(&format!(" AND kind IN ({})", marks(only.len())));
        args.extend(only.iter().map(|k| rusqlite::types::Value::Text((*k).to_string())));
    }
    if !except.is_empty() {
        sql.push_str(&format!(" AND kind NOT IN ({})", marks(except.len())));
        args.extend(except.iter().map(|k| rusqlite::types::Value::Text((*k).to_string())));
    }
    sql.push_str(" ORDER BY rid LIMIT ?");
    args.push(rusqlite::types::Value::Integer(i64::from(limit)));
    let rids = rid_list(c, "nodes_of_kinds", &sql, rusqlite::params_from_iter(args))?;
    crate::rows::nodes(c, &rids.into_iter().map(|r| NodeRid(r as u64)).collect::<Vec<_>>())
}
