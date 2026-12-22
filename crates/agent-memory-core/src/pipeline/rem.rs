//! Background review of a bank's older memories ("REM", v2.2 WP-5).
//!
//! Stage consolidate judges a memory once, when it is written, with the fast verifier alone. This
//! review walks the bank in the order it was written, a few memories per round, and gives each a
//! second look with the curator: it finds duplicates the verifier does not recognize, updates it
//! mistook for conflicts, and fixes that were needed more than once.
//!
//! For each memory, with every model running outside a transaction:
//!
//! 1. Find its mutual closest match in the whole bank ([`super::partner`]). None: nothing to do.
//! 2. Ask the verifier. If it says the newer replaces the older, that stands.
//! 3. If the two are twins (far closer to each other than to anything else), ask the curator.
//! 4. Close the older memory's validity, or turn a repeated fix into a lesson.
//!
//! The curator only *chooses*. Whatever text it writes is dropped: the memory that stays is one the
//! bank already held, word for word, so a review cannot invent or blur a fact. Nothing is retired
//! or deleted, so `as_of` reads before the review see what they saw. Rules, external memories,
//! events, pinned memories and everything about a forgotten person are left alone.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::enums::{Kind, Stage, Status, Tier};
use crate::model::memory::PINNED_TAG;
use crate::model::{short_ref, RefKind};
use crate::ports::{CuratorAction, ExistingMemoryView, IdSource, MemoryCurator};
use crate::read::privacy::Privacy;
use crate::runtime::lanes::Priority;
use crate::storage::*;

use super::consolidate::{self, by_time, judge, may_replace, ConsolidatePlan, Verdict};
use super::partner::{eligible, Finder, Partner, NEIGHBORS};
use super::{control, jobs};

/// Memories read per page of the walk.
const PAGE: u32 = 8;
/// How long the walk waits for a memory to come through the pipeline, which gives it its vector. One
/// still not through by then is passed over, so a failed job cannot hold up the bank.
const PIPELINE_WAIT: Millis = 24 * 60 * 60 * 1000;
/// Store meta: the last memory reviewed. The walk resumes after it.
pub const REVIEWED_KEY: &str = "rem_reviewed";
/// `created_by` of the lessons a review makes.
pub const ACTOR: &str = "pipeline:rem";
/// How long a round may start new reviews. A model call already running is allowed to finish.
pub const ROUND_BUDGET: Duration = Duration::from_secs(2);

/// What a round did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Review {
    pub reviewed: u64,
    /// Older memories closed because a newer one says the same or replaces it.
    pub merged: u64,
    /// Lessons made from a repeated fix.
    pub procedures: u64,
    /// The budget ran out before the end of the bank.
    pub more: bool,
}

/// What to do about one memory and its partner.
#[derive(Default)]
struct Decision {
    links: ConsolidatePlan,
    /// `(newer, older)`: the same fix twice.
    lesson: Option<(MemRid, MemRid)>,
}

/// Asks the curator what a newer memory means for the older one that is its twin.
fn ask(curator: &dyn MemoryCurator, newer: &Memory, older: &Memory) -> Decision {
    let view = ExistingMemoryView {
        r#ref: older.r#ref.clone(),
        kind: older.kind(),
        text: older.text.clone(),
        valid_from_ms: older.valid_from,
    };
    let mut d = Decision::default();
    let Ok(actions) = curator.reconcile(&newer.text, &[view]) else {
        return d;
    };
    match actions.first() {
        // Nothing to add to the bank: the older memory says it already.
        None | Some(CuratorAction::Supersede { .. }) => {
            if may_replace(newer, older) {
                d.links.record(newer, older, Verdict::Replaces(1.0));
            }
        }
        Some(CuratorAction::UpsertProcedure { .. }) => {
            if may_replace(newer, older) {
                d.lesson = Some((newer.rid, older.rid));
            }
        }
        // The curator calls true twins a conflict too often; conflicts are the verifier's to flag.
        Some(_) => {}
    }
    d
}

