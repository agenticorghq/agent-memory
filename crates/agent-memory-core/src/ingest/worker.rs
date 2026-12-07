//! The worker protocol (interfaces §8.17, ingestion §5, §7): `extract claim`, `renew`, `submit`
//! and `fail` for `episode-extraction/1` jobs. The engine never calls a model; a worker claims a
//! job with its prompt input, renews the lease while it works, and submits the payload, which the
//! validator turns into rows (at most once, guarded by the lease) or fails the job.

use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1::{
    ExtractClaimInput, ExtractClaimOutput, ExtractFailInput, ExtractFailOutput, ExtractRenewInput, ExtractRenewOutput, ExtractSubmitInput,
    ExtractSubmitOutput, Job, Rejection,
};

use super::{apply, input, schema, validate};
use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::pipeline::jobs;
use crate::runtime::lanes::Priority;
use crate::storage::*;

/// The lease a worker gets unless it asks for another (interfaces §8.17).
pub const LEASE_MS: u32 = 300_000;
const LEASE_MIN: u32 = 5_000;
const LEASE_MAX: u32 = 3_600_000;
/// A payload that fails V1 is retried once (ingestion §10).
const INVALID_RETRIES: u32 = 1;

/// `<job rid>@<agent id>`: the job id a worker holds.
fn job_id(agent: &str, job: JobRid) -> String {
    format!("{}@{agent}", job.0)
}

fn parse_job(s: &str) -> Result<(AgentId, JobRid), ApiError> {
    let bad = || ApiError::invalid("job", "not a job id of this server");
    let (rid, agent) = s.split_once('@').ok_or_else(bad)?;
    Ok((agent.to_string(), JobRid(rid.parse().map_err(|_| bad())?)))
}

fn episode_of(target: &str) -> Option<EpisodeRid> {
    target.strip_prefix("e:")?.parse().ok().map(EpisodeRid)
}

fn store_of(ctx: &Ctx, agent: &AgentId) -> Result<std::sync::Arc<dyn Store>, ApiError> {
    Ok(ctx
        .engine
        .stores
        .active(agent)?
        .ok_or_else(|| ApiError::not_found("no such agent"))?
        .1)
}

pub fn claim(ctx: &mut Ctx, raw: &[u8]) -> Result<Output, ApiError> {
    let inp: ExtractClaimInput = decode_input(raw)?;
    if inp.worker.trim().is_empty() || inp.worker.len() > 128 {
        return Err(ApiError::invalid("worker", "a worker id of 1 to 128 bytes"));
    }
    if !inp.kinds.is_empty() && !inp.kinds.iter().any(|k| k == "episode") {
        return Ok(Output::new(&ExtractClaimOutput { jobs: vec![] }));
    }
    let max = inp.max.unwrap_or(1).clamp(1, 8);
    let lease_ms = inp.lease_ms.unwrap_or(LEASE_MS).clamp(LEASE_MIN, LEASE_MAX);
    let agents = if inp.agents.is_empty() {
        crate::pipeline::control::all_agents(ctx.engine)?
    } else {
        inp.agents.clone()
    };
    let (now, mut out) = (ctx.now, Vec::new());
    let cfg = ctx.engine.cfg.clone();
    for agent in agents {
        let left = max as usize - out.len();
        if left == 0 {
            break;
        }
        let Some((_, store)) = ctx.engine.stores.active(&agent)? else {
            continue;
        };
        let (worker, cfg) = (inp.worker.clone(), cfg.clone());
        let (claimed, _) = ctx.engine.lanes.submit(&agent, store, Priority::Pipeline, move |txn| {
            let mut claimed = Vec::new();
            for l in txn.claim(&worker, &[JobKind::Extract], now, i64::from(lease_ms), left as u32)? {
                let built = episode_of(&l.target)
                    .map(|e| input::build(txn, e, &cfg, now))
                    .transpose()?
                    .flatten();
                match built {
                    Some(b) => claimed.push((l, b)),
                    // The episode was purged meanwhile: nothing to extract.
                    None => {
                        txn.finish(l.job, &l.token, &JobOutcome::Done)?;
                    }
                }
            }
            Ok(claimed)
        })?;
        for (l, built) in claimed {
            out.push(Job {
                job: job_id(&agent, l.job),
                agent_id: agent.clone(),
                kind: "episode".into(),
                lease: l.token.clone(),
                lease_expires_at: Some(ms_timestamp(now + i64::from(lease_ms))),
                schema: schema::EPISODE_EXTRACTION_1.into(),
                input_json: built.input.to_string(),
            });
            if let Ok(mut m) = ctx.engine.extract_claims.lock() {
                m.insert((agent.clone(), l.job.0), built);
            }
        }
    }
    Ok(Output::new(&ExtractClaimOutput { jobs: out }))
}

