//! The worker protocol (interfaces §8.17, ingestion §5, §7): `extract claim`, `renew`, `submit`
//! and `fail` for `episode-extraction/1` jobs. The engine never calls a model; a worker claims a
//! job with its prompt input, renews the lease while it works, and submits the payload, which the
//! validator turns into rows (at most once, guarded by the lease) or fails the job.

use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1::{
    ExtractClaimInput, ExtractClaimOutput, ExtractFailInput, ExtractFailOutput, ExtractRenewInput, ExtractRenewOutput, ExtractSubmitInput,
    ExtractSubmitOutput, Job, Rejection,
};

use super::{apply, input, lease_guard, projection, reflection, schema, validate};
use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::forget::privacy_epoch;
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

struct Claimed {
    lease: Lease,
    input_json: String,
}

pub fn claim(ctx: &mut Ctx, raw: &[u8]) -> Result<Output, ApiError> {
    let inp: ExtractClaimInput = decode_input(raw)?;
    if inp.worker.trim().is_empty() || inp.worker.len() > 128 {
        return Err(ApiError::invalid("worker", "a worker id of 1 to 128 bytes"));
    }
    let want_episode = inp.kinds.is_empty() || inp.kinds.iter().any(|k| k == "episode");
    // C4a2: `projection` jobs only when asked for by name (an episode-only worker never gets one).
    let want_projection = inp.kinds.iter().any(|k| k == "projection");
    // C4c: `workspace` asks only for projections of documents the server read from its workspace.
    let want_workspace = want_projection || inp.kinds.iter().any(|k| k == "workspace");
    // C5: `reflect` jobs (background reflection) only when asked for by name.
    let want_reflect = inp.kinds.iter().any(|k| k == "reflect");
    if !want_episode && !want_workspace && !want_reflect {
        return Ok(Output::new(&ExtractClaimOutput { jobs: vec![] }));
    }
    let max = inp.max.unwrap_or(1).clamp(1, 8);
    let lease_ms = inp.lease_ms.unwrap_or(LEASE_MS).clamp(LEASE_MIN, LEASE_MAX);
    let agents = if inp.agents.is_empty() {
        crate::pipeline::control::all_agents(ctx.engine)?
    } else {
        inp.agents.clone()
    };
    let mut remaining = max as usize;
    let mut batches = Vec::new();
    let kinds: Vec<JobKind> = [
        (want_episode, JobKind::Extract),
        (want_projection, JobKind::Project),
        (want_workspace, JobKind::ProjectWorkspace),
        (want_reflect, JobKind::Reflect),
    ]
    .into_iter()
    .filter_map(|(wanted, kind)| wanted.then_some(kind))
    .collect();
    for agent in agents {
        if remaining == 0 {
            break;
        }
        let Some((_, store)) = ctx.engine.stores.active(&agent)? else {
            continue;
        };
        let (worker, cfg, kinds) = (inp.worker.clone(), ctx.engine.cfg.clone(), kinds.clone());
        let clock = ctx.engine.clock().clone();
        let ((epoch, until, claimed), _) = ctx.engine.lanes.submit(&agent, store.clone(), Priority::Pipeline, move |txn| {
            let now = clock.now_ms();
            let epoch = privacy_epoch(&*txn)?;
            let mut claimed = Vec::new();
            for lease in txn.claim(&worker, &kinds, now, i64::from(lease_ms), remaining as u32)? {
                let prompt = match lease.kind {
                    JobKind::Reflect => reflection::input(txn, &lease.token, now)?,
                    JobKind::Project | JobKind::ProjectWorkspace => projection::job(&*txn, &lease.target, now)?
                        .map(|j| (projection::input(&j), projection::encode_refs(&j, &lease.token))),
                    JobKind::Extract => {
                        let built = episode_of(&lease.target)
                            .map(|ep| input::build(txn, ep, &cfg, now))
                            .transpose()?
                            .flatten();
                        if let Some(built) = built {
                            let refs = input::encode_refs(txn, &built, &lease.token)?;
                            Some((built.input, refs))
                        } else {
                            None
                        }
                    }
                    _ => return Err(ApiError::internal("an unexpected worker job was claimed")),
                };
                if let Some((input, refs)) = prompt {
                    lease_guard::record(txn, &lease, &refs, epoch)?;
                    claimed.push(Claimed {
                        lease,
                        input_json: input.to_string(),
                    });
                } else {
                    // The source is no longer available or eligible.
                    txn.finish(lease.job, &lease.token, &JobOutcome::Done)?;
                }
            }
            Ok((epoch, now + i64::from(lease_ms), claimed))
        })?;
        if !claimed.is_empty() {
            remaining -= claimed.len();
            batches.push((agent, store, epoch, until, claimed));
        }
    }
    let mut out = Vec::new();
    for (agent, store, epoch, until, mut claimed) in batches {
        let snapshot = store.read()?;
        if privacy_epoch(snapshot.as_ref())? != epoch {
            // Forget may share the same commit batch or complete before a claim is published.
            // Release leases still belonging to this claim and withhold the old prompt inputs.
            drop(snapshot);
            let clock = ctx.engine.clock().clone();
            ctx.engine.lanes.submit(&agent, store, Priority::Pipeline, move |txn| {
                let now = clock.now_ms();
                for Claimed { lease, .. } in claimed {
                    if txn.lease_active(lease.job, &lease.token, now)? {
                        lease_guard::retry(txn, &lease, now, lease_guard::FORGOTTEN)?;
                    }
                }
                Ok(())
            })?;
            continue;
        }
        // Preserve the protocol's reflect, projection, episode order for a mixed claim.
        claimed.sort_by_key(|claim| match claim.lease.kind {
            JobKind::Reflect => 0,
            JobKind::Project | JobKind::ProjectWorkspace => 1,
            _ => 2,
        });
        for Claimed { lease, input_json } in claimed {
            if snapshot.lease_active(lease.job, &lease.token, ctx.engine.now())? {
                let (kind, schema) = match lease.kind {
                    JobKind::Reflect => ("reflect", reflection::REFLECTION_1),
                    JobKind::Project | JobKind::ProjectWorkspace => ("projection", projection::PROJECTION_1),
                    JobKind::Extract => ("episode", schema::EPISODE_EXTRACTION_1),
                    _ => return Err(ApiError::internal("an unexpected worker job was claimed")),
                };
                out.push(Job {
                    job: job_id(&agent, lease.job),
                    agent_id: agent.clone(),
                    kind: kind.into(),
                    lease: lease.token,
                    lease_expires_at: Some(ms_timestamp(until)),
                    schema: schema.into(),
                    input_json,
                });
            }
        }
    }
    Ok(Output::new(&ExtractClaimOutput { jobs: out }))
}

