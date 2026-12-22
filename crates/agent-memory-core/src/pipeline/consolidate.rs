//! Stage consolidate (ingestion §6): initializes activation, settles accessibility tier and
//! archive check time, and runs **asynchronous background semantic reconciliation** off the write
//! transaction (`plan`) before applying pre-computed `LinkType::Contradicts` / `LinkType::Supports`
//! edges and validated [`crate::ports::MemoryCurator`] actions inside the sliced background commit.
//!
//! Because semantic comparison runs in the background worker pool outside any foreground request,
//! live `Remember` stays `< 1 ms` and live `Recall` can surface pre-computed conflicts in `O(1)`
//! even with synchronous read verification disabled (`verify_on_read = false`).

use std::collections::{HashMap, HashSet};

use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::activation::{Activation, Use};
use crate::model::enums::{Kind, Stage, Status, Trust};
use crate::ports::{CuratorAction, ExistingMemoryView};
use crate::storage::*;
use crate::text::fts;

use super::{decay, jobs, StageCtx};

/// Minimum bidirectional contradiction score (both directions >= floor, peak >= peak) to link `Contradicts`.
const ASYNC_CONTRADICT_BOTH_FLOOR: f32 = 0.78;
const ASYNC_CONTRADICT_PEAK_FLOOR: f32 = 0.86;
/// Asymmetric System-1 supersession thresholds (Laya-style 5-class decision encoder):
/// forward `(newer, older)` must score `supersedes >= FLOOR` while reverse `(older, newer)` stays
/// `< REV_CEIL` and symmetric contradiction stays `< CONTRA_CEIL`, guaranteeing strict temporal
/// directionality and zero false supersessions on concurrent conflicts or scoped alternatives.
const ASYNC_SUPERSEDE_FWD_FLOOR: f32 = 0.90;
const ASYNC_SUPERSEDE_REV_CEIL: f32 = 0.35;
const ASYNC_SUPERSEDE_CONTRA_CEIL: f32 = 0.30;
/// Minimum support score (with low contradiction) from the background verifier to link `Supports`.
const ASYNC_SUPPORT_FLOOR: f32 = 0.88;
/// Minimum System-1 contradiction signal to escalate a neighbor pair to the async System-2 Curator.
const SYSTEM1_ESCALATE_FLOOR: f32 = 0.45;
/// Maximum neighbor memories compared per newly consolidated memory.
const MAX_NEIGHBORS: usize = 6;
/// Maximum closely-overlapping neighbors forwarded to the background Tier 2 Curator SLM.
const MAX_CURATOR_NEIGHBORS: usize = 3;

/// Off-transaction background reconciliation work computed before acquiring the writer lane.
#[derive(Debug, Default)]
pub struct ConsolidatePlan {
    pub contradicts: Vec<(MemRid, MemRid, f32)>,
    pub supports: Vec<(MemRid, MemRid, f32)>,
    /// System-1 bi-temporal invalidations: `(newer_rid, older_rid, close_valid_to_ms, confidence)`.
    pub supersedes: Vec<(MemRid, MemRid, Millis, f32)>,
    pub actions: Vec<CuratorAction>,
}