pub fn renew(ctx: &mut Ctx, raw: &[u8]) -> Result<Output, ApiError> {
    let inp: ExtractRenewInput = decode_input(raw)?;
    let (agent, job) = parse_job(&inp.job)?;
    let store = store_of(ctx, &agent)?;
    let (now, token) = (ctx.now, inp.lease);
    let lease_ms = inp.lease_ms.unwrap_or(LEASE_MS).clamp(LEASE_MIN, LEASE_MAX);
    let (until, _) = ctx.engine.lanes.submit(&agent, store, Priority::Pipeline, move |txn| {
        txn.renew_lease(job, &token, now, i64::from(lease_ms))?
            .ok_or_else(|| ApiError::conflict("the lease was lost").field("lease"))
    })?;
    Ok(Output::new(&ExtractRenewOutput {
        lease_expires_at: Some(ms_timestamp(until)),
    }))
}

/// What a submit did inside the lane.
struct Submitted {
    out: ExtractSubmitOutput,
}

pub fn submit(ctx: &mut Ctx, raw: &[u8]) -> Result<Output, ApiError> {
    let inp: ExtractSubmitInput = decode_input(raw)?;
    let (agent, job) = parse_job(&inp.job)?;
    let extractor = inp.extractor.clone().unwrap_or_default();
    if extractor.model.is_empty() || extractor.model.len() > 128 || extractor.version.len() > 64 {
        return Err(ApiError::invalid(
            "extractor",
            "an extractor needs a model (and a version) of reasonable size",
        ));
    }
    let store = store_of(ctx, &agent)?;
    let (now, ids, cfg) = (ctx.now, ctx.engine.ids.clone(), ctx.engine.cfg.clone());
    let claimed = ctx
        .engine
        .extract_claims
        .lock()
        .ok()
        .and_then(|mut m| m.remove(&(agent.clone(), job.0)));
    let (token, payload) = (inp.lease, inp.payload_json);
    let (done, _) = ctx.engine.lanes.submit(&agent, store, Priority::Pipeline, move |txn| {
        let lease = txn
            .leased_job(job)?
            .filter(|l| l.token == token && l.kind == JobKind::Extract)
            .ok_or_else(|| ApiError::conflict("the lease was lost").field("lease"))?;
        let ep_rid = episode_of(&lease.target).ok_or_else(|| ApiError::internal("an extraction job without an episode"))?;
        let Some((ep, messages)) = txn.episode(ep_rid)? else {
            txn.finish(job, &token, &JobOutcome::Done)?;
            return Ok(Submitted {
                out: ExtractSubmitOutput {
                    rejected: vec![Rejection {
                        path: String::new(),
                        reason: "the episode no longer exists".into(),
                    }],
                    ..Default::default()
                },
            });
        };
        let built = match claimed {
            Some(b) if b.episode == ep_rid => b,
            _ => input::build(txn, ep_rid, &cfg, now)?.ok_or_else(|| ApiError::internal("episode vanished"))?,
        };
        let current: std::collections::HashMap<MemRid, Memory> = txn
            .memories(&built.current.iter().map(|c| c.1).collect::<Vec<_>>())?
            .into_iter()
            .map(|m| (m.rid, m))
            .collect();
        let vctx = validate::Ctx {
            messages: &messages,
            built: &built,
            current: &current,
            occurred_at: ep.occurred_at,
            date_events: cfg.date_events,
        };
        match validate::validate(&payload, &vctx) {
            Err(why) => {
                // V1: the job fails, retryable once.
                let retry = (lease.attempts < INVALID_RETRIES).then_some(now + jobs::BACKOFF_MS[0]);
                let outcome = JobOutcome::Failed {
                    error: format!("invalid_payload: {why}"),
                    retry_at: retry,
                };
                if !txn.finish(job, &token, &outcome)? {
                    return Err(ApiError::conflict("the lease was lost").field("lease"));
                }
                if retry.is_none() {
                    txn.set_episode_state(ep_rid, EpisodeState::Dead, None)?;
                }
                Ok(Submitted {
                    out: ExtractSubmitOutput {
                        rejected: vec![Rejection {
                            path: String::new(),
                            reason: format!("invalid_payload: {why}"),
                        }],
                        ..Default::default()
                    },
                })
            }
            Ok(v) => {
                let a = apply::apply(txn, &ep, &messages, &v, (&extractor.model, &extractor.version), &ids, now)?;
                txn.set_episode_state(ep_rid, EpisodeState::Done, Some(now))?;
                if !txn.finish(job, &token, &JobOutcome::Done)? {
                    return Err(ApiError::conflict("the lease was lost").field("lease"));
                }
                Ok(Submitted {
                    out: ExtractSubmitOutput {
                        memories: a.memories,
                        entities: a.entities,
                        superseded: a.superseded,
                        proposals: 0,
                        signals: 0,
                        rejected: v.rejected.into_iter().map(|(path, reason)| Rejection { path, reason }).collect(),
                    },
                })
            }
        }
    })?;
    Ok(Output::new(&done.out))
}

