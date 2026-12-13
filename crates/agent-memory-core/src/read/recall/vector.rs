//! Query embedding and exact rescoring for the vector branch.

use std::sync::Arc;
use std::time::Instant;

use super::trace;
use crate::dispatch::Ctx;
use crate::error::ApiError;
use crate::ports::{EmbedError, EmbedderState, Purpose};
use crate::runtime::codes::VectorQuery;
use crate::runtime::query_pool::QueryHandle;
use crate::storage::*;

/// The vector branch of one recall (recall §3.5): the query embedding in flight on the query
/// pool, or why there is none. The embedding is never cancelled: a late one finishes and fills
/// the per-store cache for the next identical query.
pub(super) struct VectorBranch {
    pub(super) handle: Option<Arc<QueryHandle>>,
    pub(super) space: String,
    /// The embedding job's own clock (instrumentation).
    pub(super) timing: Option<Arc<trace::EmbedTiming>>,
    pub(super) cut_us: u64,
}

impl VectorBranch {
    pub(super) fn off() -> Self {
        Self {
            handle: None,
            space: String::new(),
            timing: None,
            cut_us: 0,
        }
    }

    pub(super) fn active(&self) -> bool {
        self.handle.is_some()
    }
}

/// What waiting for the embedding gave.
pub(super) enum Embedded {
    Ready(Vec<f32>),
    /// The embedder failed (or the job was dropped): the vector branch is unavailable.
    Failed,
    /// Not done by the time asked.
    NotYet,
}

/// Starts the vector branch: a cache hit is ready at once; otherwise the embedding of the query's
/// first `query_embed_max_tokens` tokens is queued on the query pool.
fn start_vector(ctx: &Ctx, query: &str, degraded: &mut Vec<String>) -> Result<VectorBranch, ApiError> {
    let Some(e) = ctx.engine.embedder.as_ref() else {
        degraded.push("vector_unavailable".into());
        return Ok(VectorBranch::off());
    };
    match e.state() {
        EmbedderState::Ready => {}
        EmbedderState::Loading => {
            degraded.push("vector_loading".into());
            return Ok(VectorBranch::off());
        }
        EmbedderState::Downloading { .. } => {
            degraded.push("vector_downloading".into());
            return Ok(VectorBranch::off());
        }
        _ => {
            degraded.push("vector_unavailable".into());
            return Ok(VectorBranch::off());
        }
    }
    let agent = ctx.agent()?.clone();
    let space = e.space().space_name();
    let cut_started = Instant::now();
    let cut = e.query_cut(query, ctx.engine.recall_config().query_embed_max_tokens);
    let cut_us = trace::us(cut_started.elapsed());
    let key = format!("{space}\u{0}{}", cut.key);
    let cached = ctx.engine.query_vectors.lock().ok().and_then(|mut c| c.get(&agent, &key));
    if let Some(v) = cached {
        return Ok(VectorBranch {
            handle: Some(QueryHandle::ready(v)),
            space,
            timing: None,
            cut_us,
        });
    }
    let (e, cache) = (e.clone(), ctx.engine.query_vectors.clone());
    let timing = trace::EmbedTiming::new();
    let job_timing = timing.clone();
    let handle = ctx.engine.query_pool.submit(move || {
        if let Ok(mut b) = job_timing.begun.lock() {
            *b = Some(Instant::now());
        }
        let _end = EndOnDrop(job_timing);
        let mut vs = e.embed(Purpose::Query, &[cut.text.as_str()])?;
        let v = vs.pop().ok_or_else(|| EmbedError("the embedder returned no vector".into()))?;
        if let Ok(mut c) = cache.lock() {
            // At most 1,000 query vectors per store, the least recently used leaving first.
            c.insert(&agent, key, v.clone());
        }
        Ok(v)
    });
    Ok(VectorBranch {
        handle: Some(handle),
        space,
        timing: Some(timing),
        cut_us,
    })
}

/// Stamps the end of the embedding job whichever way it leaves.
struct EndOnDrop(Arc<trace::EmbedTiming>);

impl Drop for EndOnDrop {
    fn drop(&mut self) {
        if let Ok(mut e) = self.0.ended.lock() {
            *e = Some(Instant::now());
        }
    }
}

/// Starts the vector branch for this call, or records why there is none.
pub(super) fn begin_vector(
    ctx: &Ctx,
    wanted: bool,
    as_of: bool,
    query: &str,
    degraded: &mut Vec<String>,
) -> Result<VectorBranch, ApiError> {
    if wanted && !query.trim().is_empty() {
        if as_of {
            degraded.push("vector_as_of".to_string());
        } else {
            return start_vector(ctx, query, degraded);
        }
    }
    Ok(VectorBranch::off())
}

/// Waits for the embedding until `until` (`now` polls).
pub(super) fn embedded(b: &VectorBranch, until: Instant) -> Embedded {
    let Some(h) = &b.handle else { return Embedded::Failed };
    match h.wait_until(until) {
        Some(Ok(v)) => Embedded::Ready(v),
        Some(Err(_)) => Embedded::Failed,
        None => Embedded::NotYet,
    }
}

/// A vector hit: the memory and its cosine.
type VectorHit = (MemRid, f64);

/// The vector generator over the query vector: up to `sizes.1` memory rids by exact cosine, from
/// the code candidates of a `sizes.0`-deep search (the generator size; round 47).
pub(super) fn vector_search(
    ctx: &Ctx,
    txn: &dyn ReadTxn,
    f: &MemoryFilter,
    space: &str,
    v: &[f32],
    deep: bool,
    sizes: (usize, usize),
) -> Result<Result<Vec<VectorHit>, &'static str>, ApiError> {
    let agent = ctx.agent()?.clone();
    let q = VectorQuery {
        space,
        vector: v,
        k: sizes.1,
        filter: f,
        deep,
        // A deeper list (round 47) reads no more code candidates than the generator size does.
        max_candidates: sizes.0.saturating_mul(crate::runtime::codes::CODE_CANDIDATES),
    };
    Ok(match ctx.engine.codes.search_keys(&agent, txn, &q)? {
        Some(hits) => Ok(hits.into_iter().map(|h| (h.0, f64::from(h.1))).collect()),
        None => Err("vector_unavailable"),
    })
}
