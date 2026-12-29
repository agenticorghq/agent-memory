//! `maintain relearn`: takes back what a small local curator wrote itself and lets it read the
//! conversations again, now that it quotes them ([`crate::pipeline::listen`]).
//!
//! Up to `v2.1.0-alpha.8` that model wrote the memories a conversation taught, in its own words. It
//! invented some, repeated others with small changes and closed true memories in favor of both. For
//! one agent this:
//!
//! 1. closes each memory the model wrote. Its words are nobody's, and the conversation is still there;
//! 2. opens again what such a memory had closed, and sends it through stage consolidate, which closes
//!    it when something saved since replaces it. Where the verifier sees a disagreement and somebody
//!    did say all of the new one in one turn, the model was right for once: both stay as they are;
//! 3. queues the conversations from that time to be read again. What they say closes what it ended.
//!
//! Nothing is deleted, and `maintain relearn-undo` puts back every validity that is still as this left
//! it. What an agent saved itself, also through `Reconcile`, stays.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::enums::{Kind, Stage, Status};
use crate::model::export::ExportTable;
use crate::model::identity::CoreStatus;
use crate::model::memory::PINNED_TAG;
use crate::pipeline::{distill, jobs};
use crate::ports::Verifier;
use crate::runtime::lanes::Priority;
use crate::storage::*;

const PAGE: u32 = 256;
/// Pairs the verifier compares at once.
const BATCH: usize = 8;
/// Store meta: every validity this changed, for the way back.
const CHANGED_KEY: &str = "relearn_changed";
/// Below that of a new conversation, which is read first.
const PRIORITY: i64 = 50;

/// A memory's `valid_to` before and after.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Change {
    memory: MemRid,
    before: Option<Millis>,
    after: Option<Millis>,
}

impl Change {
    fn write(self) -> MemoryChange {
        MemoryChange {
            rid: self.memory,
            valid_to: Some(self.after),
            ..Default::default()
        }
    }
}

fn store_changes(changes: &[Change]) -> String {
    let at = |t: Option<Millis>| t.map_or("-".into(), |t| t.to_string());
    let row = |c: &Change| format!("{} {} {}", c.memory.0, at(c.before), at(c.after));
    changes.iter().map(row).collect::<Vec<_>>().join("\n")
}

fn stored_changes(txn: &dyn ReadTxn) -> Result<Vec<Change>, ApiError> {
    let row = |line: &str| {
        let mut parts = line.split(' ');
        Some(Change {
            memory: MemRid(parts.next()?.parse().ok()?),
            before: parts.next()?.parse().ok(),
            after: parts.next()?.parse().ok(),
        })
    };
    Ok(txn.meta_value(CHANGED_KEY)?.unwrap_or_default().lines().filter_map(row).collect())
}

/// What there is to do for one agent.
#[derive(Default)]
struct Plan {
    /// Current memories the model wrote.
    written: Vec<Memory>,
    /// What such memories closed.
    reopen: Vec<Memory>,
    /// Not opened again: a conversation says what replaced them, or they were saved again since.
    replaced: usize,
    /// Written ones left alone: pinned, or part of what the agent says about itself.
    kept: usize,
    /// To be read again.
    conversations: Vec<EpisodeRid>,
    /// None of the conversations from that time is stored any more.
    unheard: bool,
}

/// A memory the model closed, and the one it wrote instead.
struct Closed {
    old: Memory,
    new: Memory,
    /// The verifier says that the two disagree.
    disagree: bool,
    /// Somebody said every word of `new` in one turn.
    said: bool,
}

/// Whether the model wrote this memory: it was learned in the background, and it neither cites who
/// said it nor holds since it was said, as a quote does.
fn is_written(txn: &dyn ReadTxn, m: &Memory) -> Result<bool, ApiError> {
    Ok([distill::ACTOR, "pipeline:consolidate"].contains(&m.created_by.as_str())
        && m.valid_from == m.recorded_at
        && txn.evidence_of(&[m.rid])?.is_empty())
}

fn is_current(m: &Memory, now: Millis) -> bool {
    m.status == Status::Active && m.valid_at(now)
}

/// Every memory the model wrote, in the order written.
fn written(txn: &dyn ReadTxn) -> Result<BTreeMap<MemRid, Memory>, ApiError> {
    let mut found = BTreeMap::new();
    let mut after = 0;
    loop {
        let page = txn.export_rids(ExportTable::Memory, after, PAGE)?;
        let Some(last) = page.last() else { return Ok(found) };
        after = *last;
        for m in txn.memories(&page.into_iter().map(MemRid).collect::<Vec<_>>())? {
            if !m.is_rule() && is_written(txn, &m)? {
                found.insert(m.rid, m);
            }
        }
    }
}

