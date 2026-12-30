//! `query` and `count` (interfaces §8.11) in SQL: the read filter with literal status sets, kinds,
//! graph filters through the claim columns and mention edges (from the link stage on), windows,
//! order and paging. Tags and the exact-term text match run in the core's functions on the rows
//! SQL selects, so both backends answer alike.

use agent_memory_core::model::memory::WISH_TAG;
use agent_memory_core::model::query::{group_counts, text_matches, Standing};
use agent_memory_core::storage::*;
use rusqlite::types::Value;
use rusqlite::{params_from_iter, Connection};

use crate::read::Reads;
use crate::rows::err;

/// The nodes a name key names: by name or alias, followed to the surviving node of a merge, with
/// the nodes merged into it (C6b).
const NODE_KEY: &str = "(WITH k(c) AS (SELECT rid FROM nodes WHERE name_key = ? AND merged_into IS NULL
     UNION SELECT merged_into FROM nodes WHERE name_key = ? AND merged_into IS NOT NULL
     UNION SELECT COALESCE(n.merged_into, n.rid) FROM node_aliases a JOIN nodes n ON n.rid = a.node_rid WHERE a.alias_key = ?)
   SELECT c FROM k UNION SELECT rid FROM nodes WHERE merged_into IN (SELECT c FROM k))";

/// The SQL of the filter every method applies (storage §5 rule 2), for the alias `m`: the status
/// set as literals (rule 7), validity, trust and personal rows; and its parameters.
pub(crate) fn filter_sql(f: &MemoryFilter, sql: &mut String, args: &mut Vec<Value>) {
    let statuses: Vec<String> = f.statuses.iter().map(|s| s.as_int().to_string()).collect();
    let own = f.own_trajectory.clone();
    match (statuses.is_empty(), own) {
        (false, Some(t)) => {
            sql.push_str(&format!(
                " AND (m.status IN ({}) OR (m.status = 1 AND m.trajectory_id = ?))",
                statuses.join(",")
            ));
            args.push(Value::Text(t));
        }
        (false, None) => sql.push_str(&format!(" AND m.status IN ({})", statuses.join(","))),
        (true, Some(t)) => {
            sql.push_str(" AND m.status = 1 AND m.trajectory_id = ?");
            args.push(Value::Text(t));
        }
        (true, None) => sql.push_str(" AND 0"),
    }
    if let TimeSel::Current(t) | TimeSel::AsOf(t) = f.at {
        sql.push_str(" AND m.valid_from <= ? AND (m.valid_to IS NULL OR m.valid_to > ?)");
        args.push(Value::Integer(t));
        args.push(Value::Integer(t));
    }
    if let Some(t) = f.min_trust {
        sql.push_str(" AND m.trust <= ?");
        args.push(Value::Integer(t.as_int()));
    }
    if !f.include_personal {
        sql.push_str(" AND m.sensitivity = 0");
    }
}

/// How `m` stands to other memories: `supersedes` is a column (the first memory replaced) and a
/// link (every one), so both are read.
fn standing_sql(s: Standing, f: &MemoryFilter, sql: &mut String, args: &mut Vec<Value>) {
    let (replaced, contradicts) = (LinkType::Supersedes.as_int(), LinkType::Contradicts.as_int());
    match s {
        Standing::Superseded => sql.push_str(&format!(
            " AND m.valid_to IS NOT NULL AND (EXISTS (SELECT 1 FROM memories n WHERE n.supersedes_rid = m.rid)
               OR EXISTS (SELECT 1 FROM links l WHERE l.to_rid = m.rid AND l.type = {replaced}))"
        )),
        Standing::Replaces(old) => {
            sql.push_str(&format!(
                " AND EXISTS (SELECT 1 FROM memories o WHERE o.rid = ? AND o.valid_to IS NOT NULL)
                   AND (m.supersedes_rid = ? OR m.rid IN (SELECT from_rid FROM links WHERE to_rid = ? AND type = {replaced}))"
            ));
            args.extend([
                Value::Integer(old.0 as i64),
                Value::Integer(old.0 as i64),
                Value::Integer(old.0 as i64),
            ]);
        }
        // Inside the subquery `m` is the other side, which passes the same filter.
        Standing::Contested => {
            for (this, other, joint) in [("from_rid", "to_rid", " AND m.rid IN ("), ("to_rid", "from_rid", " UNION ")] {
                sql.push_str(&format!(
                    "{joint}SELECT l.{this} FROM links l JOIN memories m ON m.rid = l.{other} WHERE l.type = {contradicts}"
                ));
                filter_sql(f, sql, args);
            }
            sql.push(')');
        }
    }
}

