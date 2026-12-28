//! Admission to Recall. Bound the request, then acquire the one snapshot that supplies evidence.
//! A cold query may release its initial reader during vector preparation.

use std::time::{Duration, Instant};

use agent_memory_proto::v1::RecallInput;

use super::vector::{begin_vector, Embedded, VectorBranch};
use super::{trace, DEFAULT_K, DEFAULT_MAX_TOKENS, MAX_ABOUT, MAX_K, MAX_MAX_TOKENS, MAX_QUERY};
use crate::dispatch::Ctx;
use crate::error::ApiError;
use crate::model::enums::Kind;
use crate::storage::{ReadTxn, Store};

/// How long a Recall waits for its turn when the agent's other Recalls hold all their slots, unless the
/// call's own deadline comes first. A late answer serves the agent better than a refusal.
const RECALL_WAIT: Duration = Duration::from_secs(1);

pub(super) fn validate(input: &RecallInput, query: &str) -> Result<(u32, u32, Vec<Kind>), ApiError> {
    if query.len() > MAX_QUERY {
        return Err(ApiError::invalid("query", "query is at most 2,000 bytes"));
    }
    if query.trim().is_empty() && input.about.is_empty() {
        return Err(ApiError::invalid("query", "recall needs a query or about"));
    }
    if input.about.len() > MAX_ABOUT {
        return Err(ApiError::invalid("about", "about holds at most 32 entities"));
    }
    let max_tokens = input.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS);
    if max_tokens == 0 || max_tokens > MAX_MAX_TOKENS {
        return Err(ApiError::invalid("max_tokens", "max_tokens is 1 to 32,000"));
    }
    let k = input.k.unwrap_or(DEFAULT_K);
    if k == 0 || k > MAX_K {
        return Err(ApiError::invalid("k", "k is 1 to 200"));
    }
    if let Some(ratio) = input.min_score_ratio {
        if !(ratio.is_finite() && (0.0..=1.0).contains(&ratio)) {
            return Err(ApiError::invalid("min_score_ratio", "min_score_ratio must be between 0.0 and 1.0"));
        }
    }
    let mut kinds = Vec::new();
    for (i, w) in input.kinds.iter().enumerate() {
        kinds.push(Kind::from_wire(*w).ok_or_else(|| ApiError::invalid(format!("kinds[{i}]"), "unknown kind"))?);
    }
    Ok((max_tokens, k, kinds))
}

/// `deadline_exceeded` when an explicit `deadline_ms` has passed.
pub(super) fn check_deadline(hard: Option<Instant>) -> Result<(), ApiError> {
    if hard.is_some_and(|h| Instant::now() > h) {
        return Err(ApiError::new(
            agent_memory_proto::v1::ErrorCode::DeadlineExceeded,
            "the lexical or graph generator was not done by the call's deadline",
        ));
    }
    Ok(())
}

fn checkout_recall<'s>(
    store: &'s dyn Store,
    remaining: &mut Duration,
    hard: Option<Instant>,
) -> Result<(Box<dyn ReadTxn + 's>, bool), ApiError> {
    let started = Instant::now();
    let deadline_error = || {
        ApiError::new(
            agent_memory_proto::v1::ErrorCode::DeadlineExceeded,
            "recall could not acquire its evidence snapshot by the call's deadline",
        )
    };
    if hard.is_some_and(|h| started >= h) {
        return Err(deadline_error());
    }
    let wait = hard.map_or(*remaining, |h| (*remaining).min(h.saturating_duration_since(started)));
    let result = store.read_recall_with_wait(wait);
    let acquired = Instant::now();
    *remaining = remaining.saturating_sub(acquired.duration_since(started));
    if hard.is_some_and(|h| acquired >= h) {
        return Err(deadline_error());
    }
    Ok(result?)
}

pub(super) struct Admission<'s> {
    pub snapshot: Box<dyn ReadTxn + 's>,
    pub acquired: Option<Instant>,
    /// None means no split. Some(None) means the first snapshot had no privacy epoch.
    pub admitted_epoch: Option<Option<u64>>,
    pub split_budget: Option<Duration>,
    pub vb: VectorBranch,
    pub vb_started: bool,
    pub prepared: Option<Embedded>,
    pub degraded: Vec<String>,
    pub tr: trace::RecallTrace,
}

