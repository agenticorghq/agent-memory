//! The decay sweep (model §6, ingestion §12): in the sleep cycle's slot, the memories whose
//! `tier_check_at` has come are re-evaluated, move between `hot`, `warm` and `cold` (with the
//! retention exceptions), and get their next check solved. Due details are archived or scheduled
//! for another check. Each batch is one short lane transaction at maintenance priority.

use std::collections::{HashMap, HashSet};

use agent_memory_proto::v1::EventKind;

use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::activation::{decay_for, Activation, Use, DAY_MS};
use crate::model::enums::{Kind, Sensitivity, Stage, Status, Tier, Trust};
use crate::read::privacy::Privacy;
use crate::runtime::lanes::Priority;
use crate::storage::*;

/// Memories re-evaluated per lane transaction.
pub const BATCH: u32 = 200;
const WITNESSES: u32 = 16;
const HIGH_SALIENCE: f32 = 0.6;

/// What a batch did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Step {
    pub checked: u32,
    pub moved: Vec<MemRid>,
    pub archived: u32,
    /// Whether more is due now.
    pub more: bool,
}

/// `T_arch` of model §4.6: detail stays hot at `S ≥ 0.6`, is archived after 30 days at
/// `0.3 ≤ S < 0.6` and after 7 days below 0.3.
pub fn archive_after_ms(salience: f32) -> Option<i64> {
    if salience >= HIGH_SALIENCE {
        None
    } else if salience >= 0.3 {
        Some(30 * DAY_MS)
    } else {
        Some(7 * DAY_MS)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Protection {
    #[default]
    None,
    Summary,
    Full,
}

fn current(m: &Memory, now: Millis) -> bool {
    can_pin(m, now) && m.valid_from <= now
}

fn can_pin(m: &Memory, now: Millis) -> bool {
    matches!(m.status, Status::Active | Status::Probation) && m.valid_to.is_none_or(|end| end > now) && !m.stale
}

fn durable_fact(m: &Memory) -> bool {
    m.kind() == Kind::Fact
        && m.stage >= Stage::Linked
        && m.sensitivity == Sensitivity::Normal
        && m.trust != Trust::External
        && !matches!(m.origin, Origin::Reflection | Origin::Projection)
        && (important_fact(m) || (m.subject_rid.is_some() && m.object_rid.is_some() && m.triple.is_some()))
}

fn important_fact(m: &Memory) -> bool {
    m.appraisal.salience >= HIGH_SALIENCE && matches!(m.trust, Trust::Admin | Trust::System | Trust::Person)
}

fn linked_peers(txn: &dyn ReadTxn, rid: MemRid, dir: Direction, kind: LinkType, limit: u32) -> Result<Vec<MemRid>, ApiError> {
    Ok(txn
        .links(&[rid], dir, Some(&[kind]), limit)?
        .into_iter()
        .map(|link| if link.from == rid { link.to } else { link.from })
        .collect())
}

fn conflicting(txn: &dyn ReadTxn, privacy: &Privacy, m: &Memory, now: Millis) -> Result<bool, ApiError> {
    let peers = linked_peers(txn, m.rid, Direction::Both, LinkType::Contradicts, WITNESSES + 1)?;
    if peers.len() > WITNESSES as usize {
        return Ok(true);
    }
    let hidden = privacy.hidden_memories(txn, &peers)?;
    Ok(txn
        .memories(&peers)?
        .iter()
        .any(|peer| current(peer, now) && !hidden.contains(&peer.rid)))
}

fn corroborated(txn: &dyn ReadTxn, privacy: &Privacy, m: &Memory, now: Millis) -> Result<bool, ApiError> {
    let direction = if m.appraisal.salience >= HIGH_SALIENCE {
        Direction::Both
    } else {
        Direction::In
    };
    let peers = linked_peers(txn, m.rid, direction, LinkType::Supports, WITNESSES)?;
    let hidden = privacy.hidden_memories(txn, &peers)?;
    for peer in txn.memories(&peers)? {
        if !hidden.contains(&peer.rid) && super::link::independent_support(txn, m, &peer, now)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Recheck the current rows and their evidence inside the maintenance transaction. Pinning
/// protects detail as well as the summary. Independent support on its own preserves the summary.
pub(super) fn protections(txn: &dyn ReadTxn, rows: &[Memory], now: Millis) -> Result<HashMap<MemRid, Protection>, ApiError> {
    let rids: Vec<_> = rows.iter().filter(|m| can_pin(m, now)).map(|m| m.rid).collect();
    let pinned: HashSet<_> = txn.pinned(&rids, now)?.into_iter().collect();
    let candidates: Vec<_> = rows
        .iter()
        .filter(|m| pinned.contains(&m.rid) || (current(m, now) && durable_fact(m)))
        .collect();
    if candidates.is_empty() {
        return Ok(HashMap::new());
    }
    let privacy = Privacy::load(txn)?;
    let rids: Vec<_> = candidates.iter().map(|m| m.rid).collect();
    let hidden = privacy.hidden_memories(txn, &rids)?;
    let mut out = HashMap::new();
    for m in candidates.into_iter().filter(|m| !hidden.contains(&m.rid)) {
        let protection = if pinned.contains(&m.rid) {
            Protection::Full
        } else {
            let important = important_fact(m);
            if !(important || corroborated(txn, &privacy, m, now)?) || conflicting(txn, &privacy, m, now)? {
                continue;
            }
            if important || m.appraisal.salience >= HIGH_SALIENCE {
                Protection::Full
            } else {
                Protection::Summary
            }
        };
        out.insert(m.rid, protection);
    }
    Ok(out)
}

/// Even durable evidence can be corrected or unpinned. Move a retained row out of the due
/// window while giving the next sweep a chance to observe those changes.
fn recheck_at(m: &Memory, now: Millis) -> Option<Millis> {
    now.checked_add(DAY_MS).into_iter().chain(m.valid_to.filter(|end| *end > now)).min()
}

pub(super) fn archive_check_at(m: &Memory, protection: Protection, now: Millis) -> Option<Millis> {
    let due = m.recorded_at.saturating_add(archive_after_ms(m.appraisal.salience)?);
    if due <= now && protection == Protection::Full {
        recheck_at(m, now)
    } else {
        Some(due)
    }
}

/// Writes the activation, the tier and the `tier_changed` event of one memory after a use or a
/// check. Returns whether the tier moved.
pub fn settle(txn: &mut dyn WriteTxn, m: &Memory, mut act: Activation, pinned: bool, now: Millis) -> Result<bool, ApiError> {
    let pinned = pinned && can_pin(m, now);
    let s = m.appraisal.salience;
    let tier = act.tier_at(now, s, pinned);
    act.decay = decay_for(s) as f32;
    act.tier_check_at = act.next_check(now, s, pinned);
    if pinned {
        act.tier_check_at = act.tier_check_at.into_iter().chain(recheck_at(m, now)).min();
    }
    txn.put_activation(m.rid, &act)?;
    if tier == m.tier {
        return Ok(false);
    }
    txn.update_memories(&[MemoryChange {
        rid: m.rid,
        tier: Some(tier),
        ..Default::default()
    }])?;
    txn.append_events(&[NewEvent {
        at: now,
        kind: EventKind::TierChanged as i32,
        subject: format!("m:{}", m.id.hyphenated()),
        session: m.session.clone(),
        data: vec![
            ("ref".into(), m.r#ref.clone()),
            ("from".into(), m.tier.word().into()),
            ("to".into(), tier.word().into()),
        ],
    }])?;
    Ok(true)
}

/// Records a use of `m` (a memory read or fed back) and settles its tier: a used cold memory is
/// hot again at once.
pub fn record_use(txn: &mut dyn WriteTxn, m: &Memory, mut act: Activation, kind: Use, at: Millis, pinned: bool) -> Result<bool, ApiError> {
    act.record(at, kind);
    // The outbox half of I-12: every use event that adds activation is a `used` event.
    if kind.weight() > 0.0 && kind != Use::Creation {
        txn.append_events(&[NewEvent {
            at,
            kind: EventKind::Used as i32,
            subject: format!("m:{}", m.id.hyphenated()),
            session: None,
            data: vec![
                ("ref".into(), m.r#ref.clone()),
                ("weight".into(), kind.weight().to_string()),
                ("use".into(), kind.word().into()),
            ],
        }])?;
    }
    settle(txn, m, act, pinned, at)
}

/// Records a use of `m` at `at` (a duplicate's re-encounter, a read, a helpful verdict): a memory
/// with no activation yet gets its creation event first (and its detail's archive time), then the
/// use is recorded and the tier settled. Returns whether the tier moved.
pub fn use_memory(txn: &mut dyn WriteTxn, m: &Memory, kind: Use, at: Millis, now: Millis) -> Result<bool, ApiError> {
    super::consolidate::init_activation(txn, m, now)?;
    let act = txn.activations(&[m.rid])?.into_iter().next().map(|a| a.1).unwrap_or_default();
    let pinned = txn.pinned(&[m.rid], now)?.contains(&m.rid);
    record_use(txn, m, act, kind, at.max(m.recorded_at), pinned)
}

/// One batch of the sweep.
pub fn step(txn: &mut dyn WriteTxn, now: Millis) -> Result<Step, ApiError> {
    let due = txn.tier_due(now, BATCH)?;
    let arch = txn.archive_due(now, BATCH)?;
    let mut out = Step {
        checked: due.len() as u32,
        more: due.len() as u32 == BATCH || arch.len() as u32 == BATCH,
        ..Default::default()
    };
    if due.is_empty() && arch.is_empty() {
        return Ok(out);
    }
    let mut rids = due.clone();
    rids.extend_from_slice(&arch);
    rids.sort_unstable();
    rids.dedup();
    let mems = txn.memories(&rids)?;
    let protected = protections(txn, &mems, now)?;
    let mut acts: HashMap<_, _> = txn.activations(&due)?.into_iter().collect();
    let mems: HashMap<_, _> = mems.into_iter().map(|m| (m.rid, m)).collect();
    for rid in due {
        let retention = protected.get(&rid).copied().unwrap_or_default();
        if let Some(m) = mems.get(&rid) {
            let act = acts.remove(&rid).unwrap_or_default();
            if settle(txn, m, act, retention != Protection::None, now)? {
                out.moved.push(rid);
            }
        }
    }
    for rid in arch {
        let retention = protected.get(&rid).copied().unwrap_or_default();
        let next = mems.get(&rid).and_then(|m| archive_check_at(m, retention, now));
        let archived = !mems.contains_key(&rid) || next.is_some_and(|at| at <= now);
        txn.set_archive(rid, next.filter(|&at| at > now), archived)?;
        out.archived += u32::from(archived);
    }
    Ok(out)
}

/// Runs the sweep of one agent's store to its end, a batch per lane operation; the resident code
/// index is told which memories moved. Returns the totals.
pub fn sweep_agent(engine: &Engine, agent: &AgentId) -> Result<Step, ApiError> {
    let Some((_, store)) = engine.stores.active(agent)? else {
        return Ok(Step::default());
    };
    let mut total = Step::default();
    loop {
        let now = engine.now();
        let (s, _) = engine
            .lanes
            .submit(agent, store.clone(), Priority::Maintenance, move |txn| step(txn, now))?;
        engine.codes.changed(agent, &s.moved);
        total.checked += s.checked;
        total.archived += s.archived;
        total.moved.extend(s.moved);
        if !s.more {
            total.more = false;
            return Ok(total);
        }
    }
}

/// The sleep cycle of one agent: the backfill of appraisal for an older store (decision D6), the
/// decay sweep, then (C6b) the daily entity consolidation, (C5) replay and the reflection check.
pub fn sleep_cycle(engine: &Engine, agent: &AgentId) -> Result<Step, ApiError> {
    super::appraise::backfill_agent(engine, agent)?;
    let step = sweep_agent(engine, agent)?;
    // C6b: the daily entity consolidation, then C5b replay; best effort like the reflection
    // check (the next cycle tries again).
    if let Ok(Some((_, store))) = engine.stores.active(agent) {
        let now = engine.now();
        let _ = engine.lanes.submit(agent, store, Priority::Maintenance, move |txn| {
            crate::write::merges::consolidate(txn, now)
        });
    }
    let _ = replay_agent(engine, agent);
    // C5: a background reflection once the unreflected salience passes the threshold (only
    // where a worker runs jobs).
    #[cfg(feature = "extraction")]
    if engine.cfg.extract_jobs {
        // Best effort: a failed check never fails the cycle (the next one checks again).
        if let Ok(Some((_, store))) = engine.stores.active(agent) {
            let (now, threshold) = (engine.now(), engine.cfg.reflection_threshold);
            let _ = engine.lanes.submit(agent, store, Priority::Maintenance, move |txn| {
                crate::ingest::reflection::enqueue_if_due(txn, threshold, now)
            });
        }
    }
    Ok(step)
}

/// C5b: one replay of the agent's store ([`super::replay`]) at maintenance priority.
pub fn replay_agent(engine: &Engine, agent: &AgentId) -> Result<super::replay::Replay, ApiError> {
    let batch = engine.cfg.replay_batch;
    let Some((_, store)) = engine.stores.active(agent)? else {
        return Ok(Default::default());
    };
    if batch == 0 {
        return Ok(Default::default());
    }
    let spec = engine.embedder().map(|e| e.space().clone());
    let now = engine.now();
    let (r, _) = engine.lanes.submit(agent, store, Priority::Maintenance, move |txn| {
        let space = match spec.as_ref() {
            Some(s) => s.find_space(&txn.spaces()?, false).map(|x| x.name.clone()),
            None => None,
        };
        super::replay::step(txn, space.as_deref(), batch, now)
    })?;
    Ok(r)
}

/// `Tier::Hot` as the tier of a memory not yet consolidated (the sweep never lowers those).
pub fn initial_tier() -> Tier {
    Tier::Hot
}

/// The sleep cycle of every active agent used within `recent_ms` (all when `None`); at most two
/// stores at a time would be opened by the walker, so this runs them one after the other.
pub fn sleep_all(engine: &Engine, recent_ms: Option<i64>) -> usize {
    let now = engine.now();
    let reg = engine.stores.backend().registry();
    let mut n = 0;
    let mut after: Option<AgentId> = None;
    while let Ok(page) = reg.stores(after.as_ref(), 200) {
        let Some(last) = page.last().map(|r| r.agent.clone()) else { break };
        for r in page.iter().filter(|r| r.state == AgentState::Active) {
            let recent = recent_ms.is_none_or(|w| r.last_used_at.unwrap_or(r.created_at) >= now - w);
            if recent && sleep_cycle(engine, &r.agent).is_ok() {
                n += 1;
            }
        }
        after = Some(last);
    }
    n
}