fn where_sql(q: &MemoryQuery) -> (String, Vec<Value>) {
    let mut sql = String::from("1");
    let mut args = Vec::new();
    filter_sql(&q.filter, &mut sql, &mut args);
    if let Some(x) = q.exclude {
        sql.push_str(" AND m.rid <> ?");
        args.push(Value::Integer(x.0 as i64));
    }
    if !q.kinds.is_empty() {
        let parts: Vec<String> = q
            .kinds
            .iter()
            .map(|k| match k {
                agent_memory_core::model::enums::Kind::Rule => "m.authority = 4".to_string(),
                k => format!("(m.authority <> 4 AND m.kind = {})", k.authority_and_stored().1 as i64),
            })
            .collect();
        sql.push_str(&format!(" AND ({})", parts.join(" OR ")));
    }
    if q.subject.is_some() || q.predicate.is_some() || q.object.is_some() || q.about.is_some() {
        sql.push_str(" AND m.stage >= ?");
        args.push(Value::Integer(q.graph_min_stage.as_int()));
        if let Some(k) = &q.subject {
            sql.push_str(&format!(" AND m.subject_rid IN {NODE_KEY}"));
            args.extend([Value::Text(k.clone()), Value::Text(k.clone()), Value::Text(k.clone())]);
        }
        if let Some(p) = &q.predicate {
            sql.push_str(" AND m.predicate = ?");
            args.push(Value::Text(p.clone()));
        }
        if let Some(k) = &q.object {
            sql.push_str(&format!(" AND m.object_rid IN {NODE_KEY}"));
            args.extend([Value::Text(k.clone()), Value::Text(k.clone()), Value::Text(k.clone())]);
        }
        if let Some(k) = &q.about {
            sql.push_str(&format!(
                " AND m.rid IN (SELECT memory_rid FROM mentions WHERE node_rid IN {NODE_KEY})"
            ));
            args.extend([Value::Text(k.clone()), Value::Text(k.clone()), Value::Text(k.clone())]);
        }
    }
    if let Some((from, to)) = q.valid_from_in {
        sql.push_str(" AND m.valid_from >= ? AND m.valid_from < ?");
        args.extend([Value::Integer(from), Value::Integer(to)]);
    }
    if !q.around.is_empty() {
        let parts: Vec<String> = q
            .around
            .iter()
            .map(|w| {
                args.extend([Value::Integer(w.lo), Value::Integer(w.hi)]);
                format!(
                    "(m.valid_from {} ? AND m.valid_from {} ?)",
                    if w.lo_inclusive { ">=" } else { ">" },
                    if w.hi_inclusive { "<=" } else { "<" }
                )
            })
            .collect();
        sql.push_str(&format!(" AND ({})", parts.join(" OR ")));
    }
    if let Some(id) = &q.session {
        sql.push_str(" AND m.session_rid = (SELECT rid FROM sessions WHERE id = ?)");
        args.push(Value::Text(id.clone()));
    }
    if q.tags.iter().any(|t| t == WISH_TAG) {
        // In the words of the index `mem_standing_wishes`, or SQLite does not use it.
        sql.push_str(&format!(" AND instr(m.tags, '\"{WISH_TAG}\"') > 0"));
    }
    if let Some(s) = q.source {
        sql.push_str(" AND m.source_rid = ?");
        args.push(Value::Integer(s.0 as i64));
    }
    if let Some(a) = &q.anchor {
        sql.push_str(" AND m.source_anchor = ?");
        args.push(Value::Text(a.clone()));
    }
    if let Some(s) = q.standing {
        standing_sql(s, &q.filter, &mut sql, &mut args);
    }
    if let Some(s) = q.stale {
        sql.push_str(" AND m.stale = ?");
        args.push(Value::Integer(i64::from(s)));
    }
    if let Some(min) = q.min_salience {
        sql.push_str(" AND m.salience >= ?");
        args.push(Value::Real(f64::from(min)));
    }
    if let Some(e) = q.emotion {
        if e <= 1 {
            sql.push_str(" AND m.emotion = 0");
        } else {
            sql.push_str(" AND (m.emotion = ? OR m.emotion2 = ?)");
            args.extend([Value::Integer(i64::from(e - 1)), Value::Integer(i64::from(e - 1))]);
        }
    }
    (sql, args)
}

