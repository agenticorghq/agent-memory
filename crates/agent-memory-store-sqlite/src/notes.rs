//! Working memory in SQLite: notes, touch watchpoints, and scheduled commitments. The note merge
//! rules are in the core (`model::notes`).

use agent_memory_core::model::enums::Trust;
use agent_memory_core::model::notes as rules;
use agent_memory_core::ports::Uuid;
use agent_memory_core::storage::*;
use rusqlite::{params, Connection, OptionalExtension, Params, Row};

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

const WATCH_COLUMNS: &str = "w.rid, w.id, w.ref, w.on_entity_rid, w.on_file_glob, w.on_tool,
    w.text, w.one_shot, w.trust, w.created_at, w.created_by, w.done_at,
    s.due_at, s.revision, s.acknowledged_at, s.cancelled";

fn watch_row(row: &Row<'_>) -> rusqlite::Result<Result<Watchpoint, StoreError>> {
    let id: String = row.get(1)?;
    let Some(id) = Uuid::parse(&id) else {
        return Ok(Err(integrity("watchpoint id")));
    };
    let Some(trust) = Trust::from_int(row.get(8)?) else {
        return Ok(Err(integrity("watchpoint trust")));
    };
    let schedule = match row.get::<_, Option<Millis>>(12)? {
        Some(due_at) => Some(WatchSchedule {
            due_at,
            revision: row.get::<_, i64>(13)? as u64,
            acknowledged_at: row.get(14)?,
            cancelled: row.get(15)?,
        }),
        None => None,
    };
    Ok(Ok(Watchpoint {
        rid: WatchRid(row.get::<_, i64>(0)? as u64),
        id,
        r#ref: row.get(2)?,
        on_entity: row.get::<_, Option<i64>>(3)?.map(|e| NodeRid(e as u64)),
        on_file_glob: row.get(4)?,
        on_tool: row.get(5)?,
        text: row.get(6)?,
        one_shot: row.get(7)?,
        trust,
        created_at: row.get(9)?,
        created_by: row.get(10)?,
        done_at: row.get(11)?,
        schedule,
    }))
}

fn read_watches(c: &Connection, sql: &str, params: impl Params, op: &str) -> Result<Vec<Watchpoint>, StoreError> {
    let mut st = c.prepare_cached(sql).map_err(|e| err(op, e))?;
    let rows = st.query_map(params, watch_row).map_err(|e| err(op, e))?;
    rows.map(|row| row.map_err(|e| err(op, e)).and_then(|w| w)).collect()
}

pub fn watchpoints(c: &Connection, active_only: bool, touch_only: bool) -> Result<Vec<Watchpoint>, StoreError> {
    let filter = match (active_only, touch_only) {
        (true, true) => "WHERE w.done_at IS NULL AND s.watch_rid IS NULL",
        (true, false) => "WHERE w.done_at IS NULL AND COALESCE(s.cancelled, 0) = 0",
        (false, true) => "WHERE s.watch_rid IS NULL",
        (false, false) => "",
    };
    let sql = format!(
        "SELECT {WATCH_COLUMNS} FROM watchpoints w LEFT JOIN watch_schedules s ON s.watch_rid = w.rid
         {filter} ORDER BY w.created_at, w.rid"
    );
    read_watches(c, &sql, [], "watchpoints")
}

