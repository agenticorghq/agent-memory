//! Working memory in SQLite (P1a A9): `notes`, `note_deltas` and `watchpoints` (schema v1). The
//! merge rules are the core's (`model::notes`); this module reads and writes rows.

use agent_memory_core::model::enums::Trust;
use agent_memory_core::model::notes as rules;
use agent_memory_core::ports::Uuid;
use agent_memory_core::storage::*;
use rusqlite::{params, Connection, OptionalExtension};

use crate::rows::{err, integrity};

fn scope_rid(scope: NoteScope, session: SessionRid) -> i64 {
    match scope {
        NoteScope::Agent => 0,
        NoteScope::Session => session.0 as i64,
    }
}

pub fn session_rid(c: &Connection, id: &str) -> Result<Option<SessionRid>, StoreError> {
    c.query_row("SELECT rid FROM sessions WHERE id = ?", [id], |r| r.get::<_, i64>(0))
        .optional()
        .map(|o| o.map(|r| SessionRid(r as u64)))
        .map_err(|e| err("session_rid", e))
}

fn rows(c: &Connection, scope: NoteScope, session: SessionRid) -> Result<Vec<NoteRow>, StoreError> {
    let mut st = c
        .prepare_cached("SELECT section, committed, updated_at, updated_by FROM notes WHERE session_rid = ? ORDER BY section")
        .map_err(|e| err("notes", e))?;
    let out = st
        .query_map([scope_rid(scope, session)], |r| {
            Ok(NoteRow {
                section: r.get(0)?,
                committed: r.get(1)?,
                updated_at: r.get(2)?,
                updated_by: r.get(3)?,
            })
        })
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("notes", e))?;
    Ok(out)
}

pub fn deltas(c: &Connection, scope: NoteScope, session: SessionRid) -> Result<Vec<NoteDelta>, StoreError> {
    let mut st = c
        .prepare_cached(
            "SELECT section, op, text, if_etag, created_at FROM note_deltas
             WHERE session_rid = ?1 AND scope_rid = ?2 ORDER BY rid",
        )
        .map_err(|e| err("note_deltas", e))?;
    let raw = st
        .query_map(params![session.0 as i64, scope_rid(scope, session)], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("note_deltas", e))?;
    raw.into_iter()
        .map(|(section, op, text, if_etag, created_at)| {
            Ok(NoteDelta {
                scope,
                section,
                session,
                op: NoteOp::from_int(op).ok_or_else(|| integrity("note op"))?,
                text,
                if_etag,
                created_at,
            })
        })
        .collect()
}

pub fn notes(c: &Connection, scope: NoteScope, session: SessionRid) -> Result<Vec<Note>, StoreError> {
    Ok(rules::view(scope, rows(c, scope, session)?, &deltas(c, scope, session)?))
}

pub fn watchpoints(c: &Connection, active_only: bool) -> Result<Vec<Watchpoint>, StoreError> {
    let sql = if active_only {
        "SELECT rid, id, ref, on_entity_rid, on_file_glob, on_tool, text, one_shot, trust, created_at, created_by, done_at
         FROM watchpoints WHERE done_at IS NULL ORDER BY created_at, rid"
    } else {
        "SELECT rid, id, ref, on_entity_rid, on_file_glob, on_tool, text, one_shot, trust, created_at, created_by, done_at
         FROM watchpoints ORDER BY created_at, rid"
    };
    let mut st = c.prepare_cached(sql).map_err(|e| err("watchpoints", e))?;
    let raw = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, i64>(8)?,
                r.get::<_, i64>(9)?,
                r.get::<_, String>(10)?,
                r.get::<_, Option<i64>>(11)?,
            ))
        })
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("watchpoints", e))?;
    raw.into_iter()
        .map(
            |(rid, id, r#ref, ent, glob, tool, text, one_shot, trust, created_at, created_by, done_at)| {
                Ok(Watchpoint {
                    rid: WatchRid(rid as u64),
                    id: Uuid::parse(&id).ok_or_else(|| integrity("watchpoint id"))?,
                    r#ref,
                    on_entity: ent.map(|e| NodeRid(e as u64)),
                    on_file_glob: glob,
                    on_tool: tool,
                    text,
                    one_shot: one_shot != 0,
                    trust: Trust::from_int(trust).ok_or_else(|| integrity("trust"))?,
                    created_at,
                    created_by,
                    done_at,
                })
            },
        )
        .collect()
}

