//! The job queue's leases (ingestion §5): claim and finish (moved from `write.rs` to keep it under
//! the 800-line target) and lease release (P1a A2): jobs a stopped worker held go back to ready.

use agent_memory_core::storage::*;
use rusqlite::{params, Connection, OptionalExtension};

use crate::rows::err;

/// Returns every job leased by `worker` to the ready state. A job whose `(kind, target)` already
/// has a ready job behind it is dropped (the newer one covers the target, `jobs_once`).
pub fn release_leases(c: &Connection, worker: &str) -> Result<u64, StoreError> {
    // The claim's extraction mapping belongs to the released lease: it goes with it, for the jobs
    // that return to ready as for those dropped for their ready twin (a re-claim clears it too).
    c.execute(
        "DELETE FROM store_meta WHERE key IN (SELECT 'job_payload:' || rid FROM pipeline_jobs WHERE state = 1 AND lease_owner = ?1)",
        params![worker],
    )
    .map_err(|e| err("release_leases", e))?;
    let dropped = c
        .execute(
        "DELETE FROM pipeline_jobs WHERE state = 1 AND lease_owner = ?1
           AND EXISTS (SELECT 1 FROM pipeline_jobs r WHERE r.state = 0 AND r.kind = pipeline_jobs.kind AND r.target = pipeline_jobs.target)",
        params![worker],
    )
    .map_err(|e| err("release_leases", e))?;
    let n = c
        .execute(
            "UPDATE pipeline_jobs SET state = 0, lease_token = NULL, lease_owner = NULL, lease_expires_at = NULL
             WHERE state = 1 AND lease_owner = ?1",
            params![worker],
        )
        .map_err(|e| err("release_leases", e))?;
    Ok((n + dropped) as u64)
}

fn exec(c: &Connection, op: &str, sql: &str, p: impl rusqlite::Params) -> Result<usize, StoreError> {
    let mut st = c.prepare_cached(sql).map_err(|e| err(op, e))?;
    st.execute(p).map_err(|e| err(op, e))
}

pub fn claim(c: &Connection, w: &WorkerId, kinds: &[JobKind], now: Millis, lease: Millis, max: u32) -> Result<Vec<Lease>, StoreError> {
    if kinds.is_empty() || max == 0 {
        return Ok(vec![]);
    }
    let kinds_sql = kinds.iter().map(|k| (*k as i64).to_string()).collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT rid, kind, target, attempts FROM pipeline_jobs
         WHERE state IN (0,1) AND kind IN ({kinds_sql}) AND next_attempt_at <= ?1
           AND (state = 0 OR lease_expires_at <= ?1)
         ORDER BY priority DESC, rid ASC LIMIT ?2"
    );
    let found: Vec<(i64, i64, String, i64)> = c
        .prepare_cached(&sql)
        .and_then(|mut st| {
            st.query_map(params![now, i64::from(max)], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect()
        })
        .map_err(|e| err("claim", e))?;
    let mut out = Vec::with_capacity(found.len());
    for (rid, kind, target, attempts) in found {
        let token: String = c
            .prepare_cached(
                "UPDATE pipeline_jobs SET state = 1, lease_token = lower(hex(randomblob(16))), lease_owner = ?, lease_expires_at = ?
                 WHERE rid = ? RETURNING lease_token",
            )
            .and_then(|mut st| st.query_row(params![w, now + lease, rid], |r| r.get(0)))
            .map_err(|e| err("claim", e))?;
        crate::episodes::clear_job_payload(c, JobRid(rid as u64))?;
        let Some(kind) = kinds.iter().copied().find(|k| *k as i64 == kind) else {
            continue;
        };
        out.push(Lease {
            job: JobRid(rid as u64),
            kind,
            target,
            token,
            attempts: attempts as u32,
        });
    }
    Ok(out)
}

