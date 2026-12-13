//! The worker protocol (interfaces §8.17, ingestion §5, §7): `extract claim`, `renew`, `submit`
//! and `fail` for `episode-extraction/1` jobs. The engine never calls a model; a worker claims a
//! job with its prompt input, renews the lease while it works, and submits the payload, which the
//! validator turns into rows (at most once, guarded by the lease) or fails the job.

use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1::{
    ExtractClaimInput, ExtractClaimOutput, ExtractFailInput, ExtractFailOutput, ExtractRenewInput, ExtractRenewOutput, ExtractSubmitInput,
    ExtractSubmitOutput, Job, Rejection,
};

use super::{apply, input, projection, schema, validate};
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
            let mut projected = Vec::new();
            let mut reflections = Vec::new();
            let kinds: Vec<JobKind> = [
                (want_episode, JobKind::Extract),
                (want_projection, JobKind::Project),
                (want_workspace, JobKind::ProjectWorkspace),
                (want_reflect, JobKind::Reflect),
            ]
            .into_iter()
            .filter_map(|(w, k)| w.then_some(k))
            .collect();
            for l in txn.claim(&worker, &kinds, now, i64::from(lease_ms), left as u32)? {
                if l.kind == JobKind::Reflect {
                    match super::reflection::input(txn, &l.token, now)? {
                        Some((input, refs)) => {
                            if !txn.set_job_payload(l.job, &l.token, &refs)? {
                                return Err(ApiError::internal("a claimed job lost its lease"));
                            }
                            reflections.push((l, input));
                        }
                        // Reflected meanwhile: nothing left to reflect on.
                        None => {
                            txn.finish(l.job, &l.token, &JobOutcome::Done)?;
                        }
                    }
                    continue;
                }
                if matches!(l.kind, JobKind::Project | JobKind::ProjectWorkspace) {
                    match projection::job(&*txn, &l.target, now)? {
                        Some(j) => {
                            if !txn.set_job_payload(l.job, &l.token, &projection::encode_refs(&j, &l.token))? {
                                return Err(ApiError::internal("a claimed job lost its lease"));
                            }
                            projected.push((l, projection::input(&j)));
                        }
                        // The source or the chunk went away meanwhile: nothing to project.
                        None => {
                            txn.finish(l.job, &l.token, &JobOutcome::Done)?;
                        }
                    }
                    continue;
                }
                let built = episode_of(&l.target)
                    .map(|e| input::build(txn, e, &cfg, now))
                    .transpose()?
                    .flatten();
                match built {
                    Some(b) => {
                        // The local ids are stored with the lease, in this transaction: they are
                        // what a submit resolves, after a restart or a retry too.
                        let refs = input::encode_refs(txn, &b, &l.token)?;
                        if !txn.set_job_payload(l.job, &l.token, &refs)? {
                            return Err(ApiError::internal("a claimed job lost its lease"));
                        }
                        claimed.push((l, b));
                    }
                    // The episode was purged meanwhile: nothing to extract.
                    None => {
                        txn.finish(l.job, &l.token, &JobOutcome::Done)?;
                    }
                }
            }
            Ok((claimed, projected, reflections))
        })?;
        let (claimed, projected, reflections) = claimed;
        for (l, input) in reflections {
            out.push(Job {
                job: job_id(&agent, l.job),
                agent_id: agent.clone(),
                kind: "reflect".into(),
                lease: l.token.clone(),
                lease_expires_at: Some(ms_timestamp(now + i64::from(lease_ms))),
                schema: super::reflection::REFLECTION_1.into(),
                input_json: input.to_string(),
            });
        }
        for (l, input) in projected {
            out.push(Job {
                job: job_id(&agent, l.job),
                agent_id: agent.clone(),
                kind: "projection".into(),
                lease: l.token.clone(),
                lease_expires_at: Some(ms_timestamp(now + i64::from(lease_ms))),
                schema: projection::PROJECTION_1.into(),
                input_json: input.to_string(),
            });
        }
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
    /// C4b: rule keys a projection added (`true`) or retracted (`false`), for the registry index.
    keys: Vec<(String, bool)>,
    /// Set when the claim's local ids can no longer be resolved: nothing was applied and the job
    /// went back to the queue (`stale_refs`).
    stale: Option<String>,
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
    let (token, payload, chunks) = (inp.lease, inp.payload_json, inp.chunks);
    // C4b: index the rule keys a projection may add before the write (the index may
    // over-approximate, never miss); the keys it did not add are dropped again after.
    let candidates = projection_keys(&*store, job, &payload);
    for k in &candidates {
        rule_index(ctx, &agent, k, true);
    }
    let (done, _) = ctx.engine.lanes.submit(&agent, store, Priority::Pipeline, move |txn| {
        let lease = txn
            .leased_job(job)?
            .filter(|l| {
                l.token == token
                    && matches!(
                        l.kind,
                        JobKind::Extract | JobKind::Project | JobKind::ProjectWorkspace | JobKind::Reflect
                    )
            })
            .ok_or_else(|| ApiError::conflict("the lease was lost").field("lease"))?;
        if lease.kind == JobKind::Reflect {
            return reflect_submit(txn, &lease, &payload, &extractor.model, &ids, now);
        }
        if matches!(lease.kind, JobKind::Project | JobKind::ProjectWorkspace) {
            return project_submit(
                txn,
                &lease,
                &payload,
                &chunks,
                &extractor.model,
                &ids,
                cfg.rules_always_max_tokens,
                now,
            );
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
        let stored = txn.job_payload(job)?;
        let built = match input::resolve_refs(txn, stored.as_deref(), &token, &ep, &messages, now)? {
            Ok(b) => b,
            Err(stale) => {
                let why = stale.why();
                let outcome = JobOutcome::Failed {
                    error: format!("stale_refs: {why}"),
                    retry_at: Some(now),
                };
                if !txn.finish(job, &token, &outcome)? {
                    return Err(ApiError::conflict("the lease was lost").field("lease"));
                }
                return Ok(Submitted {
                    out: ExtractSubmitOutput::default(),
                    stale: Some(why),
                    keys: vec![],
                });
            }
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
                    stale: None,
                    keys: vec![],
                })
            }
        }
    })?;
    for (k, held) in &done.keys {
        if !held {
            rule_index(ctx, &agent, k, false);
        }
    }
    for k in candidates.iter().filter(|k| !done.keys.iter().any(|(d, _)| d == *k)) {
        crate::write::rule_keys::unindex_if_gone(ctx, &agent, k);
    }
    if let Some(why) = done.stale {
        return Err(ApiError::conflict(format!("stale_refs: {why}"))
            .field("job")
            .hint("claim the job again"));
    }
    Ok(Output::new(&done.out))
}

