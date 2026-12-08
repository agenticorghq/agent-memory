//! `feedback {refs, verdict, weight?}` (interfaces §8.14): a use event for the refs a person or
//! the agent found helpful (model §6.1: "used", weight 1.0, retrieval practice). Harmful and
//! irrelevant verdicts add no activation; utility evidence for preferences and lessons arrives
//! with P2 (recall §11).

use agent_memory_proto::v1::{FeedbackInput, FeedbackOutput, UseVerdict};
use prost::Message;

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::activation::Use;
use crate::pipeline::decay;
use crate::runtime::lanes::Priority;
use crate::storage::{MemRid, Millis, WriteTxn};
use crate::write::intake::resolve;

/// Refs per call.
pub const MAX_REFS: usize = 50;

/// A verdict on memories: a helpful one is a use event (model §6.1: "used", weight 1.0); a harmful
/// or irrelevant one adds no activation. Returns the ids of the memories that exist (the resident
/// index learns of a tier change through `Done.affected`).
pub(crate) fn apply_verdict(txn: &mut dyn WriteTxn, rids: &[MemRid], helpful: bool, now: Millis) -> Result<Vec<String>, ApiError> {
    let mut affected = Vec::new();
    let pinned = txn.pinned(rids, now)?;
    for rid in rids {
        let Some(m) = txn.memories(&[*rid])?.into_iter().next() else {
            continue;
        };
        affected.push(m.id.hyphenated());
        if helpful {
            let mut act = txn.activations(&[*rid])?.into_iter().next().map(|a| a.1).unwrap_or_default();
            if act.events.is_empty() {
                act.record(m.recorded_at, Use::Creation);
            }
            decay::record_use(txn, &m, act, Use::Used, now, pinned.contains(rid))?;
        }
    }
    Ok(affected)
}

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: FeedbackInput = decode_input(input)?;
    ctx.set_input(&input);
    if input.refs.is_empty() || input.refs.len() > MAX_REFS {
        return Err(ApiError::invalid("refs", "feedback names 1 to 50 memories"));
    }
    let verdict = UseVerdict::try_from(input.verdict)
        .ok()
        .filter(|v| *v != UseVerdict::Unspecified)
        .ok_or_else(|| ApiError::invalid("verdict", "helpful, harmful or irrelevant"))?;
    if input.weight.is_some_and(|w| !(w == 1.0 || w == 0.25)) {
        return Err(ApiError::invalid("weight", "weight is 1.0 or 0.25"));
    }
    let store = ctx.store()?.clone();
    let mut rids = Vec::new();
    {
        let txn = store.read()?;
        for (i, r) in input.refs.iter().enumerate() {
            rids.push(resolve(txn.as_ref(), r, &format!("refs[{i}]"))?.rid);
        }
    }
    rids.dedup();
    let now = ctx.now;
    let helpful = verdict == UseVerdict::Helpful;
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        let affected = apply_verdict(txn, &rids, helpful, now)?;
        Ok(Done {
            data: FeedbackOutput {
                applied: affected.len() as u32,
            }
            .encode_to_vec(),
            affected,
        })
    })?;
    let out = applied.output(revision);
    Ok(out)
}