/// Decides about `m`; `None` when there is nothing to do.
fn decide(engine: &Engine, agent: &AgentId, store: &dyn Store, m: MemRid, now: Millis) -> Result<Option<Decision>, ApiError> {
    let found: Option<(Memory, Partner)> = {
        let txn = store.read()?;
        let Some(m) = txn.memories(&[m])?.into_iter().next() else {
            return Ok(None);
        };
        match Finder::open(engine, agent, txn.as_ref(), now)? {
            // Both members of a pair are visited; the one written later decides.
            Some(f) if f.reviewable(&m, now)? => f.partner(&m, &HashSet::new())?.filter(|p| p.memory.rid < m.rid).map(|p| (m, p)),
            _ => None,
        }
    };
    let Some((m, partner)) = found else { return Ok(None) };
    let (newer, older) = by_time(&m, &partner.memory);
    let verdict = match engine.verifier().filter(|v| v.ready()) {
        Some(v) => match judge(v.as_ref(), &[(newer, older)]) {
            Ok(j) => j.first().map_or(Verdict::Unclear, |j| j.0),
            Err(_) => Verdict::Unclear,
        },
        None => Verdict::Unclear,
    };
    let mut d = Decision::default();
    match (verdict, engine.curator().filter(|c| c.ready())) {
        (Verdict::Replaces(_), _) => {
            d.links.record(newer, older, verdict);
        }
        (_, Some(c)) if partner.twin => d = ask(c.as_ref(), newer, older),
        // Stage consolidate already wrote what the verifier alone can say.
        _ => {}
    }
    Ok((!d.links.is_empty() || d.lesson.is_some()).then_some(d))
}

/// Makes a lesson of a fix that was needed twice: the newer wording, replacing both. When the newer
/// one is a lesson already, or holds a detail or claim a copy would lose, it stays as it is and only
/// the older one closes.
fn write_lesson(txn: &mut dyn WriteTxn, ids: &dyn IdSource, (newer, older): (MemRid, MemRid), now: Millis) -> Result<Review, ApiError> {
    let rows = txn.memories(&[newer, older])?;
    let row = |rid| rows.iter().find(|m| m.rid == rid && eligible(m));
    let (Some(new), Some(old)) = (row(newer), row(older)) else {
        return Ok(Review::default());
    };
    if !may_replace(new, old) || new.valid_to.is_some() {
        return Ok(Review::default());
    }
    if new.kind() == Kind::Lesson || new.has_detail || new.triple.is_some() {
        let mut p = ConsolidatePlan::default();
        p.record(new, old, Verdict::Replaces(1.0));
        let (_, merged) = consolidate::apply_links(txn, &p, now)?;
        return Ok(Review {
            merged,
            ..Default::default()
        });
    }
    let about: Vec<NodeRid> = txn.mentions_in(&[newer, older])?.into_iter().map(|m| m.node).collect();
    let about = txn.nodes(&about)?.into_iter().map(|n| n.name).collect();
    let id = ids.uuid_v7(now);
    let (authority, stored_kind) = Kind::Lesson.authority_and_stored();
    // Everything else, such as trust, sensitivity and session, is the newer memory's.
    let memory = Memory {
        rid: MemRid(0),
        id,
        r#ref: short_ref(RefKind::Memory, &id),
        authority,
        stored_kind,
        stage: Stage::Received,
        status: Status::Active,
        tier: Tier::Hot,
        supersedes: Some(newer),
        valid_from: now,
        recorded_at: now,
        appraisal: Appraisal::default(),
        created_by: ACTOR.into(),
        row_version: 0,
        ..new.clone()
    };
    let trust = memory.trust;
    let link_hints = LinkHints {
        about,
        entity_kinds: vec![],
    };
    let rid = txn.insert_memories(&[NewMemory { memory, link_hints }])?[0];
    let mut links = Vec::new();
    for source in [newer, older] {
        for kind in [LinkType::Supersedes, LinkType::DerivedFrom] {
            links.push(Link {
                from: rid,
                kind,
                to: source,
                weight: 1.0,
                created_at: now,
            });
        }
    }
    txn.put_links(&links)?;
    let close = |rid| MemoryChange {
        rid,
        valid_to: Some(Some(now)),
        ..Default::default()
    };
    txn.update_memories(&[close(newer), close(older)])?;
    txn.enqueue(&[jobs::intake_job(JobKind::Encode, rid, trust, now)])?;
    Ok(Review {
        merged: 2,
        procedures: 1,
        ..Default::default()
    })
}

