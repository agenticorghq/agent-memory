//! Forgetting a person in SQLite (P1b B7; ingestion §14.1): the text scan, text rewrites, the
//! re-pointing of a node's rows, the node's erasure and the `forget_log`.

use agent_memory_core::model::notes::etag;
use agent_memory_core::storage::*;
use agent_memory_core::text::{estimate_tokens, text_hash};
use rusqlite::{params, Connection, OptionalExtension};

use crate::rows::{err, hash_to_db, integrity};

fn has(text: &str, forms: &[String]) -> bool {
    agent_memory_core::text::contains_any(text, forms)
}

pub fn texts_containing(c: &Connection, forms: &[String], kind: TextKind, after: u64, limit: u32) -> Result<Vec<TextRow>, StoreError> {
    let forms: Vec<String> = forms
        .iter()
        .map(|f| agent_memory_core::text::fold(f))
        .filter(|f| !f.is_empty())
        .collect();
    let (sql, with_extra, with_key) = match kind {
        TextKind::Gist => (
            "SELECT rid, text, search_extra FROM memories WHERE rid > ?1 ORDER BY rid",
            true,
            false,
        ),
        TextKind::Detail => (
            "SELECT memory_rid, detail, NULL FROM memory_details WHERE memory_rid > ?1 ORDER BY memory_rid",
            false,
            false,
        ),
        TextKind::Message => (
            "SELECT rid, text, name FROM episode_messages WHERE rid > ?1 ORDER BY rid",
            true,
            false,
        ),
        TextKind::Note => (
            "SELECT session_rid, committed, section FROM notes WHERE session_rid >= 0 AND ?1 >= 0 ORDER BY session_rid, section",
            false,
            true,
        ),
        TextKind::NoteDelta => ("SELECT rid, text, NULL FROM note_deltas WHERE rid > ?1 ORDER BY rid", false, false),
        TextKind::Watchpoint => ("SELECT rid, text, NULL FROM watchpoints WHERE rid > ?1 ORDER BY rid", false, false),
        TextKind::IdentityReason => (
            "SELECT seq, reason, NULL FROM identity_log WHERE seq > ?1 ORDER BY seq",
            false,
            false,
        ),
        TextKind::ForgetReason => ("SELECT seq, reason, NULL FROM forget_log WHERE seq > ?1 ORDER BY seq", false, false),
        TextKind::OpsResponse => (
            "SELECT seq, CAST(response AS TEXT), NULL FROM ops_log WHERE seq > ?1 AND response IS NOT NULL ORDER BY seq",
            false,
            false,
        ),
    };
    let mut st = c.prepare_cached(sql).map_err(|e| err("texts_containing", e))?;
    let mut rows = st.query([after as i64]).map_err(|e| err("texts_containing", e))?;
    let mut out = Vec::new();
    while let Some(r) = rows.next().map_err(|e| err("texts_containing", e))? {
        let text: String = r.get(1).map_err(|e| err("texts_containing", e))?;
        let third: Option<String> = r.get(2).map_err(|e| err("texts_containing", e))?;
        let extra = if with_extra { third.clone() } else { None };
        if has(&text, &forms) || extra.as_deref().is_some_and(|x| has(x, &forms)) {
            out.push(TextRow {
                kind,
                rid: r.get::<_, i64>(0).map_err(|e| err("texts_containing", e))? as u64,
                key: if with_key { third.unwrap_or_default() } else { String::new() },
                text,
                extra,
            });
            if kind != TextKind::Note && out.len() as u32 >= limit {
                break;
            }
        }
    }
    Ok(out)
}

