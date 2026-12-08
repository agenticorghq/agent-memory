//! Lease release (P1a A2, ingestion §5): jobs a stopped worker held go back to ready.

use agent_memory_core::storage::*;
use rusqlite::{params, Connection};

use crate::rows::err;

/// Returns every job leased by `worker` to the ready state. A job whose `(kind, target)` already
/// has a ready job behind it is dropped (the newer one covers the target, `jobs_once`).
pub fn release_leases(c: &Connection, worker: &str) -> Result<u64, StoreError> {
    // A job dropped for its ready twin takes its payload with it (the claim's extraction mapping).
    c.execute(
        "DELETE FROM store_meta WHERE key IN (SELECT 'job_payload:' || rid FROM pipeline_jobs WHERE state = 1 AND lease_owner = ?1
           AND EXISTS (SELECT 1 FROM pipeline_jobs r WHERE r.state = 0 AND r.kind = pipeline_jobs.kind AND r.target = pipeline_jobs.target))",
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
