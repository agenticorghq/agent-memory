//! Stage encode (ingestion §6): embeds the gist (document purpose, in batches, outside any write
//! transaction) and writes the canonical vector (`memory_vectors`, f32) with its centred code
//! (`memory_codes`) in the active space; the resident code index is updated after the commit.
//!
//! Without a ready embedder (none configured, still loading, failed) encode completes without a
//! vector and flags the memory with a `reembed` job (ingestion §3.2), so the pipeline never
//! blocks on the model; `reembed` jobs are claimed only while the embedder is ready and add the
//! vector without changing the stage. A result computed on an older `row_version` is discarded and
//! the job re-enqueued (ingestion §5).
//!
//! Mention spotting with the entity dictionary and the novelty signal arrive with appraisal (P1b).

use std::collections::HashMap;

use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::enums::Stage;
use crate::ports::{EmbedderState, EmbeddingSpaceSpec, Purpose};
use crate::storage::*;

use super::{jobs, StageCtx};

/// A vector computed on a snapshot, with the `row_version` it was computed on.
pub struct Plan {
    pub row_version: u64,
    pub vector: Option<Vec<f32>>,
}

/// The embedder's space, when it is ready.
pub fn space_spec(engine: &Engine) -> Option<EmbeddingSpaceSpec> {
    let e = engine.embedder.as_ref()?;
    (e.state() == EmbedderState::Ready).then(|| e.space().clone())
}

/// Reads the targets of the round's encode and reembed jobs from a snapshot and embeds their
/// gists in batches; a failure leaves the plan without a vector.
pub fn plan(engine: &Engine, store: &dyn Store, leases: &[Lease]) -> Result<HashMap<JobRid, Plan>, ApiError> {
    let wanted: Vec<(JobRid, MemRid)> = leases
        .iter()
        .filter(|l| matches!(l.kind, JobKind::Encode | JobKind::Reembed))
        .filter_map(|l| jobs::parse_target(&l.target).map(|r| (l.job, r)))
        .collect();
    if wanted.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = {
        let snap = store.read()?;
        snap.memories(&wanted.iter().map(|w| w.1).collect::<Vec<_>>())?
    };
    let by_rid: HashMap<MemRid, &Memory> = rows.iter().map(|m| (m.rid, m)).collect();
    let mut vectors: HashMap<MemRid, Vec<f32>> = HashMap::new();
    if let (Some(e), Some(_)) = (engine.embedder.as_ref(), space_spec(engine)) {
        let texts: Vec<(MemRid, &str)> = rows.iter().map(|m| (m.rid, m.text.as_str())).collect();
        // Batches of at most 32 gists, and at most `embedding.background_threads` of them being
        // embedded at once across the pipeline workers (ingestion §3.3).
        for chunk in texts.chunks(e.max_batch().clamp(1, 32)) {
            let batch: Vec<&str> = chunk.iter().map(|x| x.1).collect();
            let _gate = engine.embed_gate.enter();
            if let Ok(vs) = e.embed(Purpose::Document, &batch) {
                for ((rid, _), v) in chunk.iter().zip(vs) {
                    vectors.insert(*rid, v);
                }
            }
        }
    }
    Ok(wanted
        .into_iter()
        .filter_map(|(job, rid)| {
            let m = by_rid.get(&rid)?;
            Some((
                job,
                Plan {
                    row_version: m.row_version,
                    vector: vectors.remove(&rid),
                },
            ))
        })
        .collect())
}

/// The active space of the embedder in this store, created on first use.
fn space_id(txn: &mut dyn WriteTxn, spec: &EmbeddingSpaceSpec, now: Millis) -> Result<SpaceId, ApiError> {
    Ok(txn.put_space(&EmbeddingSpace {
        id: 0,
        name: spec.space_name(),
        model: spec.model.clone(),
        weights_hash: spec.weights_hash.clone(),
        dims: spec.dims,
        pooling: spec.pooling.clone(),
        query_prefix: spec.query_prefix.clone(),
        doc_prefix: spec.doc_prefix.clone(),
        max_tokens: spec.max_tokens,
        code_center: spec.code_center.clone(),
        center_hash: crate::model::vectors::center_hash(&spec.code_center),
        state: SpaceState::Active,
        created_at: now,
    })?)
}

/// A vector row added by a commit, for the resident code index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    pub space: String,
    pub memory: MemRid,
    pub row: CodeRow,
}

/// Applies an encode or reembed job; returns the code rows to add to the resident index.
pub fn apply(
    txn: &mut dyn WriteTxn,
    lease: &Lease,
    plan: Option<&Plan>,
    spec: Option<&EmbeddingSpaceSpec>,
    ctx: &StageCtx,
) -> Result<Vec<Added>, ApiError> {
    let Some(m) = jobs::target_memory(txn, lease)? else {
        return Ok(vec![]);
    };
    let reembed = lease.kind == JobKind::Reembed;
    if !reembed && m.stage >= Stage::Encoded {
        return Ok(vec![]);
    }
    if plan.is_some_and(|p| p.row_version != m.row_version) {
        // Computed on an older version: discard, and run again behind this job.
        txn.enqueue(&[jobs::new_job_for(lease.kind, &m, ctx.now)])?;
        return Ok(vec![]);
    }
    let mut added = Vec::new();
    match (plan.and_then(|p| p.vector.as_ref()), spec) {
        (Some(v), Some(spec)) if v.len() == spec.dims as usize => {
            let space = space_id(txn, spec, ctx.now)?;
            let code = centred_code(v, &spec.code_center);
            let rids = txn.put_vectors(
                space,
                &[VectorWrite {
                    memory: m.rid,
                    vec: v.clone(),
                    code: code.clone(),
                }],
            )?;
            if let Some(rid) = rids.first() {
                added.push(Added {
                    space: spec.space_name(),
                    memory: m.rid,
                    row: CodeRow {
                        rid: *rid,
                        code,
                        flags: code_flags(m.tier, m.status, m.valid_to.is_some()),
                    },
                });
            }
        }
        _ if reembed => return Err(ApiError::internal("the embedder produced no vector")),
        // SPEC: ingestion §3.2 "flags the memory" without naming the flag; E1a's flag is the
        // pending `reembed` job (kind 11) itself, claimed only while the embedder is ready.
        _ => txn.enqueue(&[jobs::new_job_for(JobKind::Reembed, &m, ctx.now)])?,
    }
    if !reembed {
        jobs::advance(txn, &m, Stage::Encoded, ctx.now)?;
    }
    Ok(added)
}
