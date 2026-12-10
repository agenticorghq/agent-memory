//! Maintenance, the hourly purge and the outbox read in SQLite (P1a A10).

use std::path::Path;

use agent_memory_core::storage::*;
use rusqlite::{params, Connection};

use crate::json;
use crate::rows::err;

pub fn events_since(c: &Connection, seq: EventSeq, limit: u32) -> Result<Vec<(EventSeq, NewEvent)>, StoreError> {
    let mut st = c
        .prepare_cached("SELECT seq, at, kind, subject, session_id, data FROM memory_events WHERE seq > ?1 ORDER BY seq LIMIT ?2")
        .map_err(|e| err("events_since", e))?;
    let rows = st
        .query_map(params![seq.0 as i64, i64::from(limit)], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, String>(5)?,
            ))
        })
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("events_since", e))?;
    Ok(rows
        .into_iter()
        .map(|(seq, at, kind, subject, session, data)| {
            (
                EventSeq(seq as u64),
                NewEvent {
                    at,
                    kind: kind as i32,
                    subject,
                    session,
                    data: json::parse_object(&data).unwrap_or_default(),
                },
            )
        })
        .collect())
}

pub fn check(c: &Connection) -> Result<CheckReport, StoreError> {
    let mut problems = Vec::new();
    let mut st = c.prepare("PRAGMA integrity_check").map_err(|e| err("check", e))?;
    let rows: Vec<String> = st
        .query_map([], |r| r.get::<_, String>(0))
        .and_then(|it| it.collect())
        .map_err(|e| err("check", e))?;
    problems.extend(rows.into_iter().filter(|r| r != "ok").map(|r| format!("integrity: {r}")));
    let mut st = c.prepare("PRAGMA foreign_key_check").map_err(|e| err("check", e))?;
    let fks: Vec<(String, i64)> = st
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?.unwrap_or(0))))
        .and_then(|it| it.collect())
        .map_err(|e| err("check", e))?;
    problems.extend(fks.into_iter().map(|(t, rid)| format!("foreign key: {t} row {rid}")));
    Ok(CheckReport {
        ok: problems.is_empty(),
        problems,
    })
}

pub fn backup_into(c: &Connection, dest: &Path) -> Result<(), StoreError> {
    if dest.exists() {
        return Err(StoreError::new(StoreErrorKind::Conflict, "the backup file exists"));
    }
    let path = dest.to_string_lossy().into_owned();
    c.execute("VACUUM INTO ?1", [path]).map_err(|e| err("backup", e))?;
    Ok(())
}

/// Rebuilds the contentless full-text tables from their rows.
pub fn rebuild_derived(c: &Connection) -> Result<RebuildReport, StoreError> {
    let run = |sql: &str| c.execute(sql, []).map_err(|e| err("rebuild_derived", e));
    run("DELETE FROM memory_fts")?;
    run("DELETE FROM memory_lex_pending")?;
    let memories = run("INSERT INTO memory_fts(rowid, text, search_extra) SELECT rid, text, search_extra FROM memories WHERE status <> 5")?;
    run("DELETE FROM detail_fts")?;
    let details = run("INSERT INTO detail_fts(rowid, detail) SELECT memory_rid, detail FROM memory_details")?;
    run("DELETE FROM episode_fts")?;
    let messages = run("INSERT INTO episode_fts(rowid, text) SELECT rid, text FROM episode_messages")?;
    Ok(RebuildReport {
        memories: memories as u64,
        details: details as u64,
        episode_messages: messages as u64,
    })
}

pub fn purge_expired(c: &Connection, p: &PurgePolicy) -> Result<PurgeReport, StoreError> {
    let exec = |sql: &str, v: i64| c.execute(sql, params![v]).map_err(|e| err("purge_expired", e));
    // Keys are unique only inside their window (ops_idem): free them, keep the log row.
    let idem = exec(
        "UPDATE ops_log SET idempotency_key = NULL, input_hash = NULL, response = NULL
         WHERE idempotency_key IS NOT NULL AND at < ?1",
        p.idempotency_before,
    )?;
    let events = exec("DELETE FROM memory_events WHERE at < ?1", p.events_before)?;
    exec(
        "DELETE FROM store_meta WHERE key IN (SELECT 'job_payload:' || rid FROM pipeline_jobs WHERE state = 3 AND created_at < ?1)",
        p.dead_jobs_before,
    )?;
    let dead = exec("DELETE FROM pipeline_jobs WHERE state = 3 AND created_at < ?1", p.dead_jobs_before)?;
    let exposures = exec("DELETE FROM exposures WHERE shown_at < ?1", p.exposures_before)?;
    let mentions = exec(
        "UPDATE mentions SET current = 0 WHERE current = 1 AND memory_rid IN
           (SELECT rid FROM memories WHERE valid_to IS NOT NULL AND valid_to <= ?1)",
        p.now,
    )?;
    Ok(PurgeReport {
        idempotency_keys: idem as u64,
        events: events as u64,
        dead_jobs: dead as u64,
        exposures: exposures as u64,
        mentions_expired: mentions as u64,
    })
}

