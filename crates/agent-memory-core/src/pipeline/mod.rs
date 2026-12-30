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
pub mod decay;
pub mod distill;
pub mod due;
pub mod encode;
pub mod jobs;
pub mod link;
pub(crate) mod listen;
pub(crate) mod neighbors;
mod partial;
pub mod rem;
pub mod replay;
mod restate;
mod spaces;
mod word_order;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

#[cfg(feature = "testkit")]
pub use control::PipelineControl;
pub use control::{DrainError, DrainReport};

use crate::engine::Engine;
use crate::error::ApiError;
use crate::ports::{EmbedderState, IdSource};
use crate::runtime::lanes::Priority;
use crate::storage::{AgentId, JobKind, JobOutcome, Lease, Millis, SpaceId};

/// Jobs claimed per round.
pub const CLAIM_BATCH: u32 = 32;
/// `consolidate` jobs claimed per round once no other job is ready: each runs models, and a new write waits
/// for the round in flight.
const CONSOLIDATE_BATCH: u32 = 4;
/// The stages a memory passes before it is found by its meaning and its subjects.
pub(crate) const INDEX_KINDS: [JobKind; 3] = [JobKind::Encode, JobKind::Appraise, JobKind::Link];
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
    /// How far [`spaces`] has copied each space of an agent.
    copied: Mutex<HashMap<AgentId, HashMap<SpaceId, u64>>>,
}

impl PipelineState {
    pub fn is_paused(&self, agent: &AgentId) -> bool {
        self.paused.lock().map(|p| p.0 || p.1.contains(agent)).unwrap_or(false)
    }

    fn copied(&self, agent: &AgentId) -> HashMap<SpaceId, u64> {
        let all = self.copied.lock().unwrap_or_else(|e| e.into_inner());
        all.get(agent).cloned().unwrap_or_default()
    }