pub fn rewrite_texts(c: &Connection, t: &[TextRewrite]) -> Result<u64, StoreError> {
    let mut n = 0;
    for w in t {
        let rid = w.rid as i64;
        n += match w.kind {
            TextKind::Gist => {
                let k = c
                    .execute(
                        "UPDATE memories SET text = ?1, text_hash = ?2, search_extra = coalesce(?3, search_extra),
                           row_version = row_version + 1 WHERE rid = ?4",
                        params![w.text, hash_to_db(text_hash(&w.text)), w.extra, rid],
                    )
                    .map_err(|e| err("rewrite_texts", e))?;
                c.execute("DELETE FROM memory_vectors WHERE memory_rid = ?", [rid])
                    .map_err(|e| err("rewrite_texts", e))?;
                k
            }
            TextKind::Detail => {
                let k = c
                    .execute("UPDATE memory_details SET detail = ? WHERE memory_rid = ?", params![w.text, rid])
                    .map_err(|e| err("rewrite_texts", e))?;
                c.execute("DELETE FROM memory_vectors WHERE memory_rid = ?", [rid])
                    .map_err(|e| err("rewrite_texts", e))?;
                c.execute("UPDATE memories SET row_version = row_version + 1 WHERE rid = ?", [rid])
                    .map_err(|e| err("rewrite_texts", e))?;
                crate::history::invalidate_memory(c, rid)?;
                k
            }
            TextKind::Message => {
                crate::history::invalidate_message(c, rid)?;
                c.execute(
                    "UPDATE episode_messages SET text = ?1, name = coalesce(?2, name) WHERE rid = ?3",
                    params![w.text, w.extra, rid],
                )
                .map_err(|e| err("rewrite_texts", e))?
            }
            TextKind::Note => c
                .execute(
                    "UPDATE notes SET committed = ?1, committed_tokens = ?2, etag = ?3 WHERE session_rid = ?4 AND section = ?5",
                    params![w.text, i64::from(estimate_tokens(&w.text)), etag(&w.text), rid, w.key],
                )
                .map_err(|e| err("rewrite_texts", e))?,
            TextKind::NoteDelta => c
                .execute("UPDATE note_deltas SET text = ? WHERE rid = ?", params![w.text, rid])
                .map_err(|e| err("rewrite_texts", e))?,
            TextKind::Watchpoint => c
                .execute("UPDATE watchpoints SET text = ? WHERE rid = ?", params![w.text, rid])
                .map_err(|e| err("rewrite_texts", e))?,
            TextKind::IdentityReason => c
                .execute("UPDATE identity_log SET reason = ? WHERE seq = ?", params![w.text, rid])
                .map_err(|e| err("rewrite_texts", e))?,
            TextKind::ForgetReason => c
                .execute("UPDATE forget_log SET reason = ? WHERE seq = ?", params![w.text, rid])
                .map_err(|e| err("rewrite_texts", e))?,
            // A stored response cannot be edited: it and its key are dropped (a replay is refused).
            TextKind::OpsResponse => c
                .execute(
                    "UPDATE ops_log SET response = NULL, idempotency_key = NULL, input_hash = NULL WHERE seq = ?",
                    [rid],
                )
                .map_err(|e| err("rewrite_texts", e))?,
        } as u64;
    }
    Ok(n)
}

/// Rids (or key pairs) moved by one statement family, at most `budget`.
fn ints(c: &Connection, sql: &str, p: impl rusqlite::Params, budget: u32) -> Result<Vec<i64>, StoreError> {
    let mut st = c.prepare_cached(&format!("{sql} LIMIT {budget}")).map_err(|e| err("repoint", e))?;
    let v = st
        .query_map(p, |r| r.get::<_, i64>(0))
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("repoint", e))?;
    Ok(v)
}