pub fn put_note_delta(c: &Connection, d: &NoteDelta) -> Result<(), StoreError> {
    let scope = scope_rid(d.scope, d.session);
    c.prepare_cached(
        "INSERT INTO note_deltas(scope_rid, section, session_rid, op, text, if_etag, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7)",
    )
    .and_then(|mut st| {
        st.execute(params![
            scope,
            d.section,
            d.session.0 as i64,
            d.op as i64,
            d.text,
            d.if_etag,
            d.created_at
        ])
    })
    .map_err(|e| err("put_note_delta", e))?;
    Ok(())
}

pub fn commit_notes(
    c: &Connection,
    scope: NoteScope,
    session: SessionRid,
    now: Millis,
    by: &str,
    max_tokens: u32,
) -> Result<NoteCommitReport, StoreError> {
    let mine = deltas(c, scope, session)?;
    let current = rows(c, scope, session)?;
    let key = scope_rid(scope, session);
    let mut report = NoteCommitReport::default();
    for (section, new, conflict) in rules::commit(&current, &mine, max_tokens) {
        if conflict {
            report.conflicts.push(section.clone());
        }
        if let Some(text) = new {
            let tokens = agent_memory_core::text::estimate_tokens(&text);
            c.prepare_cached(
                "INSERT INTO notes(session_rid, section, committed, committed_tokens, etag, updated_at, updated_by)
                 VALUES (?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(session_rid, section) DO UPDATE SET committed = excluded.committed,
                   committed_tokens = excluded.committed_tokens, etag = excluded.etag,
                   updated_at = excluded.updated_at, updated_by = excluded.updated_by",
            )
            .and_then(|mut st| st.execute(params![key, section, text, tokens, rules::etag(&text), now, by]))
            .map_err(|e| err("commit_notes", e))?;
            report.changed.push(section);
        }
    }
    c.prepare_cached("DELETE FROM note_deltas WHERE session_rid = ?1 AND scope_rid = ?2")
        .and_then(|mut st| st.execute(params![session.0 as i64, key]))
        .map_err(|e| err("commit_notes", e))?;
    Ok(report)
}

pub fn put_watchpoint(c: &Connection, w: &NewWatchpoint) -> Result<WatchRid, StoreError> {
    let rid: i64 = c
        .prepare_cached(
            "INSERT INTO watchpoints(id, ref, on_entity_rid, on_file_glob, on_tool, text, one_shot, trust, created_at, created_by)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10) RETURNING rid",
        )
        .and_then(|mut st| {
            st.query_row(
                params![
                    w.id.hyphenated(),
                    w.r#ref,
                    w.on_entity.map(|n| n.0 as i64),
                    w.on_file_glob,
                    w.on_tool,
                    w.text,
                    i64::from(w.one_shot),
                    w.trust.as_int(),
                    w.created_at,
                    w.created_by
                ],
                |r| r.get(0),
            )
        })
        .map_err(|e| err("put_watchpoint", e))?;
    Ok(WatchRid(rid as u64))
}

pub fn finish_watchpoint(c: &Connection, w: WatchRid, now: Millis) -> Result<bool, StoreError> {
    let n = c
        .prepare_cached("UPDATE watchpoints SET done_at = ?2 WHERE rid = ?1 AND done_at IS NULL")
        .and_then(|mut st| st.execute(params![w.0 as i64, now]))
        .map_err(|e| err("finish_watchpoint", e))?;
    Ok(n > 0)
}