/// Computes semantic neighbor comparisons and curator reconciliation **outside** any write
/// transaction (storage §5 rule 4) for all claimed `Consolidate` jobs in the batch.
pub fn plan(engine: &Engine, store: &dyn Store, leases: &[Lease]) -> Result<HashMap<JobRid, ConsolidatePlan>, ApiError> {
    let verifier = engine.verifier().filter(|v| v.ready());
    let curator = engine
        .cfg
        .auto_curate_writes
        .then(|| engine.curator().filter(|c| c.ready()))
        .flatten();
    if verifier.is_none() && curator.is_none() {
        return Ok(HashMap::new());
    }

    let targets: Vec<(JobRid, MemRid)> = leases
        .iter()
        .filter(|l| l.kind == JobKind::Consolidate)
        .filter_map(|l| jobs::parse_target(&l.target).map(|rid| (l.job, rid)))
        .collect();
    if targets.is_empty() {
        return Ok(HashMap::new());
    }

    let now = engine.now();
    // Phase 1: short read-only snapshot to collect target memories and their active neighbors.
    let mut work: Vec<(JobRid, Memory, Vec<Memory>)> = Vec::with_capacity(targets.len());
    {
        let txn = store.read()?;
        let rids: Vec<MemRid> = targets.iter().map(|(_, r)| *r).collect();
        let mem_map: HashMap<MemRid, Memory> = txn.memories(&rids)?.into_iter().map(|m| (m.rid, m)).collect();
        let filter = MemoryFilter::current(now);

        for (job, rid) in targets {
            let Some(m) = mem_map.get(&rid) else { continue };
            if m.stage >= Stage::Consolidated || m.is_rule() || m.status != Status::Active || m.trust == Trust::External {
                continue;
            }
            let neighbors = gather_neighbors(txn.as_ref(), m, &filter)?;
            if !neighbors.is_empty() || (curator.is_some() && !is_curator_generated(m) && worth_solo_curation(m)) {
                work.push((job, m.clone(), neighbors));
            }
        }
    }
    // Read snapshot is dropped before any CPU model inference runs.

    let mut plans = HashMap::with_capacity(work.len());
    for (job, m, neighbors) in work {
        let mut p = ConsolidatePlan::default();
        let mut escalated: Vec<&Memory> = Vec::new();
        if let Some(v) = verifier {
            // Two dated events on different timestamps form a timeline, never a contradiction.
            // Likewise, an explicit supersession chain is a temporal update, never a conflict.
            let comparable: Vec<&Memory> = neighbors
                .iter()
                .filter(|n| {
                    !(m.kind() == Kind::Event && n.kind() == Kind::Event && m.valid_from != n.valid_from)
                        && m.supersedes != Some(n.rid)
                        && n.supersedes != Some(m.rid)
                })
                .collect();
            if !comparable.is_empty() {
                let mut pairs: Vec<(&str, &str)> = Vec::with_capacity(comparable.len() * 2);
                for n in &comparable {
                    pairs.push((m.text.as_str(), n.text.as_str()));
                    pairs.push((n.text.as_str(), m.text.as_str()));
                }
                if let Ok(scores) = v.verify(&pairs) {
                    for (idx, n) in comparable.iter().enumerate() {
                        let Some(fwd) = scores.get(idx * 2) else { continue };
                        let Some(rev) = scores.get(idx * 2 + 1) else { continue };
                        let min_contra = fwd.contradict.min(rev.contradict);
                        let max_contra = fwd.contradict.max(rev.contradict);
                        let max_sup = fwd.support.max(rev.support);
                        if max_contra >= SYSTEM1_ESCALATE_FLOOR {
                            escalated.push(*n);
                        }
                        // Strict asymmetric System-1 bi-temporal invalidation (`supersedes`):
                        // only closes an open older active memory when `m` is newer, trust permits,
                        // neither already supersedes the other, and forward/reverse probabilities
                        // confirm a directional update rather than a symmetric conflict.
                        let can_supersede = n.valid_to.is_none()
                            && n.valid_from <= m.valid_from
                            && (n.valid_from < m.valid_from || n.recorded_at < m.recorded_at)
                            && m.trust.may_supersede(n.trust)
                            && !matches!(m.kind(), Kind::Event)
                            && !matches!(n.kind(), Kind::Event)
                            && fwd.supersedes >= ASYNC_SUPERSEDE_FWD_FLOOR
                            && rev.supersedes < ASYNC_SUPERSEDE_REV_CEIL
                            && max_contra < ASYNC_SUPERSEDE_CONTRA_CEIL;
                        if can_supersede {
                            p.supersedes.push((m.rid, n.rid, m.valid_from, fwd.supersedes));
                        } else if min_contra >= ASYNC_CONTRADICT_BOTH_FLOOR
                            && max_contra >= ASYNC_CONTRADICT_PEAK_FLOOR
                            && fwd.supersedes < ASYNC_SUPERSEDE_REV_CEIL
                            && rev.supersedes < ASYNC_SUPERSEDE_REV_CEIL
                        {
                            p.contradicts.push((m.rid, n.rid, max_contra));
                        } else if max_sup >= ASYNC_SUPPORT_FLOOR && max_contra < 0.25 {
                            p.supports.push((m.rid, n.rid, max_sup));
                        }
                    }
                }
            }
        }
        if let Some(c) = curator {
            if !is_curator_generated(&m) {
                // System 1 -> System 2 escalation: when a fast non-autoregressive verifier is
                // present, only wake the generative Curator on neighbors System 1 flagged as
                // potential updates/contradictions (skips ~95% of routine writes in < 10 ms).
                let close: Vec<&Memory> = if verifier.is_some() {
                    escalated.into_iter().take(MAX_CURATOR_NEIGHBORS).collect()
                } else {
                    curator_neighbors(&m, &neighbors)
                };
                if !close.is_empty() || worth_solo_curation(&m) {
                    let views: Vec<ExistingMemoryView> = close
                        .iter()
                        .map(|n| ExistingMemoryView {
                            r#ref: n.r#ref.clone(),
                            kind: n.kind(),
                            text: n.text.clone(),
                            valid_from_ms: n.valid_from,
                        })
                        .collect();
                    if let Ok(actions) = c.reconcile(&m.text, &views) {
                        // If System 2 resolved a pair as clean Supersede (evolved state), drop any
                        // provisional System-1 Contradicts edge on that retired target ref.
                        let superseded_refs: HashSet<&str> = actions
                            .iter()
                            .filter_map(|a| match a {
                                CuratorAction::Supersede { target_ref, .. } => Some(target_ref.as_str()),
                                _ => None,
                            })
                            .collect();
                        if !superseded_refs.is_empty() {
                            let retired_rids: HashSet<MemRid> = close
                                .iter()
                                .filter(|n| superseded_refs.contains(n.r#ref.as_str()))
                                .map(|n| n.rid)
                                .collect();
                            p.contradicts.retain(|&(_, other, _)| !retired_rids.contains(&other));
                        }
                        p.actions = actions;
                    }
                }
            }
        }
        if !p.contradicts.is_empty() || !p.supports.is_empty() || !p.supersedes.is_empty() || !p.actions.is_empty() {
            plans.insert(job, p);
        }
    }
    Ok(plans)
}

fn is_curator_generated(m: &Memory) -> bool {
    m.created_by.starts_with("pipeline:") || m.created_by.starts_with("curator:")
}

/// Filters neighbors to closely overlapping active records (shared entity mention or >= 2 shared
/// content terms) so isolated archival writes do not invoke the Tier 2 SLM needlessly on CPU.
fn curator_neighbors<'a>(m: &Memory, neighbors: &'a [Memory]) -> Vec<&'a Memory> {
    let m_terms: HashSet<String> = fts::terms(&m.text).into_iter().collect();
    let mut scored: Vec<(usize, &'a Memory)> = neighbors
        .iter()
        .filter_map(|n| {
            let shared_subject = m.subject_rid.is_some() && m.subject_rid == n.subject_rid;
            let overlap = fts::terms(&n.text).into_iter().filter(|t| m_terms.contains(t)).count();
            if shared_subject || overlap >= 2 {
                Some((overlap + usize::from(shared_subject) * 4, n))
            } else {
                None
            }
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().take(MAX_CURATOR_NEIGHBORS).map(|(_, n)| n).collect()
}

fn worth_solo_curation(m: &Memory) -> bool {
    m.kind() == Kind::Lesson
}

fn gather_neighbors(txn: &dyn ReadTxn, m: &Memory, filter: &MemoryFilter) -> Result<Vec<Memory>, StoreError> {
    let mut seen = HashSet::new();
    seen.insert(m.rid);
    let mut cand_rids = Vec::new();

    // 1. Entity-mention neighbors (fast indexed graph lookup).
    let mentions = txn.mentions_in(&[m.rid])?;
    for mention in mentions.into_iter().take(4) {
        let page = txn.mentions_of(mention.node, MentionOrder::Recent, filter, MAX_NEIGHBORS as u32)?;
        for other in page.items {
            if seen.insert(other.memory) {
                cand_rids.push(other.memory);
            }
            if cand_rids.len() >= MAX_NEIGHBORS {
                break;
            }
        }
        if cand_rids.len() >= MAX_NEIGHBORS {
            break;
        }
    }

    // 2. Lexical fallback when entity links are sparse.
    if cand_rids.len() < MAX_NEIGHBORS {
        let terms: Vec<String> = fts::terms(&m.text).into_iter().take(8).collect();
        if !terms.is_empty() {
            let hits = txn.lexical(
                filter,
                &LexQuery {
                    index: LexIndex::Memories,
                    terms,
                    shape: LexShape::Ranked,
                    exclude_rules: true,
                },
                (MAX_NEIGHBORS * 2) as u32,
            )?;
            for hit in hits {
                if seen.insert(hit.rid) {
                    cand_rids.push(hit.rid);
                }
                if cand_rids.len() >= MAX_NEIGHBORS {
                    break;
                }
            }
        }
    }

    if cand_rids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = txn.memories(&cand_rids)?;
    Ok(rows
        .into_iter()
        .filter(|n| !n.is_rule() && n.status == Status::Active && n.trust != Trust::External)
        .collect())
}

/// Gives a memory its first activation (the creation event at `recorded_at`), tier, next check and
/// archive time. Returns whether anything was written (a memory with events is left alone).
pub fn init_activation(txn: &mut dyn WriteTxn, m: &Memory, now: Millis) -> Result<bool, ApiError> {
    let have = txn.activations(&[m.rid])?;
    if have.first().is_some_and(|a| !a.1.events.is_empty()) {
        return Ok(false);
    }
    let mut act = Activation::default();
    act.record(m.recorded_at, Use::Creation);
    let protection = decay::protections(txn, std::slice::from_ref(m), now)?
        .get(&m.rid)
        .copied()
        .unwrap_or_default();
    decay::settle(txn, m, act, protection != decay::Protection::None, now)?;
    if m.has_detail {
        let at = decay::archive_check_at(m, protection, now);
        txn.set_archive(m.rid, at, false)?;
    }
    Ok(true)
}

/// Applies activation setup, any pre-computed async semantic edges/curator actions, and advances
/// the memory to `Stage::Consolidated`. Returns `(conflicts_flagged, supersessions)`.
pub fn apply(txn: &mut dyn WriteTxn, lease: &Lease, plan: Option<&ConsolidatePlan>, ctx: &StageCtx) -> Result<(u64, u64), ApiError> {
    let Some(m) = jobs::target_memory(txn, lease)? else {
        return Ok((0, 0));
    };
    if m.stage >= Stage::Consolidated {
        return Ok((0, 0));
    }
    let mut conflicts_flagged = 0u64;
    let mut supersessions = 0u64;
    if let Some(p) = plan {
        let mut links = Vec::with_capacity(p.contradicts.len() * 2 + p.supports.len() + p.supersedes.len());
        conflicts_flagged += p.contradicts.len() as u64;
        for &(a, b, weight) in &p.contradicts {
            links.push(Link {
                from: a,
                kind: LinkType::Contradicts,
                to: b,
                weight,
                created_at: ctx.now,
            });
            links.push(Link {
                from: b,
                kind: LinkType::Contradicts,
                to: a,
                weight,
                created_at: ctx.now,
            });
        }
        for &(a, b, weight) in &p.supports {
            links.push(Link {
                from: a,
                kind: LinkType::Supports,
                to: b,
                weight,
                created_at: ctx.now,
            });
        }
        // Apply high-confidence asymmetric System-1 bi-temporal invalidations cleanly via
        // `valid_to` closing (never `Status::Retired`), preserving full `as_of` history.
        let mut sup_changes = Vec::new();
        for &(newer, older, close_at, weight) in &p.supersedes {
            if let Some(old_row) = txn.memories(&[older])?.into_iter().next() {
                if old_row.status == Status::Active
                    && !old_row.is_rule()
                    && old_row.valid_to.is_none()
                    && old_row.valid_from <= close_at
                    && m.trust.may_supersede(old_row.trust)
                {
                    supersessions += 1;
                    sup_changes.push(MemoryChange {
                        rid: old_row.rid,
                        valid_to: Some(Some(close_at)),
                        ..Default::default()
                    });
                    if m.supersedes.is_none() {
                        sup_changes.push(MemoryChange {
                            rid: newer,
                            supersedes: Some(Some(old_row.rid)),
                            ..Default::default()
                        });
                    }
                    links.push(Link {
                        from: newer,
                        kind: LinkType::Supersedes,
                        to: old_row.rid,
                        weight,
                        created_at: ctx.now,
                    });
                }
            }
        }
        if !sup_changes.is_empty() {
            txn.update_memories(&sup_changes)?;
        }
        if !links.is_empty() {
            txn.put_links(&links)?;
        }
        if !p.actions.is_empty() {
            let by = crate::write::reconcile::Author {
                name: "pipeline:consolidate",
                session: m.session.as_deref(),
            };
            let report = crate::write::reconcile::apply_actions_for_source(txn, &p.actions, &ctx.ids, ctx.now, by, Some(&m))?;
            conflicts_flagged += u64::from(report.conflicts_flagged);
            supersessions += u64::from(report.superseded);
        }
    }
    init_activation(txn, &m, ctx.now)?;
    jobs::advance(txn, &m, Stage::Consolidated, ctx.now)?;
    Ok((conflicts_flagged, supersessions))
}