pub fn renew(ctx: &mut Ctx, raw: &[u8]) -> Result<Output, ApiError> {
    let inp: ExtractRenewInput = decode_input(raw)?;
    let (agent, job) = parse_job(&inp.job)?;
    let store = store_of(ctx, &agent)?;
    let (clock, token) = (ctx.engine.clock().clone(), inp.lease);
    let lease_ms = inp.lease_ms.unwrap_or(LEASE_MS).clamp(LEASE_MIN, LEASE_MAX);
    let (until, _) = ctx.engine.lanes.submit(&agent, store, Priority::Pipeline, move |txn| {
        let now = clock.now_ms();
        if !txn.lease_active(job, &token, now)? {
            return Err(lease_guard::lost());
        }
        txn.renew_lease(job, &token, now, i64::from(lease_ms))?
            .ok_or_else(lease_guard::lost)
    })?;
    Ok(Output::new(&ExtractRenewOutput {
        lease_expires_at: Some(ms_timestamp(until)),
    }))
}

/// What a submit did inside the lane.
struct Submitted {
    out: ExtractSubmitOutput,
    /// C4b: rule keys a projection added (`true`) or retracted (`false`), for the registry index.
    keys: Vec<(String, bool)>,
    /// Set when the claim's local ids can no longer be resolved: nothing was applied and the job
    /// went back to the queue (`stale_refs`).
    stale: Option<String>,
}

