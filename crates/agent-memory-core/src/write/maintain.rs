//! `maintain <job> [--agent <id>|--all]` (interfaces §8.18, ingestion §12), the hourly purge and
//! the graceful shutdown of the stores.
//!
//! Jobs: `check` (integrity), `reindex` (rebuild the derived indexes; the result equals a fresh
//! build), `vacuum`, `purge` (the hourly purge on demand), `backup` (a consistent copy under the
//! backup directory), `requeue` (dead jobs run again), `checkpoint`, and `relearn` with `relearn-undo`
//! ([`super::relearn`]; these two count without changing anything in a dry run). The admin runs them;
//! each agent's report is one line.

use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::Instant;

use agent_memory_proto::v1::{MaintainInput, MaintainOutput};

use crate::dispatch::{decode_input, Ctx, Output};
use crate::engine::{Engine, QueryVectors};
use crate::error::ApiError;
use crate::runtime::lanes::Priority;
use crate::runtime::query_pool::SWEEP_INTERVAL;
use crate::runtime::scheduler::Scheduler;
use crate::storage::*;

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;

/// The jobs `maintain` runs.
pub const JOBS: &[&str] = &[
    "check",
    "reindex",
    "vacuum",
    "purge",
    "backup",
    "requeue",
    "checkpoint",
    "relearn",
    "relearn-undo",
];

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: MaintainInput = decode_input(input)?;
    if !JOBS.contains(&input.job.as_str()) {
        return Err(ApiError::invalid("job", format!("a job is one of: {}", JOBS.join(", "))));
    }
    let agents: Vec<AgentId> = match (&input.agent_id, input.all) {
        (Some(_), true) => return Err(ApiError::invalid("all", "give an agent or all, not both")),
        (Some(a), false) => vec![a.clone()],
        (None, true) => all_agents(ctx.engine)?,
        (None, false) => return Err(ApiError::invalid("agent_id", "name an agent with --agent-id or use --all")),
    };
    let mut report = String::new();
    for a in &agents {
        let line = match run_job(ctx.engine, &input.job, a, ctx.now, ctx.meta.dry_run) {
            Ok(s) => s,
            Err(e) if agents.len() == 1 => return Err(e),
            Err(e) => format!("error {}", e.message),
        };
        report.push_str(&format!("{a}: {line}\n"));
    }
    let mut o = Output::new(&MaintainOutput { report: report.clone() });
    o.text = Some(report);
    Ok(o)
}

/// Every active agent, by id.
pub fn all_agents(engine: &Engine) -> Result<Vec<AgentId>, ApiError> {
    let reg = engine.stores.backend().registry();
    let mut out = Vec::new();
    let mut after: Option<AgentId> = None;
    loop {
        let page = reg.stores(after.as_ref(), 200)?;
        let Some(last) = page.last().map(|r| r.agent.clone()) else { break };
        out.extend(page.into_iter().filter(|r| r.state == AgentState::Active).map(|r| r.agent));
        after = Some(last);
    }
    Ok(out)
}

fn store_of(engine: &Engine, agent: &AgentId) -> Result<Arc<dyn Store>, ApiError> {
    Ok(engine
        .stores
        .active(agent)?
        .ok_or_else(|| ApiError::not_found("no such agent").field("agent_id"))?
        .1)
}

fn run_job(engine: &Engine, job: &str, agent: &AgentId, now: Millis, dry_run: bool) -> Result<String, ApiError> {
    let store = store_of(engine, agent)?;
    Ok(match job {
        "check" => {
            let r = store.check()?;
            if r.ok {
                "ok".to_string()
            } else {
                format!(
                    "{} problems: {}",
                    r.problems.len(),
                    r.problems.iter().take(5).cloned().collect::<Vec<_>>().join("; ")
                )
            }
        }
        "reindex" => {
            let (r, _) = engine
                .lanes
                .submit(agent, store, Priority::Maintenance, |txn| Ok(txn.rebuild_derived()?))?;
            engine.codes.forget(agent);
            format!("ok {} memories, {} details, {} messages", r.memories, r.details, r.episode_messages)
        }
        "vacuum" => {
            store.vacuum()?;
            "ok".into()
        }
        "checkpoint" => {
            store.checkpoint()?;
            "ok".into()
        }
        "purge" => {
            let r = purge_agent(engine, agent, now)?;
            format!(
                "ok keys {} events {} dead jobs {} exposures {} mentions {}",
                r.idempotency_keys, r.events, r.dead_jobs, r.exposures, r.mentions_expired
            )
        }
        "backup" => {
            let dir = engine
                .cfg
                .backup_dir
                .clone()
                .ok_or_else(|| ApiError::unsupported("this engine has no backup directory"))?;
            std::fs::create_dir_all(&dir)
                .map_err(|_| ApiError::new(agent_memory_proto::v1::ErrorCode::Storage, "the backup directory cannot be created"))?;
            let safe: String = agent
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let dest: PathBuf = dir.join(format!("{safe}-{now}.db"));
            store.backup_into(&dest)?;
            format!("ok {}", dest.display())
        }
        "requeue" => {
            let (n, _) = engine
                .lanes
                .submit(agent, store, Priority::Maintenance, move |txn| Ok(txn.requeue_dead(now)?))?;
            format!("ok {n} jobs")
        }
        "relearn" => super::relearn::run(engine, agent, store, now, dry_run)?,
        "relearn-undo" => super::relearn::undo(engine, agent, store, dry_run)?,
        _ => return Err(ApiError::invalid("job", "unknown job")),
    })
}

