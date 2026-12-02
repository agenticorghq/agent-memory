//! The live pipeline (ingestion §3.2, §6): stage jobs in the store's queue, each applied through
//! the agent's writer lane at pipeline priority. E0's stage processors are stubs that advance the
//! stage (and record its event) so the read paths can rely on `stage`; E1 fills them in.

pub mod appraise;
pub mod consolidate;
pub mod control;
pub mod encode;
pub mod jobs;
pub mod link;

use std::collections::HashSet;
use std::sync::Mutex;

#[cfg(feature = "testkit")]
pub use control::PipelineControl;
pub use control::{DrainError, DrainReport};

use crate::engine::Engine;
use crate::error::ApiError;
use crate::runtime::lanes::Priority;
use crate::storage::{AgentId, JobKind, JobOutcome};

/// Jobs claimed per lane operation.
pub const CLAIM_BATCH: u32 = 32;
/// In-process lease (ingestion §5).
pub const LEASE_MS: i64 = 60_000;
/// The worker id of the in-process pipeline.
pub const WORKER: &str = "engine";

/// Paused agents (or all): the testkit's `pause` holds every stage job after intake.
#[derive(Debug, Default)]
pub struct PipelineState {
    paused: Mutex<(bool, HashSet<AgentId>)>,
}

impl PipelineState {
    pub fn is_paused(&self, agent: &AgentId) -> bool {
        self.paused.lock().map(|p| p.0 || p.1.contains(agent)).unwrap_or(false)
    }

    pub fn set(&self, agent: Option<&AgentId>, paused: bool) {
        if let Ok(mut p) = self.paused.lock() {
            match (agent, paused) {
                (None, true) => p.0 = true,
                (None, false) => {
                    p.0 = false;
                    p.1.clear();
                }
                (Some(a), true) => {
                    p.1.insert(a.clone());
                }
                (Some(a), false) => {
                    p.1.remove(a);
                }
            }
        }
    }
}

/// Runs an agent's ready stage jobs until none is left; returns how many ran. A paused agent runs
/// nothing unless `drain` (the explicit barrier) asks.
pub fn run_pending(engine: &Engine, agent: &AgentId, drain: bool) -> Result<u64, ApiError> {
    if !drain && engine.pipeline.is_paused(agent) {
        return Ok(0);
    }
    let Some((_, store)) = engine.stores.active(agent)? else {
        return Ok(0);
    };
    let mut total = 0;
    loop {
        let now = engine.now();
        let (ran, _) = engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
            let leases = txn.claim(WORKER, &jobs::STAGE_KINDS, now, LEASE_MS, CLAIM_BATCH)?;
            let n = leases.len() as u64;
            for lease in leases {
                let result = match lease.kind {
                    JobKind::Encode => encode::run(txn, &lease, now),
                    JobKind::Appraise => appraise::run(txn, &lease, now),
                    JobKind::Link => link::run(txn, &lease, now),
                    JobKind::Consolidate => consolidate::run(txn, &lease, now),
                };
                let outcome = match result {
                    Ok(()) => JobOutcome::Done,
                    Err(e) => jobs::failure(&lease, now, &e.message),
                };
                txn.finish(lease.job, &lease.token, &outcome)?;
            }
            Ok(n)
        })?;
        if ran == 0 {
            return Ok(total);
        }
        total += ran;
    }
}