pub(super) fn acquire<'s>(
    ctx: &Ctx,
    store: &'s dyn Store,
    query: &str,
    can_prepare: bool,
    split_budget: Option<Duration>,
    cutoff: Instant,
    hard: Option<Instant>,
) -> Result<Admission<'s>, ApiError> {
    let tracing = ctx.engine.recall_trace_on();
    let mut tr = trace::RecallTrace::default();
    let mut degraded: Vec<String> = Vec::new();
    let mut vb = VectorBranch::off();
    let mut vb_started = false;
    let mut prepared = None;
    let mut admitted_epoch = None;
    let mut split = split_budget.is_some();
    let mut remaining = split_budget.unwrap_or(RECALL_WAIT);
    let checkout = tracing.then(Instant::now);
    let (mut snapshot, pressured) = checkout_recall(store, &mut remaining, hard)?;
    let mut acquired = tracing.then(Instant::now);
    if let (Some(checkout), Some(acquired)) = (checkout, acquired) {
        tr.reader_wait_us = trace::us(acquired.duration_since(checkout));
    }
    if can_prepare && (pressured || store.prefers_split_recall()) && Instant::now() < cutoff {
        let epoch = crate::model::forget::privacy_epoch(snapshot.as_ref())?;
        vb = begin_vector(
            ctx,
            snapshot.as_ref(),
            true,
            false,
            query,
            epoch,
            ctx.query_cache_ticket.as_ref(),
            &mut degraded,
        )?;
        vb_started = true;
        tr.pre_embed_us = trace::us(ctx.started.elapsed());
        if vb.submitted() {
            // The first snapshot admitted only the query job. Wait up to the original cutoff
            // outside it, then collect all evidence from the next snapshot.
            drop(snapshot);
            split = true;
            let released = Instant::now();
            if let Some(acquired) = acquired {
                tr.reader_hold_us = trace::us(released.duration_since(acquired));
            }
            match vb.wait_for_preparation(cutoff) {
                Embedded::NotYet => {
                    vb.abandon();
                    degraded.push("vector_late".to_string());
                    tr.late = true;
                }
                outcome => prepared = Some(outcome),
            }
            let checkout = Instant::now();
            tr.wait_us = trace::us(checkout.duration_since(released));
            snapshot = match checkout_recall(store, &mut remaining, hard) {
                Ok((snapshot, _)) => snapshot,
                Err(error) => {
                    vb.abandon();
                    return Err(error);
                }
            };
            acquired = tracing.then(Instant::now);
            if let Some(acquired) = acquired {
                tr.reader_wait_us += trace::us(acquired.duration_since(checkout));
            }
            admitted_epoch = Some(epoch);
        }
    }
    Ok(Admission {
        snapshot,
        acquired,
        admitted_epoch,
        split_budget: split.then_some(remaining),
        vb,
        vb_started,
        prepared,
        degraded,
        tr,
    })
}

pub(super) fn queue_side_effects(
    ctx: &Ctx,
    query: &str,
    historical: bool,
    memories: &[(crate::model::memory::Memory, f64)],
) -> Result<(), ApiError> {
    if ctx.meta.dry_run {
        return Ok(());
    }
    let scope = match (ctx.meta.trajectory.as_deref().filter(|t| !t.is_empty()), ctx.session_id()) {
        (Some(t), _) => Some(format!("t:{t}")),
        (None, Some(s)) => Some(format!("s:{s}")),
        (None, None) => None,
    };
    let mut effects: Vec<crate::runtime::side_effects::Effect> = Vec::new();
    if let Some(scope) = scope.filter(|_| !historical) {
        for (i, (m, _)) in memories.iter().enumerate() {
            effects.push(crate::runtime::side_effects::Effect::Exposure {
                scope: scope.clone(),
                rid: m.rid,
                rank: i as u32 + 1,
            });
        }
    }
    effects.push(crate::runtime::side_effects::Effect::Recalled {
        refs: memories.iter().take(20).map(|(m, _)| m.r#ref.clone()).collect(),
        query_hash: blake3::hash(query.as_bytes()).to_hex()[..16].to_string(),
        session: ctx.session_id(),
        at: ctx.now,
    });
    ctx.engine.side_effects.push(ctx.agent()?, effects);
    Ok(())
}