/// The hourly purge of one agent's store (ingestion §12).
pub fn purge_agent(engine: &Engine, agent: &AgentId, now: Millis) -> Result<PurgeReport, ApiError> {
    let store = store_of(engine, agent)?;
    let policy = PurgePolicy::at(now);
    Ok(engine
        .lanes
        .submit(agent, store, Priority::Maintenance, move |txn| {
            let report = txn.purge_expired(&policy)?;
            crate::write::trajectory::abort_idle(txn, now)?;
            Ok(report)
        })?
        .0)
}

/// Purges every agent used within `recent_ms` (all when `None`); returns how many stores were purged.
pub fn purge_all(engine: &Engine, recent_ms: Option<i64>) -> usize {
    let now = engine.now();
    let reg = engine.stores.backend().registry();
    let mut n = 0;
    let mut after: Option<AgentId> = None;
    while let Ok(page) = reg.stores(after.as_ref(), 200) {
        let Some(last) = page.last().map(|r| r.agent.clone()) else { break };
        for r in page.iter().filter(|r| r.state == AgentState::Active) {
            let recent = recent_ms.is_none_or(|w| r.last_used_at.unwrap_or(r.created_at) >= now - w);
            if recent && purge_agent(engine, &r.agent, now).is_ok() {
                n += 1;
            }
        }
        after = Some(last);
    }
    n
}

/// Registers the periodic maintenance on the engine's scheduler: the purge every hour for stores
/// used in the last 25 hours, and for every store once a day (stores that stay closed get their
/// pass without being kept open).
pub fn start_maintenance(engine: &Arc<Engine>) {
    let weak: Weak<Engine> = Arc::downgrade(engine);
    let w = weak.clone();
    engine.scheduler().every(
        "purge-hourly",
        HOUR_MS,
        HOUR_MS,
        Box::new(move |_| {
            if let Some(e) = w.upgrade() {
                purge_all(&e, Some(25 * HOUR_MS));
            }
            Ok(())
        }),
    );
    start_query_cache_maintenance(engine.scheduler(), &engine.query_vectors);
    // The side effects of reads are written about once a second, below everything else.
    let w2 = weak.clone();
    engine.scheduler().every(
        "side-effects",
        1_000,
        1_000,
        Box::new(move |_| {
            if let Some(e) = w2.upgrade() {
                crate::runtime::side_effects::apply_all(&e);
            }
            Ok(())
        }),
    );
    // The sleep cycle (ingestion §12): the decay sweep and the appraisal backfill, every 30
    // minutes for stores used in the last day and once a day for every store.
    let (w3, w4) = (weak.clone(), weak.clone());
    engine.scheduler().every(
        "sleep-cycle",
        30 * 60_000,
        60_000,
        Box::new(move |_| {
            if let Some(e) = w3.upgrade() {
                crate::pipeline::decay::sleep_all(&e, Some(DAY_MS));
            }
            Ok(())
        }),
    );
    engine.scheduler().every(
        "sleep-cycle-daily",
        DAY_MS,
        DAY_MS,
        Box::new(move |_| {
            if let Some(e) = w4.upgrade() {
                crate::pipeline::decay::sleep_all(&e, None);
            }
            Ok(())
        }),
    );
    engine.scheduler().every(
        "purge-daily",
        DAY_MS,
        DAY_MS,
        Box::new(move |_| {
            if let Some(e) = weak.upgrade() {
                purge_all(&e, None);
            }
            Ok(())
        }),
    );
}

pub(crate) fn start_query_cache_maintenance(scheduler: &Scheduler, cache: &QueryVectors) {
    let cache = Arc::downgrade(cache);
    let sweep_ms = SWEEP_INTERVAL.as_millis() as i64;
    scheduler.every(
        "query-cache-expiry",
        sweep_ms,
        sweep_ms,
        Box::new(move |_| {
            if let Some(cache) = cache.upgrade() {
                if let Ok(mut cache) = cache.lock() {
                    cache.sweep(Instant::now());
                }
            }
            Ok(())
        }),
    );
}

/// What a graceful shutdown did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShutdownReport {
    pub leases_released: u64,
    pub stores_closed: usize,
}

/// Graceful shutdown of the stores (server and CLI §6.3), after the pipeline workers stopped:
/// the leases that this process still holds are released, then every open store is
/// closed, which checkpoints its WAL (`TRUNCATE`).
pub fn shutdown(engine: &Engine) -> ShutdownReport {
    let agents = &engine.stores.open_agents();
    let mut r = ShutdownReport::default();
    for a in agents {
        let leased = engine
            .stores
            .active(a)
            .ok()
            .flatten()
            .and_then(|(_, s)| s.read().ok().and_then(|t| t.pipeline_depth().ok()))
            .is_some_and(|d| d.leased_jobs > 0);
        if leased {
            r.leases_released += crate::runtime::workers::release_all_leases(engine, a).unwrap_or(0);
        }
    }
    for a in agents {
        engine.codes.forget(a);
    }
    // Every open store, whoever opened it: each is checkpointed `TRUNCATE` as it closes.
    r.stores_closed = engine.stores.close_all();
    r
}