pub fn repoint_node(c: &Connection, from: NodeRid, into: NodeRid, limit: u32) -> Result<RepointReport, StoreError> {
    let (f, i) = (from.0 as i64, into.0 as i64);
    let mut budget = limit;
    let mut rows = 0u32;
    let ex = |sql: &str, p: &[&dyn rusqlite::ToSql]| c.execute(sql, p).map_err(|e| err("repoint", e));
    // A mention the placeholder already has is dropped; the others move.
    ex(
        "DELETE FROM mentions WHERE node_rid = ?1 AND EXISTS (SELECT 1 FROM mentions m WHERE m.node_rid = ?2
           AND m.memory_rid = mentions.memory_rid AND m.role = mentions.role)",
        &[&f, &i],
    )?;
    let pairs: Vec<(i64, i64)> = {
        let mut st = c
            .prepare_cached(&format!("SELECT memory_rid, role FROM mentions WHERE node_rid = ? LIMIT {budget}"))
            .map_err(|e| err("repoint", e))?;
        let v = st
            .query_map([f], |r| Ok((r.get(0)?, r.get(1)?)))
            .and_then(|it| it.collect::<Result<Vec<_>, _>>())
            .map_err(|e| err("repoint", e))?;
        v
    };
    for (m, role) in &pairs {
        crate::history::invalidate_memory(c, *m)?;
        ex(
            "UPDATE mentions SET node_rid = ?1 WHERE node_rid = ?2 AND memory_rid = ?3 AND role = ?4",
            &[&i, &f, m, role],
        )?;
    }
    rows += pairs.len() as u32;
    budget = budget.saturating_sub(pairs.len() as u32);
    for col in ["subject_rid", "object_rid"] {
        if budget == 0 {
            break;
        }
        let rids = ints(c, &format!("SELECT rid FROM memories WHERE {col} = ?1"), [f], budget)?;
        for r in &rids {
            crate::history::invalidate_memory(c, *r)?;
            ex(&format!("UPDATE memories SET {col} = ?1 WHERE rid = ?2"), &[&i, r])?;
        }
        rows += rids.len() as u32;
        budget = budget.saturating_sub(rids.len() as u32);
    }
    if budget > 0 {
        let rids = ints(c, "SELECT rid FROM episode_messages WHERE author_rid = ?1", [f], budget)?;
        for r in &rids {
            crate::history::invalidate_message(c, *r)?;
            ex("UPDATE episode_messages SET author_rid = ?1 WHERE rid = ?2", &[&i, r])?;
        }
        rows += rids.len() as u32;
    }
    let left: i64 = c
        .query_row(
            "SELECT (SELECT count(*) FROM mentions WHERE node_rid = ?1) + (SELECT count(*) FROM memories WHERE subject_rid = ?1
               OR object_rid = ?1) + (SELECT count(*) FROM episode_messages WHERE author_rid = ?1)",
            [f],
            |r| r.get(0),
        )
        .map_err(|e| err("repoint", e))?;
    let done = left == 0;
    if done {
        ex(
            "UPDATE core_memories SET counterpart_rid = ?1 WHERE counterpart_rid = ?2",
            &[&i, &f],
        )?;
        ex("UPDATE watchpoints SET on_entity_rid = ?1 WHERE on_entity_rid = ?2", &[&i, &f])?;
        if let Some(s) = crate::identity::entity_stats(c, from)? {
            crate::identity::put_entity_stats(c, &[EntityStatsDelta { node: into, delta: s }])?;
            ex("DELETE FROM entity_stats WHERE node_rid = ?1", &[&f])?;
        }
    }
    Ok(RepointReport { rows, done })
}

pub fn erase_node(c: &Connection, node: NodeRid, t: &Tombstone) -> Result<(), StoreError> {
    let rid = node.0 as i64;
    let id: Option<String> = c
        .query_row("SELECT id FROM nodes WHERE rid = ?", [rid], |r| r.get(0))
        .optional()
        .map_err(|e| err("erase_node", e))?;
    let Some(id) = id else {
        return Err(StoreError::new(StoreErrorKind::NotFound, "unknown node"));
    };
    c.execute(
        "INSERT OR REPLACE INTO tombstones(id, kind, deleted_at, reason) VALUES (?, ?, ?, ?)",
        params![id, t.kind, t.deleted_at, t.reason],
    )
    .map_err(|e| err("erase_node", e))?;
    c.execute("DELETE FROM node_names WHERE rowid = ?", [rid])
        .map_err(|e| err("erase_node", e))?;
    c.execute("DELETE FROM nodes WHERE rid = ?", [rid])
        .map_err(|e| err("erase_node", e))?;
    Ok(())
}

const LOG: &str =
    "SELECT seq, at, placeholder_rid, label, requested_by, attribution, reason, counts, state, start_revision, checkpoint FROM forget_log";

