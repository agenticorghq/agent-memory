//! `feedback {refs, verdict, weight?, query?, scope?}` (interfaces §8.14): a use event for the refs
//! a person or the agent found helpful (model §6.1: "used", weight 1.0, retrieval practice).
//! Harmful and irrelevant verdicts add no activation. C2: helpful and harmful verdicts rate the
//! preferences and lessons they name (the utility model, recall §11); `weight` 0.25 is "shown,
//! not used".
//!
//! F1: a harmful or irrelevant verdict leaves a feedback mark on each memory, for questions like
//! `query` or for any question, which demotes it in recall (`model::feedback`); a helpful verdict
//! deletes the memory's marks.

use agent_memory_proto::v1::{FeedbackInput, FeedbackOutput, FeedbackScope, UseVerdict};
use prost::Message;

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::activation::Use;
use crate::model::feedback::{self as marks, FeedbackMark, MarkVerdict};
use crate::pipeline::decay;
use crate::runtime::lanes::Priority;
use crate::storage::{MemRid, Millis, WriteTxn};
use crate::write::intake::resolve;

/// Refs per call.
pub const MAX_REFS: usize = 50;

/// What a verdict does beyond activation (F1): a helpful one clears the memories' marks, a harmful
/// or irrelevant one leaves a mark (`terms` empty: for any question).
#[derive(Debug, Clone)]
pub(crate) enum Marking {
    Clear,
    Mark { verdict: MarkVerdict, any: bool, terms: Vec<u64> },
}

/// A verdict on memories: a helpful one is a use event (model §6.1: "used", weight 1.0) and clears
/// their feedback marks; a harmful or irrelevant one adds no activation and leaves a mark. Returns
/// the ids of the memories that exist (the resident index learns of a tier change through
/// `Done.affected`).
pub(crate) fn apply_verdict(
    txn: &mut dyn WriteTxn,
    rids: &[MemRid],
    helpful: bool,
    marking: &Marking,
    weight: f64,
    now: Millis,
) -> Result<Vec<String>, ApiError> {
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
        match marking {
            Marking::Clear => {
                txn.clear_feedback_marks(&[*rid])?;
            }
            Marking::Mark { verdict, any, terms } => txn.put_feedback_marks(&[FeedbackMark {
                memory: *rid,
                verdict: *verdict,
                any: *any,
                terms: terms.clone(),
                at: now,
            }])?,
        }
    }
    // C2: a helpful or harmful verdict rates the preferences and lessons among them; an
    // irrelevant one only marks (recall §11: recorded for evaluation, no utility evidence).
    match marking {
        Marking::Clear => {
            crate::write::utility::rate(txn, rids, true, weight, now)?;
        }
        Marking::Mark {
            verdict: MarkVerdict::Harmful,
            ..
        } => {
            crate::write::utility::rate(txn, rids, false, weight, now)?;
        }
        Marking::Mark { .. } => {}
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
    if input.query.as_ref().is_some_and(|q| q.len() > 4 * marks::MAX_QUERY_BYTES) {
        return Err(ApiError::invalid("query", "query holds at most 4,000 bytes"));
    }
    let scope = FeedbackScope::try_from(input.scope).unwrap_or(FeedbackScope::Unspecified);
    let query = input.query.as_deref().map(str::trim).filter(|q| !q.is_empty());
    let marking = match verdict {
        UseVerdict::Helpful => {
            if query.is_some() || scope != FeedbackScope::Unspecified {
                return Err(ApiError::invalid("scope", "a helpful verdict takes no query or scope"));
            }
            Marking::Clear
        }
        _ => {
            let verdict = if verdict == UseVerdict::Harmful {
                MarkVerdict::Harmful
            } else {
                MarkVerdict::Irrelevant
            };
            match (scope, query) {
                (FeedbackScope::Any, _) | (FeedbackScope::Unspecified, None) => Marking::Mark {
                    verdict,
                    any: true,
                    terms: vec![],
                },
                (FeedbackScope::Query, None) => return Err(ApiError::invalid("query", "scope query needs the query")),
                (_, Some(q)) => {
                    let terms = marks::query_terms(q);
                    if terms.is_empty() {
                        return Err(ApiError::invalid("query", "the query has no content words"));
                    }
                    Marking::Mark {
                        verdict,
                        any: false,
                        terms,
                    }
                }
            }
        }
    };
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
    let weight = f64::from(input.weight.unwrap_or(1.0));
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        let affected = apply_verdict(txn, &rids, helpful, &marking, weight, now)?;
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