    /// Notes the last vector copied of a space, or that all is done.
    fn set_copied(&self, agent: &AgentId, step: Option<(SpaceId, u64)>) {
        let mut all = self.copied.lock().unwrap_or_else(|e| e.into_inner());
        match step {
            Some((space, last)) => {
                all.entry(agent.clone()).or_default().insert(space, last);
            }
            None => {
                all.remove(agent);
            }
        }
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
pub(crate) fn claimable(engine: &Engine) -> Vec<JobKind> {
    let mut kinds = jobs::STAGE_KINDS.to_vec();
    kinds.push(JobKind::Reappraise);
    if engine.embedder.as_ref().is_some_and(|e| e.state() == EmbedderState::Ready) {
        kinds.push(JobKind::Reembed);
    }
    kinds
}

/// Queued memories indexed lexically per round at most (P2 C7a), small enough for one short lane
/// operation (about 5 ms on the shared VM).
pub const LEX_BATCH: u32 = 256;

/// Runs an agent's ready stage jobs until none is left; returns how many ran. A paused agent runs
/// nothing unless `drain` (the explicit barrier) asks.
pub fn run_pending(engine: &Engine, agent: &AgentId, drain: bool) -> Result<u64, ApiError> {
    let mut total = 0;
    loop {
        let n = run_round(engine, agent, drain)?;
        if n == 0 {
            return Ok(total);
        }
        total += n;
    }
}

/// One round for an agent: indexes up to [`LEX_BATCH`] queued memories, then claims up to
/// [`CLAIM_BATCH`] ready jobs and applies them. While another job is ready, a round takes only one
/// `consolidate` job beside them: a run of writes is findable before most of it is compared, and writes that
/// never stop cannot keep outdated memories open. Returns how many jobs were claimed plus memories
/// indexed (0: nothing was ready). The worker pool calls this once per turn of an
/// agent, so a busy agent yields to the others between rounds (ingestion §3.5).
///
/// The applying lane operation is sliced (storage §7.3): while foreground writes wait, it commits
/// in 5 ms slices.
pub fn run_round(engine: &Engine, agent: &AgentId, drain: bool) -> Result<u64, ApiError> {
    round(engine, agent, if drain { Round::Drain } else { Round::Inline })
}

enum Round {
    Inline,
    Drain,
    Worker,
}

/// Inline engine calls and explicit drain barriers must never pay for passive I/O.
pub(crate) fn worker_round(engine: &Engine, agent: &AgentId) -> Result<u64, ApiError> {
    round(engine, agent, Round::Worker)
}

fn round(engine: &Engine, agent: &AgentId, mode: Round) -> Result<u64, ApiError> {
    let Some((_, store)) = engine.stores.active(agent)? else {
        return Ok(0);
    };
    if matches!(mode, Round::Worker) {
        store.background_checkpoint();
    }
    // P2 C7a: the memories queued since the last round enter the lexical index in small batches
    // (one short lane operation each), paused or not: indexing is not a stage.
    // Pre-check on a reader snapshot so empty wakeups (e.g. after Capture) open zero write txns.
    let indexed = if store.read()?.has_pending_lex()? {
        engine
            .lanes
            .submit(agent, store.clone(), Priority::Pipeline, move |txn| {
                Ok(txn.index_pending(LEX_BATCH)?)
            })?
            .0
    } else {
        0
    };
    if !matches!(mode, Round::Drain) && engine.pipeline.is_paused(agent) {
        return Ok(indexed);
    }
    let now = engine.now();
    // Forgetting a person runs one step per round, apart from the stages (P1b B7).
    let forgot = crate::forget_person::run_round(engine, agent)?;
    let moved = match mode {
        Round::Inline => 0,
        Round::Drain | Round::Worker => spaces::run_round(engine, agent, &store)?,
    };
    let kinds = claimable(engine);
    let leases = if store.read()?.has_claimable_jobs(&kinds, now)? {
        engine
            .lanes
            .submit(agent, store.clone(), Priority::Pipeline, move |txn| {
                let first: Vec<JobKind> = kinds.iter().copied().filter(|k| *k != JobKind::Consolidate).collect();
                let mut leases = txn.claim(WORKER, &first, now, LEASE_MS, CLAIM_BATCH)?;
                let turns = if leases.is_empty() { CONSOLIDATE_BATCH } else { 1 };
                leases.extend(txn.claim(WORKER, &[JobKind::Consolidate], now, LEASE_MS, turns)?);
                Ok(leases)
            })?
            .0
    } else {
        Vec::new()
    };
    if leases.is_empty() {
        return Ok(forgot + moved + indexed);
    }
    let claimed = leases.len() as u64 + forgot + moved + indexed;
    let plans = encode::plan(engine, store.as_ref(), &leases)?;
    let cons_plans = consolidate::plan(engine, store.as_ref(), &leases)?;
    let ctx = StageCtx {
        now,
        ids: engine.ids.clone(),
        supersede_extracted: engine.cfg.supersede_extracted,
    };
    let space = encode::space_spec(engine);
    let added = Arc::new(Mutex::new(Vec::new()));
    let sink = added.clone();
    let curated = Arc::new(Mutex::new((0u64, 0u64)));
    let curated_sink = curated.clone();
    let applied = engine
        .lanes
        .submit_sliced(agent, store.clone(), Priority::Pipeline, leases, move |txn, lease| {
            let sp = txn.savepoint()?;
            let result = match lease.kind {
                JobKind::Encode | JobKind::Reembed => encode::apply(txn, &lease, plans.get(&lease.job), space.as_ref(), &ctx).map(|v| {
                    if let Ok(mut a) = sink.lock() {
                        a.extend(v);
                    }
                }),
                JobKind::Appraise => appraise::run(txn, &lease, &ctx),
                JobKind::Reappraise => appraise::reappraise(txn, &lease, &ctx),
                JobKind::Decay => Ok(()),
                JobKind::Link => link::run(txn, &lease, &ctx),
                JobKind::Consolidate => consolidate::apply(txn, &lease, cons_plans.get(&lease.job), &ctx).map(|(c, s)| {
                    if let Ok(mut k) = curated_sink.lock() {
                        k.0 += c;
                        k.1 += s;
                    }
                }),
                // Never claimed here: extraction belongs to workers (ingestion §7).
                JobKind::Extract | JobKind::Project | JobKind::ProjectWorkspace | JobKind::Reflect | JobKind::ForgetPerson => Ok(()),
            };
            finish(txn, &lease, sp, result, now)
        });
    // Slices committed before a failure stay: their vectors reach the resident index either way.
    let added = std::mem::take(&mut *added.lock().unwrap_or_else(|e| e.into_inner()));
    engine.codes.added(agent, &added);
    let (conflicts, supersessions) = *curated.lock().unwrap_or_else(|e| e.into_inner());
    engine.telemetry().record_curation(agent.as_str(), conflicts, supersessions);
    applied?;
    Ok(claimed)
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
            let failed = jobs::failure(lease, now, &e.message);
            if matches!(failed, JobOutcome::Failed { retry_at: None, .. }) {
                if let Some(m) = jobs::target_memory(txn, lease)? {
                    txn.append_events(&[crate::storage::NewEvent {
                        at: now,
                        kind: agent_memory_proto::v1::EventKind::StageFailed as i32,
                        subject: format!("m:{}", m.id.hyphenated()),
                        session: m.session.clone(),
                        data: vec![
                            ("ref".into(), m.r#ref.clone()),
                            ("stage".into(), format!("{:?}", lease.kind).to_ascii_lowercase()),
                            ("error".into(), format!("{:?}", e.code).to_ascii_lowercase()),
                        ],
                    }])?;
                }
            }
            failed
        }
    };
    txn.finish(lease.job, &lease.token, &outcome)?;
    Ok(())
}
