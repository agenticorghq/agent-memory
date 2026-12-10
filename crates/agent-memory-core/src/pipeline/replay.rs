//! C5b: replay (model §5 sleep cycles, ingestion §12). Each sleep cycle revisits the top
//! [`BATCH`] unreplayed memories by `S × recency` and compares each with the memories that arrived
//! after it:
//!
//! - **late outcomes**: an outcome event of the same trajectory (or, when either has none, the
//!   same session) recorded later is linked `FOLLOWED_BY` from the memory. F1: the link records
//!   what happened; no signal is added, so how much it mattered stays the agent's call. An outcome
//!   that arrives after its memories were replayed is linked to them by a later cycle (store meta
//!   `replay_outcomes`, the last outcome rid looked at);
//! - **claims**: a later memory (not a reflection, not an outcome event) with the same claim from
//!   another session `SUPPORTS` it (and the
//!   memory gains support); a later current value of the same single-valued predicate with
//!   another object that did not supersede it (trust forbade it, or extracted claims do not
//!   supersede) `CONTRADICTS` it, with a surprise signal on the later memory and its re-appraisal;
//! - **related**: later memories whose vector is within cosine 0.85 of its own (at most 8) are
//!   linked `RELATED`, weighted by the cosine.
//!
//! The memories looked at are those recorded in the last 30 days (at most the newest 1,000). A
//! pair already linked either way is left alone. Replay adds no use event (model §6.1: weight 0).
//! Replayed memories are listed in store meta `replayed` (pruned once older than 30 days), so each
//! memory is replayed once.

use std::collections::{HashMap, HashSet};

use crate::error::ApiError;
use crate::model::activation::DAY_MS;
use crate::model::enums::*;
use crate::model::graph::Direction;
use crate::model::memory::Origin;
use crate::model::predicates;
use crate::model::query::MemoryFilter;
use crate::storage::*;

/// Memories replayed per sleep cycle (model §10: the top 20).
pub const BATCH: usize = 20;
/// The newest memories a cycle looks at.
const SCAN: u32 = 1_000;
/// Older memories are not replayed.
const MAX_AGE_MS: i64 = 30 * DAY_MS;
/// Recency halves every week.
const HALF_LIFE_MS: f64 = 7.0 * DAY_MS as f64;
/// `RELATED` above this cosine (model §5, the link stage's threshold).
pub const RELATED_MIN: f32 = 0.85;
const RELATED_MAX: usize = 8;
const OUTCOMES_MAX: usize = 4;
/// Store meta: the replayed memories' rids, space-separated.
pub const REPLAYED_KEY: &str = "replayed";
/// Store meta: the newest outcome event rid already linked back to replayed memories.
pub const OUTCOMES_KEY: &str = "replay_outcomes";
/// Replayed memories one late outcome is linked to.
const LATE_MAX: usize = 20;
/// Links read per memory to know which pairs are linked already.
const LINKS_MAX: u32 = 100_000;

/// What a cycle's replay did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Replay {
    pub replayed: u32,
    pub related: u32,
    pub supports: u32,
    pub contradicts: u32,
    pub outcomes: u32,
}

fn live(s: Status) -> bool {
    matches!(s, Status::Active | Status::Probation | Status::Suspect)
}

fn replayed(txn: &dyn ReadTxn) -> Result<HashSet<MemRid>, StoreError> {
    Ok(txn
        .meta_value(REPLAYED_KEY)?
        .unwrap_or_default()
        .split_whitespace()
        .filter_map(|s| s.parse().ok().map(MemRid))
        .collect())
}

/// `S × recency` with recency halving weekly (a `recorded_at` ahead of the clock counts as now).
pub fn score(m: &Memory, now: Millis) -> f32 {
    let age = (now - m.recorded_at).max(0) as f64;
    (f64::from(m.appraisal.salience.max(0.0)) * 0.5f64.powf(age / HALF_LIFE_MS)) as f32
}

/// Whether `m` may be replayed: consolidated, salient, at most 30 days old, not a rule, not the
/// agent's own reflection, not an outcome event itself.
fn replayable(m: &Memory, now: Millis) -> bool {
    m.stage == Stage::Consolidated
        && m.kind() != Kind::Rule
        && m.origin != Origin::Reflection
        && now - m.recorded_at <= MAX_AGE_MS
        && m.appraisal.salience > 0.0
        && !is_outcome(m)
}

fn is_outcome(m: &Memory) -> bool {
    m.tags.iter().any(|t| t.starts_with("outcome:"))
}

fn later(a: &Memory, b: &Memory) -> bool {
    (b.recorded_at, b.rid) > (a.recorded_at, a.rid)
}