/// What `written` closed and nothing else did, and how many of it somebody saved again since.
fn closed(txn: &dyn ReadTxn, written: &BTreeMap<MemRid, Memory>, now: Millis) -> Result<(Vec<Closed>, usize), ApiError> {
    let from: Vec<MemRid> = written.keys().copied().collect();
    let links = txn.links(&from, Direction::Out, Some(&[LinkType::Supersedes]), PAGE)?;
    let rids: BTreeSet<MemRid> = links.iter().map(|l| l.to).filter(|to| !written.contains_key(to)).collect();
    let (mut found, mut saved_again) = (vec![], 0);
    for old in txn.memories(&rids.into_iter().collect::<Vec<_>>())? {
        let by = txn.links(&[old.rid], Direction::In, Some(&[LinkType::Supersedes]), PAGE)?;
        let by: Option<Vec<&Memory>> = by.iter().map(|l| written.get(&l.from)).collect();
        // Something else may have replaced it as well, or somebody set its end.
        let new = by.and_then(|by| by.into_iter().find(|m| old.valid_to == Some(m.valid_from)));
        let Some(new) = new.filter(|_| old.status == Status::Active && !old.is_rule()) else {
            continue;
        };
        let twins = txn.memories(&txn.by_text_hash(old.text_hash)?)?;
        if twins.iter().any(|m| is_current(m, now) && !written.contains_key(&m.rid)) {
            saved_again += 1;
            continue;
        }
        found.push(Closed {
            new: new.clone(),
            old,
            disagree: false,
            said: false,
        });
    }
    found.sort_by_key(|c| c.old.rid);
    Ok((found, saved_again))
}

/// Goes through the conversations up to `until`, for those that have not been quoted yet. Marks what of `closed` one of
/// them replaces.
fn hear(txn: &dyn ReadTxn, until: Millis, closed: &mut [Closed], p: &mut Plan) -> Result<(), ApiError> {
    p.unheard = true;
    let mut after = 0;
    loop {
        let page = txn.export_rids(ExportTable::Episode, after, PAGE)?;
        let Some(last) = page.last() else { return Ok(()) };
        after = *last;
        for rid in page.into_iter().map(EpisodeRid) {
            let Some((episode, messages)) = txn.episode(rid)?.filter(|e| e.0.recorded_at <= until) else {
                continue;
            };
            p.unheard = false;
            let (_, turns, _) = distill::format_transcript(&messages, &distill::voices(txn, rid, &messages)?);
            for c in closed.iter_mut().filter(|c| c.disagree && episode.recorded_at <= c.new.recorded_at) {
                let new = distill::words(&c.new.text);
                c.said |= turns.iter().any(|t| new.is_subset(&t.1));
            }
            if txn.evidence_in(rid)?.is_empty() {
                p.conversations.push(rid);
            }
        }
    }
}

fn plan(store: &dyn Store, verifier: &dyn Verifier, now: Millis) -> Result<Plan, ApiError> {
    let mut p = Plan::default();
    let (written, mut closed) = {
        let txn = store.read()?;
        let written = written(txn.as_ref())?;
        let (closed, saved_again) = closed(txn.as_ref(), &written, now)?;
        p.replaced = saved_again;
        (written, closed)
    };
    let Some(until) = written.values().map(|m| m.recorded_at).max() else {
        return Ok(p);
    };
    // Without a snapshot open, as always when a model runs.
    for some in closed.chunks_mut(BATCH) {
        let texts: Vec<(&str, &str)> = some.iter().map(|c| (c.new.text.as_str(), c.old.text.as_str())).collect();
        let relations = verifier.relate(&texts).ok().flatten().unwrap_or_default();
        for (c, r) in some.iter_mut().zip(relations) {
            c.disagree = r.replaces + r.conflicts > 0.5 && c.new.text_hash != c.old.text_hash;
        }
    }

    let txn = store.read()?;
    hear(txn.as_ref(), until, &mut closed, &mut p)?;
    let (stay, reopen): (Vec<Closed>, Vec<Closed>) = closed.into_iter().partition(|c| c.said);
    p.replaced += stay.len();
    p.reopen = reopen.into_iter().map(|c| c.old).collect();
    let said: BTreeSet<MemRid> = stay.iter().map(|c| c.new.rid).collect();
    let core = txn.core_memories(&[CoreStatus::Candidate, CoreStatus::Probation, CoreStatus::Active])?;
    let core: BTreeSet<MemRid> = core.into_iter().map(|c| c.memory).collect();
    for m in written.into_values().filter(|m| is_current(m, now) && !said.contains(&m.rid)) {
        if core.contains(&m.rid) || m.tags.iter().any(|t| t == PINNED_TAG) {
            p.kept += 1;
        } else {
            p.written.push(m);
        }
    }
    Ok(p)
}

