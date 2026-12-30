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
//! Appraisal's inputs (P1b, ingestion §6): the plan also spots mentions in the gist and the first
//! 4 KiB of the detail (existing people, agents, services and repositories by exact name; a name two
//! nodes share is left to the link stage's explicit `about`), written as mention edges in the
//! applying transaction, and computes the memory's novelty, `1 − max cosine` to the current
//! memories (lexical overlap without a vector), written as the `novelty` signal.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::enums::Stage;
use crate::ports::{EmbedderState, EmbeddingSpaceSpec, Purpose};
use crate::read::lexical::{LexConfig, SnapshotSearch};
use crate::read::privacy::Privacy;
use crate::read::said_by::SaidBy;
use crate::read::setting::settings;
use crate::storage::*;

use super::{jobs, StageCtx};

/// A vector computed on a snapshot, with the `row_version` it was computed on.
pub struct Plan {
    pub row_version: u64,
    pub vector: Option<Vec<f32>>,
    /// The aside key's vector: what the assistant said with what it was about, or else a gist of two sentences or
    /// more without its first one (`aside_text`, recall §3.1).
    pub aside: Option<Vec<f32>>,
    /// `1 − max similarity` to the current memories, `None` when there was nothing to compare.
    pub novelty: Option<f32>,
    /// Existing nodes the gist or the detail names.
    pub spotted: Vec<NodeRid>,
}

/// Bytes of the detail that are spotted (ingestion §6).
const SPOT_DETAIL_BYTES: usize = 4096;

/// Words of three characters or more, lower-cased: the lexical overlap's unit.
fn words(t: &str) -> std::collections::HashSet<String> {
    t.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3)
        .map(str::to_lowercase)
        .collect()
}

/// Novelty without a vector: one minus the best word overlap (Jaccard) with the top lexical hits.
fn lexical_novelty(search: &mut SnapshotSearch<'_>, now: Millis, m: &Memory) -> Option<f32> {
    let f = MemoryFilter::current(now);
    let hits = search.search(&f, &m.text, 4, &LexConfig::default()).ok()?;
    let mine = words(&m.text);
    if mine.is_empty() {
        return None;
    }
    let best = hits
        .hits
        .iter()
        .filter(|(h, _)| h.rid != m.rid)
        .map(|(h, _)| {
            let theirs = words(&h.text);
            let inter = mine.intersection(&theirs).count() as f32;
            inter / (mine.len() + theirs.len()).saturating_sub(inter as usize).max(1) as f32
        })
        .fold(0.0f32, f32::max);
    Some((1.0 - best.min(1.0)).clamp(0.0, 1.0))
}