/// Whether `n` is an outcome of `m`'s run: the same trajectory when both have one, else the same
/// session.
fn same_run(m: &Memory, n: &Memory) -> bool {
    match (&m.trajectory, &n.trajectory) {
        (Some(a), Some(b)) => a == b,
        _ => m.session.is_some() && m.session == n.session,
    }
}

/// Whether `n` may stand as another witness of `m`'s claim: not the agent's own inference and
/// not an outcome record.
fn witness(n: &Memory) -> bool {
    n.origin != Origin::Reflection && !is_outcome(n)
}

fn pairs_linked(txn: &dyn ReadTxn, rids: &[MemRid]) -> Result<HashSet<(MemRid, MemRid)>, StoreError> {
    let mut linked = HashSet::new();
    for l in txn
        .links(rids, Direction::Out, None, LINKS_MAX)?
        .into_iter()
        .chain(txn.links(rids, Direction::In, None, LINKS_MAX)?)
    {
        linked.insert((l.from.min(l.to), l.from.max(l.to)));
    }
    Ok(linked)
}

/// One replay of up to `batch` memories in one lane transaction; `space` is the embedding space
/// whose vectors decide `RELATED` (none without an embedder).
pub fn step(txn: &mut dyn WriteTxn, space: Option<&str>, batch: usize, now: Millis) -> Result<Replay, ApiError> {
    let mut out = Replay::default();
    if batch == 0 {
        return Ok(out);
    }
    let recent = txn.recent(&MemoryFilter::current(now), now - MAX_AGE_MS, SCAN)?;
    let window: Vec<Memory> = txn
        .memories(&recent)?
        .into_iter()
        .filter(|m| live(m.status) && m.stage >= Stage::Linked && m.kind() != Kind::Rule)
        .collect();
    let done = replayed(&*txn)?;
    late_outcomes(txn, &window, &done, &mut out, now)?;
    let mut picked: Vec<&Memory> = window
        .iter()
        .filter(|m| !done.contains(&m.rid) && replayable(m, now) && window.iter().any(|n| later(m, n)))
        .collect();
    picked.sort_by(|a, b| score(b, now).total_cmp(&score(a, now)).then(b.rid.cmp(&a.rid)));
    picked.truncate(batch);
    if picked.is_empty() {
        return Ok(out);
    }
    let vectors = match space {
        Some(name) => window_vectors(&*txn, name, &window)?,
        None => HashMap::new(),
    };
    let rids: Vec<MemRid> = picked.iter().map(|m| m.rid).collect();
    let mut linked = pairs_linked(&*txn, &rids)?;
    let pair = |a: MemRid, b: MemRid| (a.min(b), a.max(b));
    let mut links = Vec::new();
    let mut signals = Vec::new();
    let mut support = Vec::new();
    let mut reappraise = Vec::new();
    for m in &picked {
        let newer: Vec<&Memory> = window.iter().filter(|n| later(m, n)).collect();
        // Late outcomes of the same trajectory, else the same session.
        for n in newer.iter().filter(|n| is_outcome(n) && same_run(m, n)).take(OUTCOMES_MAX) {
            if linked.insert(pair(m.rid, n.rid)) {
                links.push(link(m.rid, LinkType::FollowedBy, n.rid, 1.0, now));
                out.outcomes += 1;
            }
        }
        // Claims about the same subject.
        if let (Some(t), Some(s), Some(o)) = (&m.triple, m.subject_rid, m.object_rid) {
            for n in newer.iter().filter(|n| n.subject_rid == Some(s) && witness(n)) {
                let Some(nt) = &n.triple else { continue };
                if nt.predicate != t.predicate || linked.contains(&pair(m.rid, n.rid)) {
                    continue;
                }
                if n.object_rid == Some(o) {
                    if m.session.is_some() && m.session == n.session {
                        continue;
                    }
                    linked.insert(pair(m.rid, n.rid));
                    links.push(link(n.rid, LinkType::Supports, m.rid, 1.0, now));
                    support.push(m.rid);
                    out.supports += 1;
                } else if predicates::is_single(&t.predicate) && m.valid_at(now) && n.valid_at(now) {
                    linked.insert(pair(m.rid, n.rid));
                    links.push(link(n.rid, LinkType::Contradicts, m.rid, 1.0, now));
                    if !reappraise.contains(&n.rid) {
                        signals.push(SignalWrite {
                            memory: n.rid,
                            channel: "surprise".into(),
                            value: 1.0,
                            valence: None,
                            tags: vec![],
                            source_kind: "engine".into(),
                            source_trust: n.trust,
                            at: now,
                        });
                    }
                    reappraise.push(n.rid);
                    out.contradicts += 1;
                }
            }
        }
        // Related memories by their vectors.
        if let Some(v) = vectors.get(&m.rid) {
            let mut near: Vec<(MemRid, f32)> = newer
                .iter()
                .filter(|n| !linked.contains(&pair(m.rid, n.rid)))
                .filter_map(|n| vectors.get(&n.rid).map(|w| (n.rid, dot(v, w))))
                .filter(|(_, c)| *c >= RELATED_MIN)
                .collect();
            near.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            for (n, c) in near.into_iter().take(RELATED_MAX) {
                linked.insert(pair(m.rid, n));
                links.push(link(m.rid, LinkType::Related, n, c, now));
                out.related += 1;
            }
        }
        out.replayed += 1;
    }
    txn.put_links(&links)?;
    if !signals.is_empty() {
        txn.put_signals(&signals)?;
    }
    if !support.is_empty() {
        let changes: Vec<MemoryChange> = support
            .iter()
            .map(|rid| MemoryChange {
                rid: *rid,
                support_add: Some(1),
                ..Default::default()
            })
            .collect();
        txn.update_memories(&changes)?;
    }
    if !reappraise.is_empty() {
        reappraise.sort();
        reappraise.dedup();
        super::appraise::request(txn, &reappraise, now)?;
    }
    // The list keeps what is younger than 30 days, plus this cycle's.
    let done: Vec<MemRid> = done.into_iter().collect();
    let young = txn
        .memories(&done)?
        .into_iter()
        .filter(|m| now - m.recorded_at <= MAX_AGE_MS)
        .map(|m| m.rid);
    let mut keep: Vec<MemRid> = young.chain(rids).collect();
    keep.sort();
    keep.dedup();
    let text: Vec<String> = keep.iter().map(|r| r.0.to_string()).collect();
    txn.set_meta_value(REPLAYED_KEY, &text.join(" "))?;
    Ok(out)
}