/// Runs the job for one agent, or only counts with `dry_run`. Returns its line of the report.
pub(super) fn run(engine: &Engine, agent: &AgentId, store: Arc<dyn Store>, now: Millis, dry_run: bool) -> Result<String, ApiError> {
    let verifier = engine.verifier().filter(|v| v.ready());
    let reads = engine.cfg.extract_jobs && engine.curator().is_some_and(|c| c.ready() && !c.writes());
    let (Some(verifier), true) = (verifier, reads) else {
        return Err(ApiError::unsupported(
            "this needs a server that learns from conversations with a local curator, and has a verifier",
        ));
    };
    let p = plan(store.as_ref(), verifier.as_ref(), now)?;
    if p.written.is_empty() && p.reopen.is_empty() {
        return Ok("ok nothing to do".into());
    }
    let lessons = p.written.iter().filter(|m| m.kind() == Kind::Lesson).count();
    let counts = format!(
        "{} written memories closed ({lessons} lessons), {} opened again that they had closed, {} conversations to read again; left alone: {} \
         closed ones that a conversation replaced or that were saved again, {} written ones that are pinned or part of the identity",
        p.written.len(),
        p.reopen.len(),
        p.conversations.len(),
        p.replaced,
        p.kept
    );
    if p.unheard {
        return Ok(format!(
            "nothing changed, no conversation from that time is stored any more. It would be: {counts}"
        ));
    }
    if dry_run {
        return Ok(format!("nothing changed. It would be: {counts}"));
    }
    let touched: Vec<MemRid> = p.written.iter().chain(&p.reopen).map(|m| m.rid).collect();
    engine
        .lanes
        .submit(agent, store, Priority::Maintenance, move |txn| apply(txn, &p, now))?;
    engine.codes.changed(agent, &touched);
    Ok(format!("ok {counts}"))
}

fn apply(txn: &mut dyn WriteTxn, p: &Plan, now: Millis) -> Result<(), ApiError> {
    let mut changes = stored_changes(txn)?;
    let ends = p.written.iter().map(|m| (m, Some(now))).chain(p.reopen.iter().map(|m| (m, None)));
    for (planned, after) in ends {
        // It may have changed since the plan was made.
        let row = txn.memories(&[planned.rid])?.into_iter().next();
        let Some(m) = row.filter(|m| m.valid_to == planned.valid_to && m.status == planned.status) else {
            continue;
        };
        let change = Change {
            memory: m.rid,
            before: m.valid_to,
            after,
        };
        let mut write = change.write();
        if after.is_none() && m.stage >= Stage::Consolidated {
            write.stage = Some(Stage::Linked);
            txn.enqueue(&[jobs::new_job_for(JobKind::Consolidate, &m, now)])?;
        }
        txn.update_memories(&[write])?;
        changes.push(change);
    }
    let read = |e: &EpisodeRid| NewJob {
        kind: JobKind::Extract,
        target: format!("e:{}", e.0),
        priority: PRIORITY,
        next_attempt_at: now,
    };
    txn.enqueue(&p.conversations.iter().map(read).collect::<Vec<_>>())?;
    Ok(txn.set_meta_value(CHANGED_KEY, &store_changes(&changes))?)
}

/// Puts back every validity that is still as [`run`] left it. What the conversations taught since stays: it is
/// what was said.
pub(super) fn undo(engine: &Engine, agent: &AgentId, store: Arc<dyn Store>, dry_run: bool) -> Result<String, ApiError> {
    let back = |txn: &dyn ReadTxn| -> Result<Vec<Change>, ApiError> {
        let mut back = vec![];
        for c in stored_changes(txn)?.into_iter().rev() {
            let as_left = txn.memories(&[c.memory])?.iter().any(|m| m.valid_to == c.after);
            if as_left {
                back.push(Change {
                    before: c.after,
                    after: c.before,
                    ..c
                });
            }
        }
        Ok(back)
    };
    let count = |changes: &[Change]| {
        let closed = changes.iter().filter(|c| c.after.is_some()).count();
        format!("{} opened again, {closed} closed again", changes.len() - closed)
    };
    if dry_run {
        let changes = back(store.read()?.as_ref())?;
        return Ok(format!("nothing changed. It would be: {}", count(&changes)));
    }
    let (changes, _) = engine.lanes.submit(agent, store, Priority::Maintenance, move |txn| {
        let changes = back(txn)?;
        txn.update_memories(&changes.iter().map(|c| c.write()).collect::<Vec<_>>())?;
        txn.set_meta_value(CHANGED_KEY, "")?;
        Ok(changes)
    })?;
    engine.codes.changed(agent, &changes.iter().map(|c| c.memory).collect::<Vec<_>>());
    Ok(format!("ok {}", count(&changes)))
}
