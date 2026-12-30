//! Background review of a bank's older memories ("REM", v2.2 WP-5).
//!
//! Stage consolidate judges a memory once, when it is written, with the fast verifier alone. This
//! review walks the bank in the order it was written, a few memories per round, and gives each a
//! second look with the curator: it finds duplicates the verifier does not recognize, updates it
//! mistook for conflicts, and fixes that were needed more than once.
//!
//! For each memory, with every model running outside a transaction:
//!
//! 1. Ask the verifier which older memory answers the same question, among the closest in meaning in
//!    the whole bank ([`super::neighbors`]). None: nothing to do.
//! 2. If it says that the newer one replaces the older, that stands, unless the curator is asked too and finds the
//!    older one surely true ([`consolidate::contested`]). Then the next closest is looked at.
//! 3. If it says that the two say the same, ask the curator.
//! 4. Close the older memory's validity, or turn a repeated fix into a lesson.
//!
//! The curator only *chooses*. Whatever text it writes is dropped: the memory that stays is one the
//! bank already held, word for word, so a review cannot invent or blur a fact. Nothing is retired
//! or deleted, so `as_of` reads before the review see what they saw. Rules, external memories,
//! events, pinned memories and everything about a forgotten person are left alone.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::enums::{Kind, Stage, Status, Tier};
use crate::model::memory::PINNED_TAG;
use crate::model::{short_ref, RefKind};
use crate::ports::{Choice, IdSource, MemoryCurator};
use crate::read::privacy::Privacy;
use crate::read::said_by::SaidBy;
use crate::runtime::lanes::Priority;
use crate::storage::*;
use agent_memory_proto::v1::MentionRole;

use super::consolidate::{self, by_time, matches, may_replace, verdict, view, ConsolidatePlan, Verdict, SURE};
use super::neighbors::{eligible, Finder, NEIGHBORS};
use super::{control, jobs, partial};

/// Replacement links read of one memory.
const LINKS: u32 = 32;
/// Memories read per page of the walk.
const PAGE: u32 = 8;
/// How long the walk waits for a memory to come through the pipeline, which gives it its vector. One
/// still not through by then is passed over, so a failed job cannot hold up the bank.
const PIPELINE_WAIT: Millis = 24 * 60 * 60 * 1000;
/// Store meta: the last memory reviewed. The walk resumes after it.
pub const REVIEWED_KEY: &str = "rem_reviewed";
/// `created_by` of the lessons a review makes.
pub const ACTOR: &str = "pipeline:rem";
/// How long a round takes. A curator call that runs out of time stops, and the next round goes on
/// with it. Loading a model that was idle comes on top, and so does asking the curator about what
/// the verifier would end.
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
    /// It ran out in the middle of a review, which a round soon after this one can finish.
    pub unfinished: bool,
}

/// What to do about one memory and its best match.
#[derive(Default)]
struct Decision {
    links: ConsolidatePlan,
    /// `(newer, older)`: the same fix twice.
    lesson: Option<(MemRid, MemRid)>,
}

/// What is left of a round.
struct Time {
    until: Instant,
    /// The longest step so far: the next one is not started if it would end too late.
    step: Duration,
}

impl Time {
    fn is_up(&self) -> bool {
        Instant::now() + self.step > self.until
    }
}

/// Asks the curator what a newer memory means for the older one that says the same, `sure` or not. `None`
/// when the round ended first.
fn ask(curator: &dyn MemoryCurator, newer: &Memory, older: &Memory, sure: bool, time: &mut Time) -> Option<Decision> {
    let started = Instant::now();
    curator.warm();
    time.until += started.elapsed();
    let mut d = Decision::default();
    let Ok(choice) = curator.choose(&newer.text, &[view(older)], time.until) else {
        return Some(d);
    };
    let covered = matches!(choice?, Choice::Nothing | Choice::Supersede);
    if !may_replace(newer, older) {
        return Some(d);
    }
    if choice == Some(Choice::UpsertProcedure) {
        d.lesson = Some((newer.rid, older.rid));
    } else if covered || sure {
        // Nothing to add to the bank: the older memory says it already. The curator calls true twins a
        // conflict too often to be heard against a sure verifier.
        d.links.record(newer, older, Verdict::Replaces(1.0));
    }
    Some(d)
}