fn order_sql(o: Order) -> &'static str {
    match o {
        Order::Newest => " ORDER BY m.valid_from DESC, m.recorded_at DESC, m.ref DESC",
        Order::Oldest => " ORDER BY m.valid_from ASC, m.recorded_at ASC, m.ref ASC",
        Order::Salience => " ORDER BY m.salience DESC, m.recorded_at DESC, m.ref DESC",
    }
}

/// Whether the query has filters SQL leaves to the core (tags, the exact-term text match).
fn core_filters(q: &MemoryQuery) -> bool {
    !q.tags.is_empty() || q.text.is_some()
}

/// Every matching row, ordered, the core's filters applied.
fn all(c: &Connection, q: &MemoryQuery) -> Result<Vec<Memory>, StoreError> {
    let (w, args) = where_sql(q);
    let reads = Reads(c, None);
    let mut rows = reads.memories_where("query", &format!("{w}{}", order_sql(q.order)), args)?;
    rows.retain(|m| q.tags.iter().all(|t| m.tags.contains(t)));
    if let Some(text) = &q.text {
        let details = reads.details(&rows.iter().filter(|m| m.has_detail).map(|m| m.rid).collect::<Vec<_>>())?;
        rows.retain(|m| {
            let d = details.iter().find(|x| x.0 == m.rid).map(|x| x.1.as_str()).unwrap_or("");
            text_matches(text, &[&m.text, &m.search_extra, d])
        });
    }
    Ok(rows)
}

pub fn query(c: &Connection, q: &MemoryQuery) -> Result<Page<Memory>, StoreError> {
    if core_filters(q) {
        let rows = all(c, q)?;
        let total = rows.len() as u64;
        let start = (q.offset as usize).min(rows.len());
        let end = start.saturating_add(q.limit as usize).min(rows.len());
        let next_offset = (end < rows.len()).then_some(end as u32);
        return Ok(Page {
            items: rows[start..end].to_vec(),
            total,
            next_offset,
        });
    }
    let (w, args) = where_sql(q);
    let total: i64 = c
        .prepare_cached(&format!("SELECT count(*) FROM memories m WHERE {w}"))
        .and_then(|mut st| st.query_row(params_from_iter(args.iter()), |r| r.get(0)))
        .map_err(|e| err("query count", e))?;
    let mut page_args = args;
    page_args.extend([Value::Integer(i64::from(q.limit)), Value::Integer(i64::from(q.offset))]);
    let items = Reads(c, None).memories_where("query", &format!("{w}{} LIMIT ? OFFSET ?", order_sql(q.order)), page_args)?;
    let end = u64::from(q.offset) + items.len() as u64;
    Ok(Page {
        items,
        total: total as u64,
        next_offset: (end < total as u64).then_some(end as u32),
    })
}

pub fn count(c: &Connection, q: &MemoryQuery, by: GroupBy) -> Result<Vec<(String, u64)>, StoreError> {
    let rows = all(c, q)?;
    Ok(group_counts(rows.iter(), by))
}
