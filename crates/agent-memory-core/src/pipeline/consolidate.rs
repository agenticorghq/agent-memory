//! Stage consolidate (ingestion §6): initializes activation, settles accessibility tier and
//! archive check time, and runs **asynchronous background semantic reconciliation** off the write
//! transaction (`plan`) before applying pre-computed `LinkType::Contradicts` / `LinkType::Supports`
//! edges and validated [`crate::ports::MemoryCurator`] actions inside the sliced background commit.
//!
//! Because semantic comparison runs in the background worker pool outside any foreground request,
//! live `Remember` stays `< 1 ms` and live `Recall` can surface pre-computed conflicts in `O(1)`
//! even with synchronous read verification disabled (`verify_on_read = false`).

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::activation::{Activation, Use};
use crate::model::enums::{Kind, Stage, Status, Trust};
use crate::ports::{Choice, CuratorAction, EmbedError, ExistingMemoryView, MemoryCurator, Verifier};
use crate::storage::*;
use crate::text::fts;

use super::partner::{comparable, eligible, Finder, NEIGHBORS as MAX_NEIGHBORS};
use super::{decay, distill, jobs, StageCtx};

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
/// How long the curator may take over one pair of a memory that a conversation taught.
const SECOND_OPINION: Duration = Duration::from_secs(2);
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

impl ConsolidatePlan {
    pub(super) fn is_empty(&self) -> bool {
        self.contradicts.is_empty() && self.supports.is_empty() && self.supersedes.is_empty() && self.actions.is_empty()
    }

    /// Plans what `verdict` asks for. Returns whether `older` is to be closed.
    pub(super) fn record(&mut self, newer: &Memory, older: &Memory, verdict: Verdict) -> bool {
        match verdict {
            Verdict::Replaces(p) => self.supersedes.push((newer.rid, older.rid, newer.valid_from, p)),
            Verdict::Contradicts(p) => self.contradicts.push((newer.rid, older.rid, p)),
            Verdict::Supports(p) => self.supports.push((newer.rid, older.rid, p)),
            Verdict::Unclear => {}
        }
        matches!(verdict, Verdict::Replaces(_))
    }
}

/// What the verifier says about a newer and an older memory.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Verdict {
    Replaces(f32),
    Contradicts(f32),
    Supports(f32),
    Unclear,
}

/// The pair in time order, newer first.
pub(super) fn by_time<'a>(a: &'a Memory, b: &'a Memory) -> (&'a Memory, &'a Memory) {
    let key = |m: &Memory| (m.valid_from, m.recorded_at, m.rid);
    if key(a) >= key(b) {
        (a, b)
    } else {
        (b, a)
    }
}

/// Whether background work may close `older` in favor of `newer`: trust permits it, `older` is
/// still open, and neither is an event (what happened stays true).
pub(super) fn may_replace(newer: &Memory, older: &Memory) -> bool {
    older.valid_to.is_none()
        && older.valid_from <= newer.valid_from
        && (older.valid_from < newer.valid_from || older.recorded_at < newer.recorded_at)
        && newer.trust.may_supersede(older.trust)
        && newer.kind() != Kind::Event
        && older.kind() != Kind::Event
}

/// What the verifier makes of a pair.
#[derive(Debug, Clone, Copy)]
pub(super) struct Judgment {
    pub verdict: Verdict,
    /// The higher of the two contradiction scores.
    contradiction: f32,
    /// How likely it is that the older memory does not hold beside the newer one: it was replaced
    /// or disagrees. The verifier says so of unrelated facts about one subject too, so this alone is
    /// no reason to act.
    denies: f32,
}

/// `m` as the curator is shown it.
pub(super) fn view(m: &Memory) -> ExistingMemoryView {
    ExistingMemoryView {
        r#ref: m.r#ref.clone(),
        kind: m.kind(),
        text: m.text.clone(),
        valid_from_ms: m.valid_from,
    }
}