fn rule_index(ctx: &Ctx, agent: &AgentId, key: &str, held: bool) {
    // The index is rebuildable: a failed update only costs a later wasted lookup or a miss that
    // `rule retract --agents` still reaches.
    let _ = ctx.engine.stores.backend().registry().apply(RegistryChange::RuleKey {
        agent: agent.clone(),
        key: key.to_string(),
        held,
    });
}

/// The keys of the rules a projection payload quotes, for a leased `project` job.
fn projection_keys(store: &dyn Store, job: JobRid, payload: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(payload) else {
        return vec![];
    };
    let Some(rules) = v.get("rules").and_then(serde_json::Value::as_array) else {
        return vec![];
    };
    let Ok(txn) = store.read() else { return vec![] };
    let Some(lease) = txn
        .leased_job(job)
        .ok()
        .flatten()
        .filter(|l| matches!(l.kind, JobKind::Project | JobKind::ProjectWorkspace))
    else {
        return vec![];
    };
    let Some((rid, anchor)) = crate::write::source_read::parse_target(&lease.target) else {
        return vec![];
    };
    let Some(src) = txn.sources(&[rid]).ok().and_then(|mut v| v.pop()) else {
        return vec![];
    };
    let mut out: Vec<String> = rules
        .iter()
        .filter_map(|r| r.get("quote").and_then(serde_json::Value::as_str))
        .map(|q| super::projection_rules::key(&src.uri, &anchor, q.trim()))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// C5: a `reflection/1` submit (V18), in the lane, guarded by the lease.
fn reflect_submit(
    txn: &mut dyn WriteTxn,
    lease: &Lease,
    payload: &str,
    model: &str,
    ids: &std::sync::Arc<dyn crate::ports::IdSource>,
    now: Millis,
) -> Result<Submitted, ApiError> {
    let stored = txn.job_payload(lease.job)?;
    match super::reflection::validate(&*txn, payload, stored.as_deref(), &lease.token, now) {
        Err(why) => {
            let retry = (lease.attempts < INVALID_RETRIES).then_some(now + jobs::BACKOFF_MS[0]);
            let outcome = JobOutcome::Failed {
                error: format!("invalid_payload: {why}"),
                retry_at: retry,
            };
            if !txn.finish(lease.job, &lease.token, &outcome)? {
                return Err(ApiError::conflict("the lease was lost").field("lease"));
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
            let memories = super::reflection::apply(txn, &insights, model, ids, now)?;
            if !txn.finish(lease.job, &lease.token, &JobOutcome::Done)? {
                return Err(ApiError::conflict("the lease was lost").field("lease"));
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
        txn.finish(lease.job, &lease.token, &JobOutcome::Done)?;
        return Ok(Submitted {
            out: reject("the source or its chunk no longer exists".into()),
            stale: None,
            keys: vec![],
        });
    };
    let text = chunks
        .iter()
        .find(|c| crate::write::sources::normalize_anchor(Some(&c.anchor)) == j.anchor)
        .map(|c| c.text.as_str());
    let stored = txn.job_payload(lease.job)?;
    match projection::validate(&*txn, &j, payload, text, stored.as_deref(), &lease.token) {
        Err(why) => {
            let retry = (lease.attempts < INVALID_RETRIES).then_some(now + jobs::BACKOFF_MS[0]);
            let outcome = JobOutcome::Failed {
                error: format!("invalid_payload: {why}"),
                retry_at: retry,
            };
            if !txn.finish(lease.job, &lease.token, &outcome)? {
                return Err(ApiError::conflict("the lease was lost").field("lease"));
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
                return Err(ApiError::conflict("the lease was lost").field("lease"));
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
    let (now, token) = (ctx.now, inp.lease);
    let error: String = inp.error.chars().take(1024).collect();
    let retryable = inp.retryable;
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
