//! Subconscious episode distillation (`Capture` episodes → `ports::MemoryCurator`).
//!
//! Claims queued `JobKind::Extract` jobs whose targets are episodes (`e:<rid>`), reads only
//! eligible non-injected, privacy-allowed conversation messages from a short read-only snapshot,
//! invokes the configured [`MemoryCurator`] **outside** any write transaction (storage §5 rule 4),
//! and commits all validated curator actions (`Add`, `Supersede`, `FlagConflict`, `UpsertProcedure`,
//! `UpdateRelationship`, `ProposeIdentity`) atomically alongside completing the `Extract` job.

use std::collections::BTreeSet;

use crate::engine::Engine;
use crate::error::ApiError;
use crate::pipeline::jobs;
use crate::read::curator_context;
use crate::read::privacy::Privacy;
use crate::redact::redact;
use crate::runtime::lanes::Priority;
use crate::sanitize::sanitize;
use crate::storage::*;
use crate::write::reconcile::{self, Author};

const WORKER_ID: &str = "curator-distill";
const LEASE_MS: i64 = 120_000;
const MAX_TRANSCRIPT_CHARS: usize = 4_096;
const MAX_EXISTING_CONTEXT: usize = 24;

fn parse_episode_target(target: &str) -> Option<EpisodeRid> {
    target.strip_prefix("e:")?.parse().ok().map(EpisodeRid)
}

/// A turn the curator read: its number and its words.
type Turn = (u32, BTreeSet<String>);

/// What the curator reads, and the turns it holds.
fn format_transcript(messages: &[EpisodeMessage]) -> (String, Vec<Turn>) {
    let mut out = String::new();
    let mut turns = vec![];
    for m in messages {
        if m.injected || m.role == "tool" || m.source == crate::model::enums::Trust::External {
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
        turns.push((m.seq, words(text)));
        if out.chars().count() >= MAX_TRANSCRIPT_CHARS {
            break;
        }
    }
    if out.chars().count() > MAX_TRANSCRIPT_CHARS {
        out = out.chars().take(MAX_TRANSCRIPT_CHARS).collect();
    }
    (out, turns)
}

fn words(text: &str) -> BTreeSet<String> {
    crate::text::fts::terms(text).into_iter().collect()
}

/// The turns a learned memory rests on: those that share the most words with it, if that is at
/// least half of its words. Citing every turn instead would tie the memory to people it says
/// nothing about, and forgetting one of them would hide it.
fn sources(memory: &str, turns: &[Turn]) -> Vec<u32> {
    let said = words(memory);
    let shared = |t: &Turn| t.1.intersection(&said).count();
    let most = turns.iter().map(shared).max().unwrap_or(0);
    if most == 0 || most * 2 < said.len() {
        return vec![];
    }
    turns.iter().filter(|t| shared(t) == most).map(|t| t.0).collect()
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

        // 1. Read episode messages from a short read snapshot (dropped before any CPU ML).
        let read = {
            let txn = store.read()?;
            match txn.episode(ep_rid)? {
                None => None,
                Some((ep, mut msgs)) => {
                    let privacy = Privacy::load(&*txn)?;
                    msgs.retain(|m| !m.injected);
                    let hidden = privacy.hidden_episode_messages(&*txn, ep_rid, &msgs)?;
                    msgs.retain(|m| !hidden.contains(&m.seq));
                    let (transcript, turns) = format_transcript(&msgs);
                    (!transcript.is_empty()).then_some((transcript, turns, ep.session, privacy))
                }
            }
        };

        let Some((transcript, turns, session, privacy)) = read else {
            let l = lease.clone();
            engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
                Ok(txn.finish(l.job, &l.token, &JobOutcome::Done)?)
            })?;
            continue;
        };

        // 2. Gather relevant existing memories via hybrid retrieval (vector + entity + IDF-FTS + recency),
        //    then run System-2 Curator off-transaction on CPU.
        let existing = curator_context::gather(engine, agent, store.as_ref(), now, &transcript, MAX_EXISTING_CONTEXT)?;
        let distill_started = std::time::Instant::now();
        let outcome = curator.reconcile(&transcript, &existing);

        // 3. Apply validated actions + finish lease in one short ACID transaction.
        let ids = engine.ids().clone();
        let finish_now = engine.now();
        let (applied, _) = engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
            let mut stats: Option<(u64, u64, u64)> = None;
            // Somebody was forgotten while the curator read: what it learned may name them.
            if !privacy.is_current(txn)? {
                let fail = jobs::failure(&lease, finish_now, "a forget request arrived while the curator read the episode");
                txn.finish(lease.job, &lease.token, &fail)?;
                return Ok(stats);
            }
            match outcome {
                Ok(ref actions) if !actions.is_empty() => {
                    let sp = txn.savepoint()?;
                    let by = Author {
                        name: "curator:episode",
                        session: session.as_deref(),
                    };
                    let learned =
                        reconcile::apply_observation_actions(txn, &transcript, actions, &ids, finish_now, by).and_then(|report| {
                            for m in txn.memories(&report.created)? {
                                let cited = sources(&m.text, &turns);
                                if !cited.is_empty() {
                                    txn.put_evidence(m.rid, ep_rid, &cited)?;
                                }
                            }
                            Ok(report)
                        });
                    match learned {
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