/// Decides about `m`; an empty decision when there is nothing to do, `None` when time ran out.
fn decide(engine: &Engine, agent: &AgentId, store: &dyn Store, m: MemRid, time: &mut Time) -> Result<Option<Decision>, ApiError> {
    let (started, now) = (Instant::now(), engine.now());
    let found: Option<(Memory, Vec<Memory>, SaidBy)> = {
        let txn = store.read()?;
        let Some(m) = txn.memories(&[m])?.into_iter().next() else {
            return Ok(Some(Decision::default()));
        };
        match Finder::open(engine, agent, txn.as_ref(), now)? {
            Some(f) if f.reviewable(&m, now)? => match f.nearest(&m)? {
                Some(mut near) => {
                    // Where one of the two has ended a part of the other, both stay open and nothing more is to be done.
                    let ended = txn.links(
                        &[m.rid],
                        Direction::Both,
                        Some(&[LinkType::Supersedes, LinkType::DerivedFrom]),
                        LINKS,
                    )?;
                    near.retain(|n| !ended.iter().any(|l| l.from == n.rid || l.to == n.rid));
                    let rids: Vec<MemRid> = std::iter::once(m.rid).chain(near.iter().map(|n| n.rid)).collect();
                    let said_by = SaidBy::load(txn.as_ref(), &rids)?;
                    Some((m, near, said_by))
                }
                None => None,
            },
            _ => None,
        }
    };
    let best = found.and_then(|(m, mut near, said_by)| {
        // Both members of a pair are visited; the one written later decides.
        near.retain(|n| n.rid < m.rid);
        let v = engine.verifier().filter(|v| v.ready())?;
        Some((matches(v.as_ref(), &m, &near, &said_by)?, m, said_by))
    });
    time.step = time.step.max(started.elapsed());
    let mut d = Decision::default();
    let Some((found, m, said_by)) = best else {
        return Ok(Some(d));
    };
    let curator = engine.curator().filter(|c| c.ready());
    // Asked at once, and not counted: the answer isn't kept, so a round that ended here would begin the next one here.
    let asked = Instant::now();
    let contested = curator.map(|c| consolidate::contested(engine, c.as_ref(), &m, &found, &said_by));
    time.until += asked.elapsed();
    for best in found {
        if contested.as_ref().is_some_and(|c| c.contains(&best.memory.rid)) {
            continue;
        }
        let (newer, older) = by_time(&m, &best.memory);
        match (verdict(&best.relation, newer, older), curator) {
            (v @ Verdict::Replaces(_), _) => {
                if !d.links.record_part(newer, older, v, &said_by, curator.map(|c| c.as_ref())) {
                    d.links.record(newer, older, v);
                }
            }
            // The same from two people is no repetition: it holds for both. News that names one part of the older
            // memory does not say all it says.
            (Verdict::Supports(_), Some(c)) if !said_by.differ(newer, older) && !partial::ends_one_part(newer, older, &said_by) => {
                let sure = best.relation.covers() >= SURE;
                return Ok(ask(c.as_ref(), newer, older, sure, time));
            }
            // Stage consolidate already wrote what the verifier alone can say.
            _ => {}
        }
        break;
    }
    Ok(Some(d))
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
        let (_, merged) = consolidate::apply_links(txn, &p, None, now)?;
        return Ok(Review {
            merged,
            ..Default::default()
        });
    }
    let mentions = txn.mentions_in(&[newer, older])?;
    // The words are the newer one's, so whoever said that says this.
    let speaker = mentions.iter().find(|m| m.memory == newer && m.role == MentionRole::Author as i32);
    let about: Vec<NodeRid> = mentions
        .iter()
        .map(|m| m.node)
        .filter(|n| speaker.is_none_or(|s| s.node != *n))
        .collect();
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
    if let Some(speaker) = speaker {
        txn.put_mentions(&[MentionWrite {
            node: speaker.node,
            memory: rid,
            role: speaker.role,
            at: now,
        }])?;
    }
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
fn review(engine: &Engine, agent: &AgentId, store: &std::sync::Arc<dyn Store>, m: MemRid, time: &mut Time) -> Result<Review, ApiError> {
    let mut done = Review::default();
    for _ in 0..NEIGHBORS {
        let decided = if time.is_up() {
            None
        } else {
            decide(engine, agent, store.as_ref(), m, time)?
        };
        let Some(d) = decided else {
            done.unfinished = true;
            break;
        };
        if d.links.is_empty() && d.lesson.is_none() {
            break;
        }
        let now = engine.now();
        // The memories this would close.
        let touched: Vec<MemRid> = d
            .links
            .supersedes
            .iter()
            .map(|s| s.1)
            .chain(d.links.shortened.iter().map(|s| s.1))
            .chain(d.lesson.iter().flat_map(|l| [l.0, l.1]))
            .collect();
        let (ids, closing) = (engine.ids().clone(), touched.clone());
        let in_part = !d.links.partial_supersedes.is_empty();
        let (r, _) = engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
            // Somebody asked to forget it while the models ran: write no copy of it.
            if !Privacy::load(txn)?.hidden_memories(txn, &closing)?.is_empty() {
                return Ok(Review::default());
            }
            // Somebody pinned it to keep it.
            if txn.memories(&closing)?.iter().any(|m| m.tags.iter().any(|t| t == PINNED_TAG)) {
                return Ok(Review::default());
            }
            let (_, merged) = consolidate::apply_links(txn, &d.links, None, now)?;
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
        if (r.merged == 0 && !in_part) || touched.contains(&m) {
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
/// nothing without a verifier, or while the agent's pipeline is paused.
pub fn run_round(engine: &Engine, agent: &AgentId, budget: Duration) -> Result<Review, ApiError> {
    let mut total = Review::default();
    if !engine.verifier().is_some_and(|v| v.ready()) || engine.pipeline.is_paused(agent) {
        return Ok(total);
    }
    let Some((_, store)) = engine.stores.active(agent)? else {
        return Ok(total);
    };
    let mut time = Time {
        until: Instant::now() + budget,
        step: Duration::ZERO,
    };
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
            if time.is_up() {
                total.more = true;
                break;
            }
            let r = review(engine, agent, &store, MemRid(rid), &mut time)?;
            total.merged += r.merged;
            total.procedures += r.procedures;
            if r.unfinished {
                (total.more, total.unfinished) = (true, true);
                break;
            }
            total.reviewed += 1;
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

/// What the rounds of all agents leave to do.
#[derive(Debug, Default)]
pub struct Rounds {
    /// Agents with new memories for the pipeline.
    pub wake: Vec<AgentId>,
    /// The agent whose review stopped halfway. The next rounds should come soon and start with it.
    pub unfinished: Option<AgentId>,
}

/// One round for every active agent, `first` before the others, until `stop` is set or a review stops
/// halfway: the curator remembers only the last question it could not finish, so another agent's
/// question would make that review start over. An agent whose round fails does not keep the others
/// from theirs.
pub fn run_all_agents(engine: &Engine, budget: Duration, first: Option<&AgentId>, stop: &AtomicBool) -> Result<Rounds, ApiError> {
    let mut rounds = Rounds::default();
    let mut failed = None;
    let mut agents = control::all_agents(engine)?;
    if let Some(at) = agents.iter().position(|a| Some(a) == first) {
        agents.rotate_left(at);
    }
    for agent in agents {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        match run_round(engine, &agent, budget) {
            Ok(r) => {
                if r.procedures > 0 {
                    rounds.wake.push(agent.clone());
                }
                if r.unfinished {
                    rounds.unfinished = Some(agent);
                    break;
                }
            }
            Err(e) => failed = Some(e),
        }
    }
    match failed {
        Some(e) if rounds.wake.is_empty() && rounds.unfinished.is_none() => Err(e),
        _ => Ok(rounds),
    }
}
