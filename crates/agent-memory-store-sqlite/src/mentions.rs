//! H8 / H9 (storage §10, §15): an entity's mentions, most recent or most salient first, and its fan
//! (the page's total).
//!
//! The exact shape joins every mention of the node to its memory and applies the read's filter to
//! the rows; at 1M memories a node with 20,000 mentions costs about 30 ms per read and 55 ms for
//! its count. A read at now over the current statuses (every recall) takes the indexed shape
//! instead (storage §7.4 notes, round 15): `mentions.current = 1`, kept by `memory_mentions_au`,
//! narrows the index range, the index carries the read's whole order, so a read stops after
//! `limit` rows that pass the filter, and the fan is counted from the index alone (for the three
//! current statuses and no trust floor; otherwise exactly). The caller's own
//! staged rows, which are never `current`, are read through `mem_staged`. The rows returned are the
//! exact shape's; the fan may also count a current mention whose memory the filter leaves out
//! (a time-bounded memory past its `valid_to` until the hourly purge, one not valid yet), which
//! only damps the node's spread a little more.

use std::cmp::Ordering;
use std::collections::HashSet;

use agent_memory_core::model::enums::Status;
use agent_memory_core::storage::*;

use crate::read::{filter_sql, Reads};
use crate::rows::{err, marks};

/// One mention row with what its order needs.
struct Row {
    memory: i64,
    role: i64,
    at: i64,
    salience: f64,
}

fn cmp(order: MentionOrder, a: &Row, b: &Row) -> Ordering {
    let recent = b.at.cmp(&a.at).then(b.memory.cmp(&a.memory)).then(a.role.cmp(&b.role));
    match order {
        MentionOrder::Recent => recent,
        MentionOrder::Salient => b.salience.total_cmp(&a.salience).then(recent),
    }
}

/// The indexed shape serves reads at now whose statuses are all current ones.
fn indexed(f: &MemoryFilter) -> bool {
    matches!(f.at, TimeSel::Current(_))
        && !f.statuses.is_empty()
        && f.statuses
            .iter()
            .all(|s| matches!(s, Status::Active | Status::Probation | Status::Suspect))
}