fn log_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Result<ForgetLogEntry, StoreError>> {
    let Some(state) = ForgetState::from_word(&r.get::<_, String>(8)?) else {
        return Ok(Err(integrity("forget_log state")));
    };
    Ok(Ok(ForgetLogEntry {
        seq: r.get::<_, i64>(0)? as u64,
        at: r.get(1)?,
        placeholder: r.get::<_, Option<i64>>(2)?.map(|x| x as u64),
        label: r.get(3)?,
        requested_by: r.get(4)?,
        attribution: r.get(5)?,
        reason: r.get(6)?,
        counts: r.get(7)?,
        state,
        start_revision: r.get::<_, i64>(9)? as u64,
        checkpoint: r.get(10)?,
    }))
}

pub fn forget_log(c: &Connection, seq: u64) -> Result<Option<ForgetLogEntry>, StoreError> {
    c.query_row(&format!("{LOG} WHERE seq = ?"), [seq as i64], log_row)
        .optional()
        .map_err(|e| err("forget_log", e))?
        .transpose()
}

pub fn forget_logs(c: &Connection) -> Result<Vec<ForgetLogEntry>, StoreError> {
    let mut st = c.prepare_cached(&format!("{LOG} ORDER BY seq")).map_err(|e| err("forget_log", e))?;
    let rows = st
        .query_map([], log_row)
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("forget_log", e))?;
    rows.into_iter().collect()
}

pub fn log_forget(c: &Connection, e: &ForgetLogEntry) -> Result<u64, StoreError> {
    if e.seq == 0 {
        c.execute(
            "INSERT INTO forget_log(at, kind, placeholder_rid, label, requested_by, attribution, reason, counts, state, start_revision, checkpoint)
             VALUES (?, 'person', ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                e.at,
                e.placeholder.map(|x| x as i64),
                e.label,
                e.requested_by,
                e.attribution,
                e.reason,
                e.counts,
                e.state.word(),
                e.start_revision as i64,
                e.checkpoint
            ],
        )
        .map_err(|x| err("log_forget", x))?;
        return Ok(c.last_insert_rowid() as u64);
    }
    let n = c
        .execute(
            "UPDATE forget_log SET at = ?, placeholder_rid = ?, label = ?, requested_by = ?, attribution = ?, reason = ?, counts = ?,
           state = ?, start_revision = ?, checkpoint = ? WHERE seq = ?",
            params![
                e.at,
                e.placeholder.map(|x| x as i64),
                e.label,
                e.requested_by,
                e.attribution,
                e.reason,
                e.counts,
                e.state.word(),
                e.start_revision as i64,
                e.checkpoint,
                e.seq as i64
            ],
        )
        .map_err(|x| err("log_forget", x))?;
    if n == 0 {
        // The next row of an import: inserted with its own seq.
        let last: i64 = c
            .query_row("SELECT COALESCE(MAX(seq), 0) FROM forget_log", [], |r| r.get(0))
            .map_err(|x| err("log_forget", x))?;
        if e.seq as i64 != last + 1 {
            return Err(StoreError::new(StoreErrorKind::NotFound, "forget_log row"));
        }
        c.execute(
            "INSERT INTO forget_log(seq, at, kind, placeholder_rid, label, requested_by, attribution, reason, counts, state, start_revision, checkpoint)
             VALUES (?, ?, 'person', ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                e.seq as i64,
                e.at,
                e.placeholder.map(|x| x as i64),
                e.label,
                e.requested_by,
                e.attribution,
                e.reason,
                e.counts,
                e.state.word(),
                e.start_revision as i64,
                e.checkpoint
            ],
        )
        .map_err(|x| err("log_forget", x))?;
    }
    Ok(e.seq)
}

/// The lexical indexes merged (FTS5 `optimize`), then the caller compacts and truncates.
pub fn optimize_indexes(c: &Connection) -> Result<(), StoreError> {
    for t in ["memory_fts", "detail_fts", "episode_fts", "node_names"] {
        c.execute(&format!("INSERT INTO {t}({t}) VALUES('optimize')"), [])
            .map_err(|e| err("optimize", e))?;
    }
    Ok(())
}
