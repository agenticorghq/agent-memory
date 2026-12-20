//! Subconscious episode distillation (`Capture` episodes → `ports::MemoryCurator`).
//!
//! Claims queued `JobKind::Extract` jobs whose targets are episodes (`e:<rid>`), reads only
//! eligible non-injected, privacy-allowed conversation messages from a short read-only snapshot,
//! invokes the configured [`MemoryCurator`] **outside** any write transaction (storage §5 rule 4),
//! and commits all validated curator actions (`Add`, `Supersede`, `FlagConflict`, `UpsertProcedure`,
//! `UpdateRelationship`, `ProposeIdentity`) atomically alongside completing the `Extract` job.

use crate::engine::Engine;
use crate::error::ApiError;
use crate::pipeline::jobs;
use crate::ports::ExistingMemoryView;
use crate::read::privacy::Privacy;
use crate::redact::redact;
use crate::runtime::lanes::Priority;
use crate::sanitize::sanitize;
use crate::storage::*;
use crate::write::reconcile;

const WORKER_ID: &str = "curator-distill";
const LEASE_MS: i64 = 120_000;
const MAX_TRANSCRIPT_CHARS: usize = 4_096;
const MAX_EXISTING_CONTEXT: usize = 24;

fn parse_episode_target(target: &str) -> Option<EpisodeRid> {
    target.strip_prefix("e:")?.parse().ok().map(EpisodeRid)
}

fn format_transcript(messages: &[EpisodeMessage]) -> String {
    let mut out = String::new();
    for m in messages {
        if m.injected || m.role == "tool" {
            continue;
        }
        let clean = sanitize(&redact(&m.text).text);
        let text = clean.trim();
        if text.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        let speaker = m
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(m.role.as_str());
        out.push('[');
        out.push_str(speaker);
        out.push_str("] ");
        out.push_str(text);
        if out.chars().count() >= MAX_TRANSCRIPT_CHARS {
            break;
        }
    }
    if out.chars().count() > MAX_TRANSCRIPT_CHARS {
        out.chars().take(MAX_TRANSCRIPT_CHARS).collect()
    } else {
        out
    }
}

/// Distills up to `max_jobs` queued episode `Extract` jobs for one agent.
/// Returns the number of jobs processed.
pub fn run_round(engine: &Engine, agent: &AgentId, max_jobs: usize) -> Result<u64, ApiError> {
    let Some(curator) = engine.curator().filter(|c| c.ready()) else {
        return Ok(0);
    };
    let Some((_, store)) = engine.stores.active(agent)? else {
        return Ok(0);
    };
    let now = engine.now();
    if !store.read()?.has_claimable_jobs(&[JobKind::Extract], now)? {
        return Ok(0);
    }
    let limit = max_jobs.clamp(1, 8) as u32;
    let (leases, _) = engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
        Ok(txn.claim(WORKER_ID, &[JobKind::Extract], now, LEASE_MS, limit)?)
    })?;
    if leases.is_empty() {
        return Ok(0);
    }

    let mut processed = 0u64;
    for lease in leases {
        processed += 1;
        let Some(ep_rid) = parse_episode_target(&lease.target) else {
            let l = lease.clone();
            engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
                Ok(txn.finish(l.job, &l.token, &JobOutcome::Done)?)
            })?;
            continue;
        };

        // 1. Read episode messages + active context from a short read snapshot (dropped before CPU ML).
        let prepared: Option<(String, Vec<ExistingMemoryView>)> = {
            let txn = store.read()?;
            match txn.episode(ep_rid)? {
                None => None,
                Some((_ep, mut msgs)) => {
                    let privacy = Privacy::load(&*txn)?;
                    msgs.retain(|m| !m.injected);
                    let hidden = privacy.hidden_episode_messages(&*txn, ep_rid, &msgs)?;
                    msgs.retain(|m| !hidden.contains(&m.seq));
                    let transcript = format_transcript(&msgs);
                    if transcript.is_empty() {
                        None
                    } else {
                        let mut q = MemoryQuery::new(MemoryFilter::current(now));
                        q.limit = MAX_EXISTING_CONTEXT as u32;
                        let existing = txn
                            .query(&q)?
                            .items
                            .into_iter()
                            .filter(|m| !m.is_rule())
                            .map(|m| {
                                let kind = m.kind();
                                ExistingMemoryView {
                                    r#ref: m.r#ref,
                                    kind,
                                    text: m.text,
                                    valid_from_ms: m.valid_from,
                                }
                            })
                            .collect();
                        Some((transcript, existing))
                    }
                }
            }
        };

        let Some((transcript, existing)) = prepared else {
            let l = lease.clone();
            engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
                Ok(txn.finish(l.job, &l.token, &JobOutcome::Done)?)
            })?;
            continue;
        };

        // 2. Run System-2 Curator off-transaction on CPU.
        let distill_started = std::time::Instant::now();
        let outcome = curator.reconcile(&transcript, &existing);

        // 3. Apply validated actions + finish lease in one short ACID transaction.
        let ids = engine.ids().clone();
        let finish_now = engine.now();
        let (applied, _) = engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
            let mut stats: Option<(u64, u64, u64)> = None;
            match outcome {
                Ok(ref actions) if !actions.is_empty() => {
                    let sp = txn.savepoint()?;
                    match reconcile::apply_observation_actions(txn, &transcript, actions, &ids, finish_now, "curator:episode") {
                        Ok(report) => {
                            txn.finish(lease.job, &lease.token, &JobOutcome::Done)?;
                            let lessons = u64::from(report.added + report.procedures_upserted);
                            stats = Some((lessons, u64::from(report.conflicts_flagged), u64::from(report.superseded)));
                        }
                        Err(e) => {
                            txn.rollback_to(sp)?;
                            let fail = jobs::failure(&lease, finish_now, &e.message);
                            txn.finish(lease.job, &lease.token, &fail)?;
                        }
                    }
                }
                Ok(_) => {
                    txn.finish(lease.job, &lease.token, &JobOutcome::Done)?;
                    stats = Some((0, 0, 0));
                }
                Err(ref err) => {
                    let fail = jobs::failure(&lease, finish_now, err);
                    txn.finish(lease.job, &lease.token, &fail)?;
                }
            }
            Ok(stats)
        })?;
        if let Some((lessons, conflicts, superseded)) = applied {
            let ms = distill_started.elapsed().as_secs_f64() * 1e3;
            engine.telemetry().record_distill(agent, lessons, conflicts, superseded, ms);
        }
    }
    Ok(processed)
}

/// Runs one round across every active agent; returns `(agent_id, jobs_processed)` for agents
/// where at least one episode was distilled so callers can wake the stage pipeline.
pub fn run_all_agents(engine: &Engine, max_per_agent: usize) -> Result<Vec<(AgentId, u64)>, ApiError> {
    if engine.curator().filter(|c| c.ready()).is_none() {
        return Ok(Vec::new());
    }
    let mut done = Vec::new();
    for agent in crate::pipeline::control::all_agents(engine)? {
        let n = run_round(engine, &agent, max_per_agent)?;
        if n > 0 {
            done.push((agent, n));
        }
    }
    Ok(done)
}

/// Drains all claimable episode distillation jobs for one agent (for tests & explicit flushes).
pub fn distill_pending(engine: &Engine, agent: &AgentId) -> Result<u64, ApiError> {
    let mut total = 0u64;
    for _ in 0..64 {
        let n = run_round(engine, agent, 4)?;
        if n == 0 {
            break;
        }
        total += n;
    }
    Ok(total)
}