pub fn pending_watches_window(
    c: &Connection,
    after_due: Option<Millis>,
    through_due: Option<Millis>,
    offset: u32,
    limit: u32,
) -> Result<Vec<Watchpoint>, StoreError> {
    if after_due == Some(Millis::MAX) || limit == 0 {
        return Ok(vec![]);
    }
    let from = after_due.map_or(Millis::MIN, |after| after + 1);
    let through = through_due.unwrap_or(Millis::MAX);
    let sql = format!(
        "SELECT {WATCH_COLUMNS} FROM watch_schedules s INDEXED BY watch_schedules_pending
         JOIN watchpoints w ON w.rid = s.watch_rid
         WHERE s.finished = 0 AND s.cancelled = 0 AND s.acknowledged_at IS NULL
           AND s.due_at BETWEEN ?1 AND ?2 AND w.done_at IS NULL
         ORDER BY s.due_at, w.ref, w.rid LIMIT ?3 OFFSET ?4"
    );
    read_watches(c, &sql, params![from, through, limit, offset], "pending_watches")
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

// A caller can recover from a failed operation inside a larger transaction. Keep the two writes
// of an insert or deletion together even when that caller does not roll back its transaction.
fn change_watch<T>(c: &Connection, op: &str, change: impl FnOnce() -> Result<T, StoreError>) -> Result<T, StoreError> {
    c.execute_batch("SAVEPOINT change_watchpoint").map_err(|e| err(op, e))?;
    let result = change().and_then(|value| {
        c.execute_batch("RELEASE change_watchpoint").map_err(|e| err(op, e))?;
        Ok(value)
    });
    if result.is_err() {
        c.execute_batch("ROLLBACK TO change_watchpoint; RELEASE change_watchpoint")
            .map_err(|e| err(op, e))?;
    }
    result
}

pub fn put_watchpoint(c: &Connection, w: &NewWatchpoint) -> Result<WatchRid, StoreError> {
    let Some(s) = w.schedule else { return insert_watchpoint(c, w) };
    if w.on_entity.is_none() || w.on_file_glob.is_some() || w.on_tool.is_some() {
        return Err(StoreError::new(
            StoreErrorKind::Invalid,
            "a schedule needs an owner and no touch trigger",
        ));
    }
    change_watch(c, "put_watchpoint", || {
        let rid = insert_watchpoint(c, w)?;
        c.prepare_cached("INSERT INTO watch_schedules(watch_rid, due_at, revision, acknowledged_at, cancelled) VALUES (?1,?2,?3,?4,?5)")
            .and_then(|mut st| st.execute(params![rid.0 as i64, s.due_at, s.revision as i64, s.acknowledged_at, s.cancelled]))
            .map_err(|e| err("put_watchpoint", e))?;
        Ok(rid)
    })
}

fn insert_watchpoint(c: &Connection, w: &NewWatchpoint) -> Result<WatchRid, StoreError> {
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

pub fn update_watch_schedule(c: &Connection, w: WatchRid, s: &WatchSchedule) -> Result<(), StoreError> {
    let n = c
        .prepare_cached("UPDATE watch_schedules SET due_at = ?2, revision = ?3, acknowledged_at = ?4, cancelled = ?5 WHERE watch_rid = ?1")
        .and_then(|mut st| st.execute(params![w.0 as i64, s.due_at, s.revision as i64, s.acknowledged_at, s.cancelled]))
        .map_err(|e| err("update_watch_schedule", e))?;
    if n == 0 {
        return Err(StoreError::new(StoreErrorKind::NotFound, "unknown watch schedule"));
    }
    Ok(())
}

pub fn finish_watchpoint(c: &Connection, w: WatchRid, now: Millis) -> Result<bool, StoreError> {
    let n = c
        .prepare_cached("UPDATE watchpoints SET done_at = ?2 WHERE rid = ?1 AND done_at IS NULL")
        .and_then(|mut st| st.execute(params![w.0 as i64, now]))
        .map_err(|e| err("finish_watchpoint", e))?;
    Ok(n > 0)
}

pub fn delete_watchpoint(c: &Connection, w: WatchRid, t: &Tombstone) -> Result<bool, StoreError> {
    change_watch(c, "delete_watchpoint", || {
        let id: Option<String> = c
            .prepare_cached("DELETE FROM watchpoints WHERE rid = ?1 RETURNING id")
            .and_then(|mut st| st.query_row([w.0 as i64], |r| r.get(0)))
            .optional()
            .map_err(|e| err("delete_watchpoint", e))?;
        let Some(id) = id else { return Ok(false) };
        crate::export::put_tombstone(
            c,
            &TombstoneRec {
                id,
                kind: t.kind.to_string(),
                deleted_at: t.deleted_at,
                reason: t.reason.clone(),
            },
        )?;
        Ok(true)
    })
}