pub fn fail(ctx: &mut Ctx, raw: &[u8]) -> Result<Output, ApiError> {
    let inp: ExtractFailInput = decode_input(raw)?;
    let (agent, job) = parse_job(&inp.job)?;
    let store = store_of(ctx, &agent)?;
    let (now, token) = (ctx.now, inp.lease);
    let error: String = inp.error.chars().take(1024).collect();
    let retryable = inp.retryable;
    if let Ok(mut m) = ctx.engine.extract_claims.lock() {
        m.remove(&(agent.clone(), job.0));
    }
    let (res, _) = ctx.engine.lanes.submit(&agent, store, Priority::Pipeline, move |txn| {
        let lease = txn
            .leased_job(job)?
            .filter(|l| l.token == token)
            .ok_or_else(|| ApiError::conflict("the lease was lost").field("lease"))?;
        let outcome = match jobs::failure(&lease, now, &error) {
            JobOutcome::Failed { error, retry_at } => JobOutcome::Failed {
                error,
                retry_at: retry_at.filter(|_| retryable),
            },
            done => done,
        };
        let next = match &outcome {
            JobOutcome::Failed { retry_at, .. } => *retry_at,
            JobOutcome::Done => None,
        };
        if !txn.finish(job, &token, &outcome)? {
            return Err(ApiError::conflict("the lease was lost").field("lease"));
        }
        if next.is_none() {
            if let Some(e) = episode_of(&lease.target) {
                txn.set_episode_state(e, EpisodeState::Dead, None)?;
            }
        }
        Ok(next)
    })?;
    Ok(Output::new(&ExtractFailOutput {
        state: if res.is_some() { "ready" } else { "dead" }.into(),
        next_attempt_at: res.map(ms_timestamp),
    }))
}

/// `schema` for an extraction schema id (interfaces §8.17); other operations' schemas are not
/// built yet.
pub fn schema_op(_ctx: &mut Ctx, raw: &[u8]) -> Result<Output, ApiError> {
    let inp: agent_memory_proto::v1::SchemaInput = decode_input(raw)?;
    match schema::text_of(&inp.op) {
        Some(t) => Ok(Output::new(&agent_memory_proto::v1::SchemaOutput { json_schema: t.into() })),
        None => Err(ApiError::not_found("no schema of this name").field("op")),
    }
}