/// Outcome events newer than the last one looked at are linked `FOLLOWED_BY` from the memories of
/// their run that were replayed before they arrived.
fn late_outcomes(txn: &mut dyn WriteTxn, window: &[Memory], done: &HashSet<MemRid>, out: &mut Replay, now: Millis) -> Result<(), ApiError> {
    let mark: u64 = txn.meta_value(OUTCOMES_KEY)?.and_then(|v| v.parse().ok()).unwrap_or(0);
    let fresh: Vec<&Memory> = window.iter().filter(|o| o.rid.0 > mark && is_outcome(o)).collect();
    let Some(newest) = fresh.iter().map(|o| o.rid.0).max() else {
        return Ok(());
    };
    let mut pairs = Vec::new();
    for o in &fresh {
        let earlier = window
            .iter()
            .filter(|m| done.contains(&m.rid) && later(m, o) && same_run(m, o))
            .take(LATE_MAX);
        pairs.extend(earlier.map(|m| (m.rid, o.rid)));
    }
    if !pairs.is_empty() {
        let mut rids: Vec<MemRid> = pairs.iter().map(|p| p.0).collect();
        rids.sort();
        rids.dedup();
        let mut linked = pairs_linked(&*txn, &rids)?;
        let links: Vec<Link> = pairs
            .into_iter()
            .filter(|(m, o)| linked.insert(((*m).min(*o), (*m).max(*o))))
            .map(|(m, o)| link(m, LinkType::FollowedBy, o, 1.0, now))
            .collect();
        out.outcomes += links.len() as u32;
        txn.put_links(&links)?;
    }
    txn.set_meta_value(OUTCOMES_KEY, &newest.to_string())?;
    Ok(())
}

fn link(from: MemRid, kind: LinkType, to: MemRid, weight: f32, now: Millis) -> Link {
    Link {
        from,
        kind,
        to,
        weight,
        created_at: now,
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// The canonical vectors of the window's memories in the named space (unit length, so the dot
/// product is the cosine).
fn window_vectors(txn: &dyn ReadTxn, name: &str, window: &[Memory]) -> Result<HashMap<MemRid, Vec<f32>>, StoreError> {
    let Some(space) = txn.spaces()?.into_iter().find(|s| s.name == name) else {
        return Ok(HashMap::new());
    };
    let rids: Vec<MemRid> = window.iter().map(|m| m.rid).collect();
    let codes = txn.codes_of(space.id, &rids)?;
    let vecs: Vec<VecRid> = codes.iter().map(|(_, c)| c.rid).collect();
    Ok(txn.vectors(space.id, &vecs)?.into_iter().map(|r| (r.memory, r.vec)).collect())
}