impl Reads<'_> {
    pub fn mentions_of(&self, node: NodeRid, order: MentionOrder, f: &MemoryFilter, limit: u32) -> Result<Page<Mention>, StoreError> {
        // C6b: the node and the nodes merged into it (the single-node shape is the hot one).
        let group = crate::merges::group(self.0, node.0 as i64)?;
        let (rows, total) = if indexed(f) {
            self.mentions_indexed(&group, order, f, limit)?
        } else {
            self.mentions_exact(&group, order, f, limit)?
        };
        let items: Vec<Mention> = rows
            .into_iter()
            .map(|r| Mention {
                node,
                memory: MemRid(r.memory as u64),
                role: r.role as i32,
                at: r.at,
            })
            .collect();
        let next_offset = ((items.len() as u64) < total).then_some(items.len() as u32);
        Ok(Page { items, total, next_offset })
    }

    fn rows(&self, op: &str, sql: &str, args: &[rusqlite::types::Value]) -> Result<Vec<Row>, StoreError> {
        let mut st = self.0.prepare_cached(sql).map_err(|e| err(op, e))?;
        let it = st
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                Ok(Row {
                    memory: r.get(0)?,
                    role: r.get(1)?,
                    at: r.get(2)?,
                    salience: r.get(3)?,
                })
            })
            .map_err(|e| err(op, e))?;
        it.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| err(op, e))
    }

    fn count(&self, op: &str, sql: &str, args: &[rusqlite::types::Value]) -> Result<u64, StoreError> {
        let n: i64 = self
            .0
            .prepare_cached(sql)
            .and_then(|mut st| st.query_row(rusqlite::params_from_iter(args.iter()), |r| r.get(0)))
            .map_err(|e| err(op, e))?;
        Ok(n as u64)
    }

    /// Every mention of the group joined to its memory, the filter on the rows.
    fn mentions_exact(&self, group: &[i64], order: MentionOrder, f: &MemoryFilter, limit: u32) -> Result<(Vec<Row>, u64), StoreError> {
        let mut filter = String::new();
        let mut args: Vec<rusqlite::types::Value> = group.iter().map(|g| rusqlite::types::Value::Integer(*g)).collect();
        filter_sql(f, &mut filter, &mut args);
        let target = if group.len() == 1 {
            "x.node_rid = ?".to_string()
        } else {
            format!("x.node_rid IN ({})", marks(group.len()))
        };
        let from = format!("FROM mentions x JOIN memories m ON m.rid = x.memory_rid WHERE {target}{filter}");
        let count_sql = if group.len() == 1 {
            format!("SELECT count(*) {from}")
        } else {
            format!("SELECT count(*) FROM (SELECT DISTINCT x.memory_rid, x.role {from})")
        };
        let total = self.count("mentions_of", &count_sql, &args)?;
        let order_sql = match order {
            MentionOrder::Recent => "x.at DESC, x.memory_rid DESC, x.role",
            MentionOrder::Salient => "m.salience DESC, x.at DESC, x.memory_rid DESC, x.role",
        };
        args.push(rusqlite::types::Value::Integer(i64::from(limit) * group.len() as i64));
        let sql = format!("SELECT x.memory_rid, x.role, x.at, m.salience {from} ORDER BY {order_sql} LIMIT ?");
        let mut rows = self.rows("mentions_of", &sql, &args)?;
        if group.len() > 1 {
            // A memory that mentioned two merged nodes counts once per role.
            let mut seen = HashSet::new();
            rows.retain(|m| seen.insert((m.memory, m.role)));
            rows.truncate(limit as usize);
        }
        Ok((rows, total))
    }

    /// The indexed shape: per node, the current mentions in index order until `limit` pass the
    /// filter, plus the caller's own staged rows; the fan from the index.
    fn mentions_indexed(&self, group: &[i64], order: MentionOrder, f: &MemoryFilter, limit: u32) -> Result<(Vec<Row>, u64), StoreError> {
        let mut filter = String::new();
        let mut fargs: Vec<rusqlite::types::Value> = Vec::new();
        filter_sql(f, &mut filter, &mut fargs);
        let (index, order_sql) = match order {
            MentionOrder::Recent => ("mentions_recent", "x.at DESC, x.memory_rid DESC, x.role"),
            MentionOrder::Salient => ("mentions_salient", "x.salience DESC, x.at DESC, x.memory_rid DESC, x.role"),
        };
        let sql = format!(
            "SELECT x.memory_rid, x.role, x.at, x.salience FROM mentions x INDEXED BY {index}
               JOIN memories m ON m.rid = x.memory_rid
             WHERE x.node_rid = ? AND x.current = 1{filter} ORDER BY {order_sql} LIMIT ?"
        );
        let mut rows = Vec::new();
        for g in group {
            let mut args = vec![rusqlite::types::Value::Integer(*g)];
            args.extend(fargs.iter().cloned());
            args.push(rusqlite::types::Value::Integer(i64::from(limit)));
            rows.extend(self.rows("mentions_of", &sql, &args)?);
        }
        // The caller's own staged rows (status 1, never `current`).
        let mut staged = 0;
        if let Some(t) = &f.own_trajectory {
            let mut args = vec![rusqlite::types::Value::Text(t.clone())];
            args.extend(group.iter().map(|g| rusqlite::types::Value::Integer(*g)));
            args.extend(fargs.iter().cloned());
            let sql = format!(
                "SELECT x.memory_rid, x.role, x.at, x.salience FROM memories m INDEXED BY mem_staged
                   JOIN mentions x ON x.memory_rid = m.rid
                 WHERE m.status = 1 AND m.trajectory_id = ? AND x.node_rid IN ({}){filter}",
                marks(group.len())
            );
            let own = self.rows("mentions_of", &sql, &args)?;
            staged = own.iter().map(|r| (r.memory, r.role)).collect::<HashSet<_>>().len() as u64;
            rows.extend(own);
        }
        rows.sort_by(|a, b| cmp(order, a, b));
        let mut seen = HashSet::new();
        rows.retain(|m| seen.insert((m.memory, m.role)));
        rows.truncate(limit as usize);
        let all_current = f.statuses.len() == 3;
        let total = if f.min_trust.is_some() || !all_current {
            // Trust and a narrower status set live on the memory only: count exactly.
            self.mentions_exact(group, order, f, 0)?.1
        } else {
            let personal = if f.include_personal { "" } else { " AND sensitive = 0" };
            let current = if group.len() == 1 {
                self.count(
                    "mentions_of",
                    &format!("SELECT count(*) FROM mentions WHERE node_rid = ? AND current = 1{personal}"),
                    &[rusqlite::types::Value::Integer(group[0])],
                )?
            } else {
                let args: Vec<rusqlite::types::Value> = group.iter().map(|g| rusqlite::types::Value::Integer(*g)).collect();
                self.count(
                    "mentions_of",
                    &format!(
                        "SELECT count(*) FROM (SELECT DISTINCT memory_rid, role FROM mentions
                         WHERE node_rid IN ({}) AND current = 1{personal})",
                        marks(group.len())
                    ),
                    &args,
                )?
            };
            current + staged
        };
        Ok((rows, total))
    }
}