/// Existing, unambiguous, non-concept nodes named in the gist or the first 4 KiB of the detail.
fn spot_nodes(snap: &dyn ReadTxn, m: &Memory) -> Vec<NodeRid> {
    let mut texts = vec![m.text.clone()];
    if m.has_detail {
        if let Ok(d) = snap.details(&[m.rid]) {
            if let Some((_, d)) = d.into_iter().next() {
                let mut end = d.len().min(SPOT_DETAIL_BYTES);
                while !d.is_char_boundary(end) {
                    end -= 1;
                }
                texts.push(d[..end].to_string());
            }
        }
    }
    let mut out: Vec<NodeRid> = Vec::new();
    for t in &texts {
        for s in crate::read::entities::spot(snap, t).unwrap_or_default() {
            if s.weight >= 0.7 && !s.node.is_self && s.node.kind != "concept" && !out.contains(&s.node.rid) {
                out.push(s.node.rid);
            }
        }
    }
    out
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
    let (rows, said_by, settings) = {
        let snap = store.read()?;
        let rids: Vec<MemRid> = wanted.iter().map(|w| w.1).collect();
        let rows = snap.memories(&rids)?;
        let scope = EpisodeEvidenceScope {
            effective_at: Millis::MAX,
            knowledge_revision: snap.knowledge_revision()?,
            include_untrusted: false,
        };
        let settings = settings(
            snap.as_ref(),
            &rows.iter().collect::<Vec<_>>(),
            scope,
            &Privacy::load(snap.as_ref())?,
        )?;
        (rows, SaidBy::load(snap.as_ref(), &rids)?, settings)
    };
    let by_rid: HashMap<MemRid, &Memory> = rows.iter().map(|m| (m.rid, m)).collect();
    let mut vectors: HashMap<MemRid, Vec<f32>> = HashMap::new();
    let mut asides: HashMap<MemRid, Vec<f32>> = HashMap::new();
    if let (Some(e), Some(_)) = (engine.embedder.as_ref(), space_spec(engine)) {
        // The gists, then the aside keys (flagged), embedded in the same batches.
        let aside: Vec<(MemRid, String)> = if engine.cfg.aside_keys {
            rows.iter()
                .filter_map(|m| {
                    let around = settings.get(&m.rid).and_then(|s| s.around(&m.text));
                    let text = around.or_else(|| crate::model::vectors::aside_text(&m.text))?;
                    Some((m.rid, text))
                })
                .collect()
        } else {
            vec![]
        };
        let voices: Vec<Cow<str>> = rows.iter().map(|m| said_by.voice(m)).collect();
        let texts: Vec<(MemRid, &str, bool)> = rows
            .iter()
            .zip(&voices)
            .map(|(m, voice)| (m.rid, voice.as_ref(), false))
            .chain(aside.iter().map(|(r, t)| (*r, t.as_str(), true)))
            .collect();
        // Batches of at most 32 gists, and at most `embedding.background_threads` of them being
        // embedded at once across the pipeline workers (ingestion §3.3).
        for chunk in texts.chunks(e.max_batch().clamp(1, 32)) {
            let batch: Vec<&str> = chunk.iter().map(|x| x.1).collect();
            let _gate = engine.embed_gate.enter();
            if let Ok(vs) = e.embed(Purpose::Document, &batch) {
                for ((rid, _, is_aside), v) in chunk.iter().zip(vs) {
                    if *is_aside {
                        asides.insert(*rid, v);
                    } else {
                        vectors.insert(*rid, v);
                    }
                }
            }
        }
    }
    // Novelty and spotting read a fresh snapshot, still outside any write transaction.
    let snap = store.read()?;
    let mut lexical = SnapshotSearch::new(snap.as_ref());
    let now = engine.now();
    let encoding: std::collections::HashSet<JobRid> = leases.iter().filter(|l| l.kind == JobKind::Encode).map(|l| l.job).collect();
    let spec = space_spec(engine);
    let active_space = spec.as_ref().and_then(|s| {
        snap.spaces()
            .ok()
            .and_then(|spaces| s.find_space(&spaces, false).map(|x| x.name.clone()))
    });
    Ok(wanted
        .into_iter()
        .filter_map(|(job, rid)| {
            let m = by_rid.get(&rid)?;
            let vector = vectors.remove(&rid);
            let aside = asides.remove(&rid);
            let (mut novelty, mut spotted) = (None, vec![]);
            if encoding.contains(&job) {
                spotted = spot_nodes(snap.as_ref(), m);
                if let (Some(v), Some(space_name)) = (vector.as_ref(), active_space.as_deref()) {
                    let f = MemoryFilter::current(now);
                    let q = crate::runtime::codes::VectorQuery {
                        space: space_name,
                        vector: v,
                        k: 2,
                        filter: &f,
                        deep: false,
                        max_candidates: 0,
                    };
                    if let Ok(Some(hits)) = engine.codes.search(store.agent(), snap.as_ref(), &q) {
                        let best = hits.iter().filter(|h| h.0 != m.rid).map(|h| h.1).fold(0.0f32, f32::max);
                        novelty = Some((1.0 - best).clamp(0.0, 1.0));
                    }
                }
                if novelty.is_none() {
                    novelty = lexical_novelty(&mut lexical, now, m).or(Some(1.0));
                }
            }
            Some((
                job,
                Plan {
                    row_version: m.row_version,
                    vector,
                    aside,
                    novelty,
                    spotted,
                },
            ))
        })
        .collect())
}

fn put_space_with_center(
    txn: &mut dyn WriteTxn,
    spec: &EmbeddingSpaceSpec,
    name: String,
    code_center: &[f32],
    now: Millis,
) -> Result<SpaceId, ApiError> {
    Ok(txn.put_space(&EmbeddingSpace {
        id: 0,
        name,
        model: spec.model.clone(),
        weights_hash: spec.weights_hash.clone(),
        dims: spec.dims,
        pooling: spec.pooling.clone(),
        query_prefix: spec.query_prefix.clone(),
        doc_prefix: spec.doc_prefix.clone(),
        max_tokens: spec.max_tokens,
        code_center: code_center.to_vec(),
        center_hash: crate::model::vectors::center_hash(code_center),
        state: SpaceState::Active,
        created_at: now,
    })?)
}