pub fn finish(c: &Connection, job: JobRid, token: &LeaseToken, outcome: &JobOutcome) -> Result<bool, StoreError> {
    let row: Option<(i64, Option<String>, i64, String)> = c
        .query_row(
            "SELECT state, lease_token, kind, target FROM pipeline_jobs WHERE rid = ?",
            [job.0 as i64],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(|e| err("finish", e))?;
    let Some((state, held, kind, target)) = row else { return Ok(false) };
    if state != 1 || held.as_deref() != Some(token.as_str()) {
        return Ok(false);
    }
    let rid = job.0 as i64;
    crate::episodes::clear_job_payload(c, job)?;
    let (tried, error, again) = match outcome {
        JobOutcome::Done => {
            exec(c, "finish", "DELETE FROM pipeline_jobs WHERE rid = ?", [rid])?;
            return Ok(true);
        }
        JobOutcome::Later(at) => (0, None, Some(*at)),
        JobOutcome::Failed { error, retry_at } => (1, Some(error.chars().take(1024).collect::<String>()), *retry_at),
    };
    let Some(at) = again else {
        exec(
            c,
            "finish",
            "UPDATE pipeline_jobs SET state = 3, attempts = attempts + ?, last_error = ?,
               lease_token = NULL, lease_owner = NULL, lease_expires_at = NULL WHERE rid = ?",
            params![tried, error, rid],
        )?;
        return Ok(true);
    };
    // SPEC: `jobs_once` allows one ready job per (kind, target); a failed job whose
    // target got a ready twin while it was leased is dropped (the twin runs).
    let twin: Option<i64> = c
        .query_row(
            "SELECT rid FROM pipeline_jobs WHERE kind = ? AND target = ? AND state = 0",
            params![kind, target],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| err("finish", e))?;
    if twin.is_some() {
        exec(c, "finish", "DELETE FROM pipeline_jobs WHERE rid = ?", [rid])?;
    } else {
        exec(
            c,
            "finish",
            "UPDATE pipeline_jobs SET state = 0, attempts = attempts + ?, next_attempt_at = ?, last_error = coalesce(?, last_error),
               lease_token = NULL, lease_owner = NULL, lease_expires_at = NULL WHERE rid = ?",
            params![tried, at, error, rid],
        )?;
    }
    Ok(true)
}

pub fn pipeline_depth(c: &Connection) -> Result<PipelineDepth, StoreError> {
    let pending: i64 = c
        .query_row("SELECT count(*) FROM memories WHERE stage < 4", [], |r| r.get(0))
        .map_err(|e| err("pipeline_depth", e))?;
    let mut d = PipelineDepth {
        pending_memories: pending as u64,
        ..Default::default()
    };
    let mut st = c
        .prepare_cached("SELECT state, count(*) FROM pipeline_jobs GROUP BY state")
        .map_err(|e| err("pipeline_depth", e))?;
    let it = st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? as u64)))
        .map_err(|e| err("pipeline_depth", e))?;
    for x in it {
        match x.map_err(|e| err("pipeline_depth", e))? {
            (0, n) => d.ready_jobs = n,
            (1, n) => d.leased_jobs = n,
            (_, n) => d.dead_jobs += n,
        }
    }
    Ok(d)
}

pub fn has_pending_lex(c: &Connection) -> Result<bool, StoreError> {
    c.prepare_cached("SELECT EXISTS(SELECT 1 FROM memory_lex_pending LIMIT 1)")
        .and_then(|mut st| st.query_row([], |r| r.get::<_, i64>(0)))
        .map(|n| n != 0)
        .map_err(|e| err("has_pending_lex", e))
}

/// When the first job that [`has_claimable_jobs`] counts is one.
pub fn next_job_at(c: &Connection, kinds: &[JobKind]) -> Result<Option<Millis>, StoreError> {
    let kinds_sql = kinds.iter().map(|k| (*k as i64).to_string()).collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT min(CASE state WHEN 0 THEN next_attempt_at ELSE max(next_attempt_at, lease_expires_at) END)
         FROM pipeline_jobs WHERE state IN (0,1) AND kind IN ({kinds_sql})"
    );
    c.prepare_cached(&sql)
        .and_then(|mut st| st.query_row([], |r| r.get(0)))
        .map_err(|e| err("next_job_at", e))
}

pub fn has_claimable_jobs(c: &Connection, kinds: &[JobKind], now: Millis) -> Result<bool, StoreError> {
    if kinds.is_empty() {
        return Ok(false);
    }
    let kinds_sql = kinds.iter().map(|k| (*k as i64).to_string()).collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT EXISTS(SELECT 1 FROM pipeline_jobs
         WHERE state IN (0,1) AND kind IN ({kinds_sql}) AND next_attempt_at <= ?1
           AND (state = 0 OR lease_expires_at <= ?1) LIMIT 1)"
    );
    c.prepare_cached(&sql)
        .and_then(|mut st| st.query_row([now], |r| r.get::<_, i64>(0)))
        .map(|n| n != 0)
        .map_err(|e| err("has_claimable_jobs", e))
}