pub fn clear_idempotency(c: &Connection, caller: &str, key: &str) -> Result<(), StoreError> {
    c.execute(
        "UPDATE ops_log SET idempotency_key = NULL, input_hash = NULL, response = NULL WHERE caller = ?1 AND idempotency_key = ?2",
        params![caller, key],
    )
    .map_err(|e| err("clear_idempotency", e))?;
    Ok(())
}

pub fn requeue_dead(c: &Connection, now: Millis) -> Result<u64, StoreError> {
    // A dead job whose target already has a ready twin is dropped (jobs_once), with its payload.
    c.execute(
        "DELETE FROM store_meta WHERE key IN (SELECT 'job_payload:' || rid FROM pipeline_jobs WHERE state = 3 AND EXISTS
           (SELECT 1 FROM pipeline_jobs r WHERE r.state = 0 AND r.kind = pipeline_jobs.kind AND r.target = pipeline_jobs.target))",
        [],
    )
    .map_err(|e| err("requeue_dead", e))?;
    let dropped = c
        .execute(
            "DELETE FROM pipeline_jobs WHERE state = 3 AND EXISTS
           (SELECT 1 FROM pipeline_jobs r WHERE r.state = 0 AND r.kind = pipeline_jobs.kind AND r.target = pipeline_jobs.target)",
            [],
        )
        .map_err(|e| err("requeue_dead", e))?;
    let n = c
        .execute(
            "UPDATE pipeline_jobs SET state = 0, attempts = 0, next_attempt_at = ?1, last_error = NULL WHERE state = 3",
            [now],
        )
        .map_err(|e| err("requeue_dead", e))?;
    Ok((n + dropped) as u64)
}

pub fn purge_all_content(c: &Connection, now: Millis, reason: &str) -> Result<u64, StoreError> {
    // The snapshot records go first, so the deletes below log nothing; the files go with them (a
    // rolled back purge finds its records and no files, and reads the table until the next close).
    let plain = |sql: &str| c.execute(sql, []).map_err(|e| err("purge_all_content", e));
    plain("DELETE FROM store_meta WHERE key LIKE 'codes_snapshot:%'")?;
    plain("DELETE FROM memory_codes_log")?;
    crate::code_snapshot::remove_all(c);
    let run = |sql: &str| c.execute(sql, params![now, reason]).map_err(|e| err("purge_all_content", e));
    run("INSERT OR REPLACE INTO tombstones(id, kind, deleted_at, reason) SELECT id, 'memory', ?1, ?2 FROM memories")?;
    run("INSERT OR REPLACE INTO tombstones(id, kind, deleted_at, reason) SELECT id, 'episode', ?1, ?2 FROM episodes")?;
    run("INSERT OR REPLACE INTO tombstones(id, kind, deleted_at, reason) SELECT id, 'watchpoint', ?1, ?2 FROM watchpoints")?;
    plain("DELETE FROM store_meta WHERE key LIKE 'job_payload:%'")?;
    plain("DELETE FROM pipeline_jobs")?;
    let n = plain("DELETE FROM memories")?;
    plain("DELETE FROM episodes")?;
    plain("DELETE FROM watchpoints")?;
    plain("DELETE FROM note_deltas")?;
    plain("DELETE FROM notes")?;
    plain("DELETE FROM exposures")?;
    plain("DELETE FROM sources")?;
    plain("DELETE FROM node_names WHERE rowid IN (SELECT rid FROM nodes WHERE is_self = 0)")?;
    plain("DELETE FROM nodes WHERE is_self = 0")?;
    Ok(n as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, SeekFrom, Write};

    /// `maintain check` on a corrupted copy reports problems (and a sound copy passes).
    #[test]
    fn check_finds_a_corrupted_copy() {
        let dir = std::env::temp_dir().join(format!("amt-corrupt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("copy.db");
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(
                "PRAGMA journal_mode = DELETE;
                 CREATE TABLE t(a INTEGER PRIMARY KEY, b TEXT); CREATE INDEX t_b ON t(b);
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5000)
                 INSERT INTO t SELECT i, 'row number ' || i FROM n;",
            )
            .unwrap();
            assert!(check(&c).unwrap().ok);
        }
        // Damage the middle of the file: whole pages of garbage.
        let mut f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        f.seek(SeekFrom::Start(4096 * 6)).unwrap();
        f.write_all(&vec![0xAB; 4096 * 3]).unwrap();
        drop(f);
        let c = Connection::open(&path).unwrap();
        let r = check(&c);
        // SQLite may refuse the damaged page outright or list problems: either way it is not "ok".
        assert!(r.is_err() || !r.unwrap().ok);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