fn stale_submit(txn: &mut dyn WriteTxn, lease: &Lease, now: Millis, why: impl Into<String>) -> Result<Submitted, ApiError> {
    let why = why.into();
    lease_guard::retry(txn, lease, now, &why)?;
    Ok(Submitted {
        out: ExtractSubmitOutput::default(),
        stale: Some(why),
        keys: vec![],
    })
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
    let (clock, ids, cfg) = (ctx.engine.clock().clone(), ctx.engine.ids.clone(), ctx.engine.cfg.clone());
    let (token, payload, chunks) = (inp.lease, inp.payload_json, inp.chunks);
    let backend = ctx.engine.stores.backend().clone();
    let index_agent = agent.clone();
    let (done, _) = ctx.engine.lanes.submit(&agent, store, Priority::Pipeline, move |txn| {
        let now = clock.now_ms();
        if !txn.lease_active(job, &token, now)? {
            return Err(lease_guard::lost());
        }
        let lease = txn
            .leased_job(job)?
            .filter(|l| {
                matches!(
                    l.kind,
                    JobKind::Extract | JobKind::Project | JobKind::ProjectWorkspace | JobKind::Reflect
                )
            })
            .ok_or_else(lease_guard::lost)?;
        let stored = txn.job_payload(job)?;
        let stored = stored.as_deref();
        if let Some(why) = lease_guard::stale_reason(&*txn, &lease, stored)? {
            return stale_submit(txn, &lease, now, why);
        }
        if lease.kind == JobKind::Reflect {
            return reflect_submit(txn, &lease, stored, &payload, &extractor.model, &ids, now);
        }
        if matches!(lease.kind, JobKind::Project | JobKind::ProjectWorkspace) {
            let result = project_submit(
                txn,
                &lease,
                stored,
                &payload,
                &chunks,
                &extractor.model,
                &ids,
                cfg.rules_always_max_tokens,
                now,
            )?;
            // Publish the exact rule keys after validating the result, before the store commits.
            for (key, held) in &result.keys {
                if *held {
                    rule_index(backend.registry(), &index_agent, key, true);
                }
            }
            return Ok(result);
        }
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
                stale: None,
                keys: vec![],
            });
        };
        let privacy = crate::read::privacy::Privacy::load(txn)?;
        let messages = input::eligible_messages(txn, ep_rid, messages, &privacy)?;
        // The local ids resolve through the mapping stored at the claim, by stable ids (never by
        // position or rid). When it cannot be trusted, nothing is applied and the job is released
        // to be claimed again with a fresh mapping.
        let built = match input::resolve_refs(txn, stored, &token, &ep, &messages, now)? {
            Ok(built) => built,
            Err(stale) => return stale_submit(txn, &lease, now, stale.why()),
        };
        let current: std::collections::HashMap<MemRid, Memory> = txn
            .memories(&built.current.iter().map(|c| c.1).collect::<Vec<_>>())?
            .into_iter()
            .map(|m| (m.rid, m))
            .collect();
        let offered = input::source_messages(&messages);
        let vctx = validate::Ctx {
            messages: &offered,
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
                    return Err(lease_guard::lost());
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
                    stale: None,
                    keys: vec![],
                })
            }
            Ok(mut v) => {
                let hidden = |text: &String| privacy.hides_text(text);
                v.entities.retain(|(name, _)| !hidden(name));
                v.memories.retain(|m| {
                    let private = hidden(&m.text)
                        || m.about.iter().any(hidden)
                        || m.triple
                            .as_ref()
                            .is_some_and(|(subject, _, object)| hidden(subject) || hidden(object))
                        || m.stack.as_ref().is_some_and(hidden);
                    if private {
                        v.rejected.push((
                            format!("memories[{}]", m.index),
                            "V19: content is excluded by current privacy rules".into(),
                        ));
                    }
                    !private
                });
                let a = apply::apply(txn, &ep, &messages, &v, (&extractor.model, &extractor.version), &ids, now)?;
                txn.set_episode_state(ep_rid, EpisodeState::Done, Some(now))?;
                if !txn.finish(job, &token, &JobOutcome::Done)? {
                    return Err(lease_guard::lost());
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
                    stale: None,
                    keys: vec![],
                })
            }
        }
    })?;
    for (k, held) in &done.keys {
        if !held {
            crate::write::rule_keys::unindex_if_gone(ctx, &agent, k);
        }
    }
    if let Some(why) = done.stale {
        return Err(ApiError::conflict(format!("stale_refs: {why}"))
            .field("job")
            .hint("claim the job again"));
    }
    Ok(Output::new(&done.out))
}

fn rule_index(registry: &dyn Registry, agent: &AgentId, key: &str, held: bool) {
    // The index is rebuildable: a failed update only costs a later wasted lookup or a miss that
    // `rule retract --agents` still reaches.
    let _ = registry.apply(RegistryChange::RuleKey {
        agent: agent.clone(),
        key: key.to_string(),
        held,
    });
}

/// C5: a `reflection/1` submit (V18), in the lane, guarded by the lease.
fn reflect_submit(
    txn: &mut dyn WriteTxn,
    lease: &Lease,
    stored: Option<&str>,
    payload: &str,
    model: &str,
    ids: &std::sync::Arc<dyn crate::ports::IdSource>,
    now: Millis,
) -> Result<Submitted, ApiError> {
    let sources = match reflection::resolve_sources(txn, stored, &lease.token, now)? {
        Ok(sources) => sources,
        Err(why) => return stale_submit(txn, lease, now, why),
    };
    match reflection::validate(payload, &sources) {
        Err(why) => {
            let retry = (lease.attempts < INVALID_RETRIES).then_some(now + jobs::BACKOFF_MS[0]);
            if retry.is_none() {
                reflection::mark_considered(txn, &sources)?;
            }
            let outcome = JobOutcome::Failed {
                error: format!("invalid_payload: {why}"),
                retry_at: retry,
            };
            if !txn.finish(lease.job, &lease.token, &outcome)? {
                return Err(lease_guard::lost());
            }
            Ok(Submitted {
                out: ExtractSubmitOutput {
                    rejected: vec![Rejection {
                        path: String::new(),
                        reason: format!("invalid_payload: {why}"),
                    }],
                    ..Default::default()
                },
                stale: None,
                keys: vec![],
            })
        }
        Ok((insights, rejected)) => {
            let memories = reflection::apply(txn, &insights, model, ids, now)?;
            reflection::mark_considered(txn, &sources)?;
            if !txn.finish(lease.job, &lease.token, &JobOutcome::Done)? {
                return Err(lease_guard::lost());
            }
            Ok(Submitted {
                out: ExtractSubmitOutput {
                    memories,
                    rejected: rejected.into_iter().map(|(path, reason)| Rejection { path, reason }).collect(),
                    ..Default::default()
                },
                stale: None,
                keys: vec![],
            })
        }
    }
}

