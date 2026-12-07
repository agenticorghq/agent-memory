//! The live pipeline (ingestion §3.2, §6): stage jobs in the store's queue, each applied through
//! the agent's writer lane at pipeline priority.
//!
//! One round: claim a batch of ready jobs (one lane transaction); outside any transaction, read
//! the encode targets from a snapshot and embed them (rule 4 of storage §5: no embedder while a
//! write transaction is open); then apply every job of the batch in one lane transaction, a
//! savepoint per job, encode results checked against the `row_version` they were computed on.
//! Appraise is a stub (P1b) that advances the stage; link and consolidate compute inside the
//! applying transaction.

pub mod appraise;
pub mod consolidate;
pub mod control;
pub mod encode;
pub mod jobs;
pub mod link;

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

#[cfg(feature = "testkit")]
pub use control::PipelineControl;
pub use control::{DrainError, DrainReport};

use crate::engine::Engine;
use crate::error::ApiError;
use crate::ports::{EmbedderState, IdSource};
use crate::runtime::lanes::Priority;
use crate::storage::{AgentId, JobKind, JobOutcome, Lease, Millis};

/// Jobs claimed per round.
pub const CLAIM_BATCH: u32 = 32;
/// In-process lease (ingestion §5).
pub const LEASE_MS: i64 = 60_000;
/// The worker id of the in-process pipeline.
pub const WORKER: &str = "engine";

/// What a stage processor needs besides its transaction.
pub struct StageCtx {
    pub now: Millis,
    pub ids: Arc<dyn IdSource>,
    /// Cardinality-one supersession also applies to extracted memories (I3, `EngineConfig`).
    pub supersede_extracted: bool,
}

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

/// The job kinds a round claims: the four stages, and `reembed` while the embedder is ready.
fn claimable(engine: &Engine) -> Vec<JobKind> {
    let mut kinds = jobs::STAGE_KINDS.to_vec();
    if engine.embedder.as_ref().is_some_and(|e| e.state() == EmbedderState::Ready) {
        kinds.push(JobKind::Reembed);
    }
    kinds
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
        let kinds = claimable(engine);
        let (leases, _) = engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
            Ok(txn.claim(WORKER, &kinds, now, LEASE_MS, CLAIM_BATCH)?)
        })?;
        if leases.is_empty() {
            return Ok(total);
        }
        total += leases.len() as u64;
        let plans = encode::plan(engine, store.as_ref(), &leases)?;
        let ctx = StageCtx {
            now,
            ids: engine.ids.clone(),
            supersede_extracted: engine.cfg.supersede_extracted,
        };
        let space = encode::space_spec(engine);
        let (added, _) = engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
            let mut added = Vec::new();
            for lease in leases {
                let sp = txn.savepoint()?;
                let result = match lease.kind {
                    JobKind::Encode | JobKind::Reembed => {
                        encode::apply(txn, &lease, plans.get(&lease.job), space.as_ref(), &ctx).map(|v| added.extend(v))
                    }
                    JobKind::Appraise => appraise::run(txn, &lease, now),
                    JobKind::Link => link::run(txn, &lease, &ctx),
                    JobKind::Consolidate => consolidate::run(txn, &lease, now),
                    // Never claimed here: extraction belongs to workers (ingestion §7).
                    JobKind::Extract => Ok(()),
                };
                finish(txn, &lease, sp, result, now)?;
            }
            Ok(added)
        })?;
        engine.codes.added(agent, &added);
    }
}

/// Records a job's outcome: a failure rolls the job's writes back first.
fn finish(
    txn: &mut dyn crate::storage::WriteTxn,
    lease: &Lease,
    sp: crate::storage::Savepoint,
    result: Result<(), ApiError>,
    now: Millis,
) -> Result<(), ApiError> {
    let outcome = match result {
        Ok(()) => JobOutcome::Done,
        Err(e) => {
            txn.rollback_to(sp)?;
            jobs::failure(lease, now, &e.message)
        }
    };
    txn.finish(lease.job, &lease.token, &outcome)?;
    Ok(())
}
