//! Query embedding and exact rescoring for the vector branch.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use super::trace;
use crate::dispatch::{Caller, CallerRole, Ctx, Effective};
use crate::error::ApiError;
use crate::ports::{EmbedError, EmbedderState, EmbeddingSpaceSpec, Purpose};
use crate::runtime::codes::VectorQuery;
use crate::runtime::query_pool::{QueryCacheTicket, QueryHandle};
use crate::storage::*;

/// The vector branch of one recall (recall §3.5): the query embedding in flight on the query
/// pool, or why there is none. A late embedding can fill the per-store cache while its
/// generation stays current.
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

    /// Only a cold query submits a worker job. A cache hit already has its answer.
    pub(super) fn submitted(&self) -> bool {
        self.timing.is_some()
    }

    /// A worker may signal its result just as the timed wait expires. Only carry a completed
    /// preparation into the evidence snapshot if the job finished by the original cutoff.
    pub(super) fn wait_for_preparation(&self, cutoff: Instant) -> Embedded {
        let result = embedded(self, cutoff);
        let ended = self.timing.as_ref().and_then(|t| t.ended.lock().ok().and_then(|e| *e));
        if ended.is_some_and(|end| end > cutoff) {
            return Embedded::NotYet;
        }
        result
    }

    pub(super) fn abandon(&mut self) {
        if let Some(h) = self.handle.take() {
            h.abandon();
        }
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
fn start_vector(
    ctx: &Ctx,
    txn: &dyn ReadTxn,
    query: &str,
    epoch: Option<u64>,
    ticket: Option<&QueryCacheTicket>,
    degraded: &mut Vec<String>,
) -> Result<VectorBranch, ApiError> {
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
    let store_id = ctx.store()?.id();
    let spec = e.space();
    let spaces = txn.spaces()?;
    let Some(space) = spec.resolve_space_name(&spaces) else {
        degraded.push("vector_unavailable".into());
        return Ok(VectorBranch::off());
    };
    let cap = ctx.engine.recall_config().query_embed_max_tokens;
    let cut_started = Instant::now();
    let cut = e.query_cut(query, cap);
    let cut_us = trace::us(cut_started.elapsed());
    let admission = ticket.map(|ticket| {
        (
            ticket,
            query_cache_key(ctx.caller, ctx.grant.role, store_id, epoch, spec, &space, cap, &cut.key),
        )
    });
    let cached = admission.and_then(|(ticket, key)| ctx.engine.query_vectors.lock().ok()?.get_current(ticket, &agent, key));
    if let Some(v) = cached {
        return Ok(VectorBranch {
            handle: Some(QueryHandle::ready(v)),
            space,
            timing: None,
            cut_us,
        });
    }
    let (e, cache) = (e.clone(), ctx.engine.query_vectors.clone());
    let admission = admission.map(|(ticket, key)| (ticket.clone(), key));
    let timing = trace::EmbedTiming::new();
    let job_timing = timing.clone();
    let handle = ctx.engine.query_pool.submit(move || {
        if let Ok(mut b) = job_timing.begun.lock() {
            *b = Some(Instant::now());
        }
        let _end = EndOnDrop(job_timing);
        let mut vs = e.embed(Purpose::Query, &[cut.text.as_str()])?;
        let v = vs.pop().ok_or_else(|| EmbedError("the embedder returned no vector".into()))?;
        if let Some((ticket, key)) = admission {
            if let Ok(mut c) = cache.lock() {
                c.insert_current(&ticket, &agent, key, &v);
            }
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

#[allow(clippy::too_many_arguments)]
fn query_cache_key(
    caller: &Caller,
    effective: Effective,
    store_id: &str,
    epoch: Option<u64>,
    spec: &EmbeddingSpaceSpec,
    space: &str,
    cap: usize,
    cut_key: &str,
) -> blake3::Hash {
    let mut hash = blake3::Hasher::new_derive_key("agent-memory query embedding cache v1");
    let role = match caller.role {
        CallerRole::Anonymous => 0,
        CallerRole::Agent => 1,
        CallerRole::Admin => 2,
    };
    let effective = match effective {
        Effective::Agent => 0,
        Effective::Admin => 1,
    };
    hash.update(&[role, effective, u8::from(epoch.is_some())]);
    hash.update(blake3::hash(caller.credential.as_bytes()).as_bytes());
    hash.update(&epoch.unwrap_or_default().to_le_bytes());
    hash.update(&(cap as u64).to_le_bytes());
    hash.update(&spec.max_tokens.to_le_bytes());
    for field in [store_id, space, &spec.weights_hash, &spec.pooling, &spec.query_prefix, cut_key] {
        hash.update(&(field.len() as u64).to_le_bytes());
        hash.update(field.as_bytes());
    }
    hash.finalize()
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
#[allow(clippy::too_many_arguments)]
pub(super) fn begin_vector(
    ctx: &Ctx,
    txn: &dyn ReadTxn,
    wanted: bool,
    historical: bool,
    query: &str,
    epoch: Option<u64>,
    ticket: Option<&QueryCacheTicket>,
    degraded: &mut Vec<String>,
) -> Result<VectorBranch, ApiError> {
    if wanted && !query.trim().is_empty() {
        if historical {
            degraded.push("vector_as_of".to_string());
        } else {
            return start_vector(ctx, txn, query, epoch, ticket, degraded);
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

/// The memories that the vectors found, each with its cosine, and those of them whose aside key was the closer one.
type VectorHits = (Vec<(MemRid, f64)>, HashSet<MemRid>);

/// The vector generator over the query vector: up to `sizes.1` memory rids by exact cosine, from
/// the code candidates of a `sizes.0`-deep search (the generator size; round 47).
pub(super) fn vector_search(
    ctx: &Ctx,
    txn: &dyn ReadTxn,
    f: &MemoryFilter,
    space: &str,
    v: &[f32],
    sizes: (usize, usize),
) -> Result<Result<VectorHits, &'static str>, ApiError> {
    let agent = ctx.agent()?.clone();
    let q = VectorQuery {
        space,
        vector: v,
        k: sizes.1,
        filter: f,
        // What was told once and not used for months is cold, and still what memory knows (AM-ADR-173).
        deep: true,
        // A deeper list (round 47) reads no more code candidates than the generator size does.
        max_candidates: sizes.0.saturating_mul(crate::runtime::codes::CODE_CANDIDATES),
    };
    Ok(match ctx.engine.codes.search_keys(&agent, txn, &q)? {
        Some(hits) => Ok((
            hits.iter().map(|h| (h.memory, f64::from(h.cosine))).collect(),
            hits.iter().filter(|h| h.by_aside).map(|h| h.memory).collect(),
        )),
        None => Err("vector_unavailable"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::Embedder;

    struct CutEmbedder(EmbeddingSpaceSpec);

    impl Embedder for CutEmbedder {
        fn space(&self) -> &EmbeddingSpaceSpec {
            &self.0
        }

        fn max_batch(&self) -> usize {
            1
        }

        fn state(&self) -> EmbedderState {
            EmbedderState::Ready
        }

        fn embed(&self, _: Purpose, _: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
            unreachable!("this test checks the input cut and its key")
        }
    }

    #[test]
    fn query_keys_scope_the_existing_cut_reuse() {
        let embedder = CutEmbedder(EmbeddingSpaceSpec {
            model: "model".into(),
            weights_hash: "abcdef12345600".into(),
            dims: 2,
            pooling: "mean".into(),
            query_prefix: "".into(),
            doc_prefix: "".into(),
            max_tokens: 512,
            code_center: vec![0.0, 0.0],
        });
        let a = Caller::agent("agent", "device");
        let other = Caller::agent("agent", "other-device");
        let admin = Caller::admin("device");
        let spec = embedder.space();
        let space = spec.space_name();
        let cut = embedder.query_cut("shared prefix suffix", 2);
        let key = query_cache_key(&a, Effective::Agent, "store", None, spec, &space, 2, &cut.key);
        let same_prefix = embedder.query_cut("shared prefix different suffix", 2);
        assert_eq!(
            key,
            query_cache_key(&a, Effective::Agent, "store", None, spec, &space, 2, &same_prefix.key)
        );

        let different_cut = embedder.query_cut("different prefix suffix", 2);
        let mut other_weights = spec.clone();
        other_weights.weights_hash = "abcdef12345601".into();
        assert_eq!(space, other_weights.space_name());
        for different in [
            query_cache_key(&a, Effective::Agent, "replacement", None, spec, &space, 2, &cut.key),
            query_cache_key(&other, Effective::Agent, "store", None, spec, &space, 2, &cut.key),
            query_cache_key(&admin, Effective::Agent, "store", None, spec, &space, 2, &cut.key),
            query_cache_key(&admin, Effective::Admin, "store", None, spec, &space, 2, &cut.key),
            query_cache_key(&a, Effective::Agent, "store", Some(0), spec, &space, 2, &cut.key),
            query_cache_key(&a, Effective::Agent, "store", Some(1), spec, &space, 2, &cut.key),
            query_cache_key(&a, Effective::Agent, "store", None, spec, "other space", 2, &cut.key),
            query_cache_key(&a, Effective::Agent, "store", None, &other_weights, &space, 2, &cut.key),
            query_cache_key(&a, Effective::Agent, "store", None, spec, &space, 3, &cut.key),
            query_cache_key(&a, Effective::Agent, "store", None, spec, &space, 2, &different_cut.key),
        ] {
            assert_ne!(key, different);
        }
    }
}