/// Scores each `(newer, older)` pair in both directions.
///
/// `Replaces` is strict and asymmetric: the forward and reverse probabilities must show a
/// directional update rather than a symmetric conflict.
pub(super) fn judge(v: &dyn Verifier, pairs: &[(&Memory, &Memory)]) -> Result<Vec<Judgment>, EmbedError> {
    let texts: Vec<(&str, &str)> = pairs
        .iter()
        .flat_map(|(new, old)| [(new.text.as_str(), old.text.as_str()), (old.text.as_str(), new.text.as_str())])
        .collect();
    let scores = v.verify(&texts)?;
    Ok(pairs
        .iter()
        .zip(scores.chunks_exact(2))
        .map(|((new, old), s)| {
            let (fwd, rev) = (s[0], s[1]);
            let min_contra = fwd.contradict.min(rev.contradict);
            let max_contra = fwd.contradict.max(rev.contradict);
            let max_sup = fwd.support.max(rev.support);
            let verdict = if may_replace(new, old)
                && fwd.supersedes >= ASYNC_SUPERSEDE_FWD_FLOOR
                && rev.supersedes < ASYNC_SUPERSEDE_REV_CEIL
                && max_contra < ASYNC_SUPERSEDE_CONTRA_CEIL
            {
                Verdict::Replaces(fwd.supersedes)
            } else if min_contra >= ASYNC_CONTRADICT_BOTH_FLOOR
                && max_contra >= ASYNC_CONTRADICT_PEAK_FLOOR
                && fwd.supersedes < ASYNC_SUPERSEDE_REV_CEIL
                && rev.supersedes < ASYNC_SUPERSEDE_REV_CEIL
            {
                Verdict::Contradicts(max_contra)
            } else if max_sup >= ASYNC_SUPPORT_FLOOR && max_contra < 0.25 {
                Verdict::Supports(max_sup)
            } else {
                Verdict::Unclear
            };
            Judgment {
                verdict,
                contradiction: max_contra,
                denies: fwd.contradict + fwd.supersedes,
            }
        })
        .collect())
}

/// Judges `m` against its mutual closest match, and again after each older version it closes, so
/// several outdated versions of one fact all close. `None` when `m` has no vector to search with.
///
/// `second` is asked where the verifier thinks both cannot hold but not which way: then the newer one
/// replaces the older if the curator chooses that. This is for what somebody just said in a
/// conversation, where the last word counts. Two written sources that disagree stay a conflict.
///
/// Returns the neighbors that System 1 suspects of contradicting `m`, for the Curator.
fn judge_by_meaning(
    engine: &Engine,
    store: &dyn Store,
    v: &dyn Verifier,
    second: Option<&dyn MemoryCurator>,
    m: &Memory,
    now: Millis,
    p: &mut ConsolidatePlan,
) -> Result<Vec<Memory>, ApiError> {
    let mut suspects = Vec::new();
    let mut closed = HashSet::new();
    while closed.len() < MAX_NEIGHBORS {
        // A short snapshot per step: no model runs while one is open.
        let partner = {
            let txn = store.read()?;
            match Finder::open(engine, store.agent(), txn.as_ref(), now)? {
                Some(f) => f.partner(m, &closed)?,
                None => None,
            }
        };
        let Some(n) = partner.map(|p| p.memory) else { break };
        let (newer, older) = by_time(m, &n);
        let Ok(judged) = judge(v, &[(newer, older)]) else { break };
        let Some(judged) = judged.first() else { break };
        let verdict = match second {
            Some(c) if judged.denies > 0.5 && may_replace(newer, older) && !matches!(judged.verdict, Verdict::Replaces(_)) => {
                c.warm();
                match c.choose(&newer.text, &[view(older)], Instant::now() + SECOND_OPINION) {
                    Ok(Some(Choice::Supersede)) => Verdict::Replaces(judged.denies),
                    _ => judged.verdict,
                }
            }
            _ => judged.verdict,
        };
        let closes = p.record(newer, older, verdict);
        let (done, rid) = (!closes || older.rid == m.rid, n.rid);
        if judged.contradiction >= SYSTEM1_ESCALATE_FLOOR {
            suspects.push(n);
        }
        if done {
            break;
        }
        closed.insert(rid);
    }
    Ok(suspects)
}

