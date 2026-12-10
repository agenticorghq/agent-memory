//! C4b: `source changed` (ingestion §9.2), the host's fan-out when a document changes. The same
//! manifest diff as `source read` is applied in every active agent store that has read the URI,
//! each through its own lane; one store's failure never stops the others.
//!
//! With `reread: true` the stores take the new version and queue `project` jobs as `source read`
//! would. Without it the stale marks are all that changes: the source keeps its last read hash and
//! state `changed`, changed and new chunks keep state `changed`, and the next `source read` (by the
//! agent or its worker) projects them.

use agent_memory_proto::v1::{AgentResult, EventKind, SourceChangedInput, SourceChangedOutput, SourceDiff};
use prost::Message;

use super::source_read::{apply_manifest, hash_ok, manifest};
use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::source;
use crate::runtime::lanes::Priority;
use crate::storage::*;

fn failed(agent: &AgentId, e: ApiError) -> AgentResult {
    AgentResult {
        agent_id: agent.clone(),
        r#ref: None,
        error: Some(e.to_wire()),
        effect: String::new(),
    }
}

pub fn handle(ctx: &mut Ctx, raw: &[u8]) -> Result<Output, ApiError> {
    let input: SourceChangedInput = decode_input(raw)?;
    ctx.set_input(&input);
    let uri = input.uri.trim().to_string();
    if !source::valid_uri(&uri) {
        return Err(ApiError::invalid("uri", "a URI of 1 to 1,024 bytes without spaces"));
    }
    if !hash_ok(&input.content_hash) {
        return Err(ApiError::invalid("content_hash", "the blake3 of the new version"));
    }
    if let Some(v) = &input.version {
        if !hash_ok(v) {
            return Err(ApiError::invalid("version", "a version label of 1 to 128 bytes without spaces"));
        }
    }
    let chunks = manifest(&input.chunks, &input.version)?;
    let reread = input.reread;
    let now = ctx.now;
    let mut agents = Vec::new();
    let mut stale_total = 0u32;
    let mut revision = 0;
    // Every active store that has read the URI (a registry `source_index` can replace the scan).
    for agent in crate::write::maintain::all_agents(ctx.engine)? {
        let store = match ctx.engine.stores.active(&agent) {
            Ok(Some((_, s))) => s,
            Ok(None) => continue,
            Err(e) => {
                agents.push(failed(&agent, e));
                continue;
            }
        };
        match store.read().and_then(|r| r.source_by_uri(&uri)) {
            Ok(Some(_)) => {}
            Ok(None) => continue,
            Err(e) => {
                agents.push(failed(&agent, e.into()));
                continue;
            }
        }
        let (u, ch, a) = (uri.clone(), chunks.clone(), agent.clone());
        let (version, content_hash) = (input.version.clone(), input.content_hash.clone());
        let r = idempotency::write_in(ctx, &agent, store, Priority::Ack, move |txn| {
            let Some(mut s) = txn.source_by_uri(&u)? else {
                let out = (
                    AgentResult {
                        agent_id: a,
                        r#ref: None,
                        error: None,
                        effect: "not read".into(),
                    },
                    0u32,
                );
                return Ok(Done {
                    data: encode(&out),
                    affected: vec![],
                });
            };
            let old_hash = s.content_hash.clone();
            let diff: SourceDiff = apply_manifest(
                txn,
                s.rid,
                &u,
                &ch,
                (false, &old_hash, &content_hash),
                reread.then_some(JobKind::Project),
                now,
            )?;
            if reread {
                s.version = version.or(s.version);
                s.content_hash = content_hash;
                s.state = 0;
                s.reads = s.reads.saturating_add(1);
                s.last_read_at = now;
            } else if old_hash != content_hash || !(diff.added.is_empty() && diff.changed.is_empty() && diff.removed.is_empty()) {
                s.state = 1;
            }
            txn.put_source(&s)?;
            txn.append_events(&[NewEvent {
                at: now,
                kind: EventKind::SourceStale as i32,
                subject: format!("s:{}", s.id.hyphenated()),
                session: None,
                data: vec![
                    ("ref".into(), s.r#ref.clone()),
                    ("changed".into(), diff.changed.len().to_string()),
                    ("removed".into(), diff.removed.len().to_string()),
                    ("stale".into(), diff.stale_memories.to_string()),
                    ("jobs".into(), diff.jobs.to_string()),
                ],
            }])?;
            let effect = if reread { "reread" } else { "marked" };
            let out = (
                AgentResult {
                    agent_id: a,
                    r#ref: Some(s.r#ref.clone()),
                    error: None,
                    effect: effect.into(),
                },
                diff.stale_memories,
            );
            Ok(Done {
                data: encode(&out),
                affected: vec![s.id.hyphenated()],
            })
        });
        match r {
            Ok((applied, rev)) => {
                revision = revision.max(rev.0);
                let (res, stale) = decode(applied.data());
                if res.effect != "not read" {
                    stale_total += stale;
                    agents.push(res);
                }
            }
            Err(e) => agents.push(failed(&agent, e)),
        }
    }
    let text = agents
        .iter()
        .map(|r| {
            let what = r.error.as_ref().map_or(r.effect.clone(), |e| format!("error {}", e.message));
            format!("{} {what}\n", r.agent_id)
        })
        .collect::<String>()
        + &format!("stale {stale_total}\n");
    let n = agents.len();
    let mut out = Output::new(&SourceChangedOutput {
        agents,
        stale_memories: stale_total,
    });
    out.text = Some(text);
    if revision > 0 && n == 1 {
        out.revision = Some(revision);
    }
    Ok(out)
}

/// One store's result travels through the idempotency record as an `AgentResult` with the stale
/// count in a one-agent `SourceChangedOutput` (so a replay returns the same numbers).
fn encode((r, stale): &(AgentResult, u32)) -> Vec<u8> {
    SourceChangedOutput {
        agents: vec![r.clone()],
        stale_memories: *stale,
    }
    .encode_to_vec()
}

fn decode(data: &[u8]) -> (AgentResult, u32) {
    let o = SourceChangedOutput::decode(data).unwrap_or_default();
    (o.agents.into_iter().next().unwrap_or_default(), o.stale_memories)
}