/// Resolves the bank's active main space for `spec` (reusing any existing space of the same model
/// and its stored `code_center`), matching an existing `#aside` space's base name and centre when
/// only `#aside` is present, or creating a new space with `spec`'s centre on first use.
fn resolve_or_create_main_space(
    txn: &mut dyn WriteTxn,
    spec: &EmbeddingSpaceSpec,
    now: Millis,
) -> Result<(SpaceId, String, Vec<f32>), ApiError> {
    let spaces = txn.spaces()?;
    if let Some(existing) = spec.find_space(&spaces, false) {
        return Ok((existing.id, existing.name.clone(), existing.code_center.clone()));
    }
    let (name, center) = match spec.find_space(&spaces, true).and_then(|aside| {
        aside
            .name
            .strip_suffix(crate::model::vectors::ASIDE_SUFFIX)
            .map(|base| (base.to_string(), aside.code_center.clone()))
    }) {
        Some(pair) => pair,
        None => (spec.space_name(), spec.code_center.clone()),
    };
    let id = put_space_with_center(txn, spec, name.clone(), &center, now)?;
    Ok((id, name, center))
}

/// Resolves the bank's active `#aside` space for `spec`, matching the main space's name and centre
/// when an existing main space is already present.
fn resolve_or_create_aside_space(
    txn: &mut dyn WriteTxn,
    spec: &EmbeddingSpaceSpec,
    now: Millis,
) -> Result<(SpaceId, String, Vec<f32>), ApiError> {
    let spaces = txn.spaces()?;
    if let Some(existing) = spec.find_space(&spaces, true) {
        return Ok((existing.id, existing.name.clone(), existing.code_center.clone()));
    }
    let (base_name, base_center) = match spec.find_space(&spaces, false) {
        Some(main) => (main.name.clone(), main.code_center.clone()),
        None => (spec.space_name(), spec.code_center.clone()),
    };
    let name = format!("{base_name}{}", crate::model::vectors::ASIDE_SUFFIX);
    let id = put_space_with_center(txn, spec, name.clone(), &base_center, now)?;
    Ok((id, name, base_center))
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
            let (space, space_name, center) = resolve_or_create_main_space(txn, spec, ctx.now)?;
            let code = centred_code(v, &center);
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
                    space: space_name,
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
    if let (Some(v), Some(spec)) = (plan.and_then(|p| p.aside.as_ref()), spec) {
        if v.len() == spec.dims as usize {
            let (space, name, center) = resolve_or_create_aside_space(txn, spec, ctx.now)?;
            let code = centred_code(v, &center);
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
                    space: name,
                    memory: m.rid,
                    row: CodeRow {
                        rid: *rid,
                        code,
                        flags: code_flags(m.tier, m.status, m.valid_to.is_some()),
                    },
                });
            }
        }
    }
    if !reembed {
        if let Some(p) = plan {
            if let Some(n) = p.novelty.filter(|n| *n > 0.0) {
                txn.put_signals(&[SignalWrite {
                    memory: m.rid,
                    channel: "novelty".into(),
                    value: n,
                    valence: None,
                    tags: vec![],
                    source_kind: "engine".into(),
                    source_trust: m.trust,
                    at: ctx.now,
                }])?;
            }
            spotted_mentions(txn, &m, &p.spotted)?;
        }
        jobs::advance(txn, &m, Stage::Encoded, ctx.now)?;
    }
    Ok(added)
}

/// Writes the spotted mentions (role `mention`) of nodes that still exist.
fn spotted_mentions(txn: &mut dyn WriteTxn, m: &Memory, spotted: &[NodeRid]) -> Result<(), ApiError> {
    if spotted.is_empty() {
        return Ok(());
    }
    let at = super::link::mention_at(m);
    let live: Vec<NodeRid> = txn.nodes(spotted)?.into_iter().map(|n| n.rid).collect();
    let writes: Vec<Mention> = live
        .into_iter()
        .map(|node| Mention {
            node,
            memory: m.rid,
            role: agent_memory_proto::v1::MentionRole::Mention as i32,
            at,
        })
        .collect();
    txn.put_mentions(&writes)?;
    Ok(())
}