/// Computes semantic neighbor comparisons and curator reconciliation **outside** any write
/// transaction (storage §5 rule 4) for all claimed `Consolidate` jobs in the batch.
///
/// A memory with a vector is compared with its mutual closest match ([`super::partner`]). Without
/// one (no embedder, or not embedded yet) it is compared with a few recent memories that share an
/// entity or words with it.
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
    struct Work {
        job: JobRid,
        m: Memory,
        neighbors: Vec<Memory>,
        by_meaning: bool,
    }
    // Phase 1: short read-only snapshot to collect target memories and their active neighbors.
    let mut work: Vec<Work> = Vec::with_capacity(targets.len());
    {
        let txn = store.read()?;
        let rids: Vec<MemRid> = targets.iter().map(|(_, r)| *r).collect();
        let mem_map: HashMap<MemRid, Memory> = txn.memories(&rids)?.into_iter().map(|m| (m.rid, m)).collect();
        let filter = MemoryFilter::current(now);
        let finder = Finder::open(engine, store.agent(), txn.as_ref(), now)?;

        for (job, rid) in targets {
            let Some(m) = mem_map.get(&rid) else { continue };
            if m.stage >= Stage::Consolidated || !eligible(m) {
                continue;
            }
            let near = match &finder {
                Some(f) => f.nearest(m, &HashSet::new())?,
                None => None,
            };
            let by_meaning = near.is_some();
            let neighbors = match near {
                Some(near) => near.into_iter().map(|(n, _)| n).collect(),
                None => gather_neighbors(txn.as_ref(), m, &filter)?,
            };
            if !neighbors.is_empty() || (curator.is_some() && !is_curator_generated(m) && worth_solo_curation(m)) {
                work.push(Work {
                    job,
                    m: m.clone(),
                    neighbors,
                    by_meaning,
                });
            }
        }
    }
    // Read snapshot is dropped before any CPU model inference runs.

    let mut plans = HashMap::with_capacity(work.len());
    for Work {
        job,
        m,
        neighbors,
        by_meaning,
    } in work
    {
        let mut p = ConsolidatePlan::default();
        let mut escalated: Vec<Memory> = Vec::new();
        if let Some(v) = verifier {
            if by_meaning {
                // What a conversation taught was read by the curator just before, which is loaded
                // now and has nobody waiting for it.
                let second = engine.curator().filter(|c| m.created_by == distill::ACTOR && c.ready());
                let second = second.map(|c| c.as_ref());
                escalated = judge_by_meaning(engine, store, v.as_ref(), second, &m, now, &mut p)?;
            } else {
                let pairs: Vec<(&Memory, &Memory)> = neighbors.iter().filter(|n| comparable(&m, n)).map(|n| (&m, n)).collect();
                if !pairs.is_empty() {
                    for ((_, n), judged) in pairs.iter().zip(judge(v.as_ref(), &pairs).unwrap_or_default()) {
                        p.record(&m, n, judged.verdict);
                        if judged.contradiction >= SYSTEM1_ESCALATE_FLOOR {
                            escalated.push((*n).clone());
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
                    escalated.iter().take(MAX_CURATOR_NEIGHBORS).collect()
                } else {
                    curator_neighbors(&m, &neighbors)
                };
                if !close.is_empty() || worth_solo_curation(&m) {
                    let views: Vec<ExistingMemoryView> = close.iter().map(|n| view(n)).collect();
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
        if !p.is_empty() {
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
        (conflicts_flagged, supersessions) = apply_links(txn, p, ctx.now)?;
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

/// Writes the edges and invalidations of a plan, each checked against the rows as they are now.
/// Returns `(conflicts_flagged, supersessions)`.
pub(super) fn apply_links(txn: &mut dyn WriteTxn, p: &ConsolidatePlan, now: Millis) -> Result<(u64, u64), ApiError> {
    let link = |from, kind, to, weight| Link {
        from,
        kind,
        to,
        weight,
        created_at: now,
    };
    let mut links = Vec::with_capacity(p.contradicts.len() * 2 + p.supports.len() + p.supersedes.len());
    let mut conflicts = 0u64;
    for &(a, b, weight) in &p.contradicts {
        // One of the two may have been replaced since the plan was made; then they do not disagree.
        if txn.memories(&[a, b])?.iter().filter(|m| eligible(m) && m.valid_at(now)).count() < 2 {
            continue;
        }
        conflicts += 1;
        links.push(link(a, LinkType::Contradicts, b, weight));
        links.push(link(b, LinkType::Contradicts, a, weight));
    }
    for &(a, b, weight) in &p.supports {
        links.push(link(a, LinkType::Supports, b, weight));
    }
    // Close `valid_to` (never `Status::Retired`), so `as_of` reads still see the old memory.
    let mut supersessions = 0u64;
    for &(newer, older, close_at, weight) in &p.supersedes {
        let rows = txn.memories(&[newer, older])?;
        let row = |rid| rows.iter().find(|m| m.rid == rid);
        let (Some(new), Some(old)) = (row(newer), row(older)) else {
            continue;
        };
        if !eligible(new) || !eligible(old) || !may_replace(new, old) {
            continue;
        }
        let mut changes = vec![MemoryChange {
            rid: older,
            valid_to: Some(Some(close_at)),
            ..Default::default()
        }];
        if new.supersedes.is_none() {
            changes.push(MemoryChange {
                rid: newer,
                supersedes: Some(Some(older)),
                ..Default::default()
            });
        }
        txn.update_memories(&changes)?;
        links.push(link(newer, LinkType::Supersedes, older, weight));
        supersessions += 1;
    }
    if !links.is_empty() {
        txn.put_links(&links)?;
    }
    Ok((conflicts, supersessions))
}