/// Reviews `m`, and again while that closes an older version of it: a fact may be there more than
/// twice.
fn review(engine: &Engine, agent: &AgentId, store: &std::sync::Arc<dyn Store>, m: MemRid) -> Result<Review, ApiError> {
    let mut done = Review::default();
    for _ in 0..NEIGHBORS {
        let now = engine.now();
        let Some(d) = decide(engine, agent, store.as_ref(), m, now)? else {
            break;
        };
        // The memories this would close.
        let touched: Vec<MemRid> = d
            .links
            .supersedes
            .iter()
            .map(|s| s.1)
            .chain(d.lesson.iter().flat_map(|l| [l.0, l.1]))
            .collect();
        let (ids, closing) = (engine.ids().clone(), touched.clone());
        let (r, _) = engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
            // Somebody asked to forget it while the models ran: write no copy of it.
            if !Privacy::load(txn)?.hidden_memories(txn, &closing)?.is_empty() {
                return Ok(Review::default());
            }
            // Somebody pinned it to keep it.
            if txn.memories(&closing)?.iter().any(|m| m.tags.iter().any(|t| t == PINNED_TAG)) {
                return Ok(Review::default());
            }
            let (_, merged) = consolidate::apply_links(txn, &d.links, now)?;
            let mut r = match d.lesson {
                Some(pair) => write_lesson(txn, ids.as_ref(), pair, now)?,
                None => Review::default(),
            };
            r.merged += merged;
            Ok(r)
        })?;
        engine.codes.changed(agent, &touched);
        done.merged += r.merged;
        done.procedures += r.procedures;
        if r.merged == 0 || touched.contains(&m) {
            break;
        }
    }
    Ok(done)
}

/// Whether the memory was written lately and has not been through the pipeline yet.
fn in_pipeline(store: &dyn Store, m: MemRid, now: Millis) -> Result<bool, ApiError> {
    let found = store.read()?.memories(&[m])?;
    Ok(found
        .iter()
        .any(|m| eligible(m) && m.stage < Stage::Consolidated && now < m.recorded_at + PIPELINE_WAIT))
}

/// Reviews an agent's next memories until `budget` is spent or the bank has been walked. Does
/// nothing without a verifier or a curator, or while the agent's pipeline is paused.
pub fn run_round(engine: &Engine, agent: &AgentId, budget: Duration) -> Result<Review, ApiError> {
    let mut total = Review::default();
    let able = engine.verifier().is_some_and(|v| v.ready()) || engine.curator().is_some_and(|c| c.ready());
    if !able || engine.pipeline.is_paused(agent) {
        return Ok(total);
    }
    let Some((_, store)) = engine.stores.active(agent)? else {
        return Ok(total);
    };
    let started = Instant::now();
    loop {
        let (mut at, page) = {
            let txn = store.read()?;
            let at: u64 = txn.meta_value(REVIEWED_KEY)?.and_then(|v| v.parse().ok()).unwrap_or(0);
            (at, txn.export_rids(ExportTable::Memory, at, PAGE)?)
        };
        if page.is_empty() {
            break;
        }
        let mut waiting = false;
        for rid in page {
            if in_pipeline(store.as_ref(), MemRid(rid), engine.now())? {
                waiting = true;
                break;
            }
            if started.elapsed() >= budget {
                total.more = true;
                break;
            }
            let r = review(engine, agent, &store, MemRid(rid))?;
            total.reviewed += 1;
            total.merged += r.merged;
            total.procedures += r.procedures;
            at = rid;
        }
        engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
            Ok(txn.set_meta_value(REVIEWED_KEY, &at.to_string())?)
        })?;
        if total.more || waiting {
            break;
        }
    }
    if total.reviewed > 0 {
        engine.telemetry().record_review(agent, &total);
    }
    Ok(total)
}

/// One round for every active agent, until `stop` is set. Returns the agents with new memories for
/// the pipeline. An agent whose round fails does not keep the others from theirs.
pub fn run_all_agents(engine: &Engine, budget: Duration, stop: &AtomicBool) -> Result<Vec<AgentId>, ApiError> {
    let mut wake = Vec::new();
    let mut failed = None;
    for agent in control::all_agents(engine)? {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        match run_round(engine, &agent, budget) {
            Ok(r) if r.procedures > 0 => wake.push(agent),
            Ok(_) => {}
            Err(e) => failed = Some(e),
        }
    }
    match failed {
        Some(e) if wake.is_empty() => Err(e),
        _ => Ok(wake),
    }
}