/// C4a2: a `projection/1` submit (V17), in the lane, guarded by the lease.
#[allow(clippy::too_many_arguments)]
fn project_submit(
    txn: &mut dyn WriteTxn,
    lease: &Lease,
    stored: Option<&str>,
    payload: &str,
    chunks: &[agent_memory_proto::v1::ChunkText],
    model: &str,
    ids: &std::sync::Arc<dyn crate::ports::IdSource>,
    budget: u32,
    now: Millis,
) -> Result<Submitted, ApiError> {
    let reject = |reason: String| ExtractSubmitOutput {
        rejected: vec![Rejection {
            path: String::new(),
            reason,
        }],
        ..Default::default()
    };
    let Some(j) = projection::job(&*txn, &lease.target, now)? else {
        return stale_submit(txn, lease, now, "the source or its chunk is no longer eligible");
    };
    if !projection::snapshot_matches(&j, stored, &lease.token) {
        return stale_submit(txn, lease, now, "the projection sources changed since the claim");
    }
    let text = chunks
        .iter()
        .find(|c| crate::write::sources::normalize_anchor(Some(&c.anchor)) == j.anchor)
        .map(|c| c.text.as_str());
    match projection::validate(&*txn, &j, payload, text, stored, &lease.token) {
        Err(why) => {
            let retry = (lease.attempts < INVALID_RETRIES).then_some(now + jobs::BACKOFF_MS[0]);
            let outcome = JobOutcome::Failed {
                error: format!("invalid_payload: {why}"),
                retry_at: retry,
            };
            if !txn.finish(lease.job, &lease.token, &outcome)? {
                return Err(lease_guard::lost());
            }
            Ok(Submitted {
                out: reject(format!("invalid_payload: {why}")),
                stale: None,
                keys: vec![],
            })
        }
        Ok(v) => {
            let (memories, superseded) = projection::apply(txn, &j, &v, model, ids, now)?;
            let fx = super::projection_rules::apply(txn, &j, &v.rules, v.verified, v.listed, budget, ids, now)?;
            let keys: Vec<(String, bool)> = fx
                .added
                .iter()
                .map(|k| (k.clone(), true))
                .chain(fx.retracted.iter().map(|k| (k.clone(), false)))
                .collect();
            if !txn.finish(lease.job, &lease.token, &JobOutcome::Done)? {
                return Err(lease_guard::lost());
            }
            Ok(Submitted {
                out: ExtractSubmitOutput {
                    memories,
                    superseded,
                    proposals: fx.proposed,
                    rejected: v.rejected.into_iter().map(|(path, reason)| Rejection { path, reason }).collect(),
                    ..Default::default()
                },
                stale: None,
                keys,
            })
        }
    }
}

pub fn fail(ctx: &mut Ctx, raw: &[u8]) -> Result<Output, ApiError> {
    let inp: ExtractFailInput = decode_input(raw)?;
    let (agent, job) = parse_job(&inp.job)?;
    let store = store_of(ctx, &agent)?;
    let (clock, token) = (ctx.engine.clock().clone(), inp.lease);
    let error: String = inp.error.chars().take(1024).collect();
    let retryable = inp.retryable;
    let (res, _) = ctx.engine.lanes.submit(&agent, store, Priority::Pipeline, move |txn| {
        let now = clock.now_ms();
        if !txn.lease_active(job, &token, now)? {
            return Err(lease_guard::lost());
        }
        let lease = txn.leased_job(job)?.filter(|l| l.token == token).ok_or_else(lease_guard::lost)?;
        let outcome = match jobs::failure(&lease, now, &error) {
            JobOutcome::Failed { error, retry_at } => JobOutcome::Failed {
                error,
                retry_at: retry_at.filter(|_| retryable),
            },
            done => done,
        };
        let next = match &outcome {
            JobOutcome::Failed { retry_at, .. } => *retry_at,
            JobOutcome::Done | JobOutcome::Later(_) => None,
        };
        if !txn.finish(job, &token, &outcome)? {
            return Err(lease_guard::lost());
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
