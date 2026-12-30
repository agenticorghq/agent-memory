//! A list from which news took an item away goes on as a memory of its own, without the item.
//!
//! The list as it was told ends when the news begins to hold, so a question about an earlier time still gets it, and what is
//! asked now, compared later or exported needs to know nothing of the change. The new memory has only words of the old one
//! ([`partial::rest`]), and all that was known about that: who said it, where it came from, whom it can be shown to.

use std::collections::{BTreeSet, HashSet};

use crate::error::ApiError;
use crate::model::enums::{RetiredReason, Stage, Status, Tier};
use crate::model::{short_ref, RefKind};
use crate::ports::uuid_v7_from;
use crate::proto::v1::MentionRole;
use crate::storage::*;
use crate::text::text_hash;
use crate::write::intake::search_extra;

use super::consolidate::may_replace;
use super::neighbors::eligible;
use super::{jobs, partial, retold};

/// `created_by` of what is left of a list. Its `supersedes` is the list as it was told, also when it was shortened more than once.
pub(crate) const ACTOR: &str = "pipeline:partial";
/// How many items may be taken from one list: each is a source of what is left, and recall follows only so many.
const NEWS: usize = 16;

/// `before` is how often the list was shortened so far: news that was taken back can shorten it again.
fn id_of(old: &Memory, news: &Memory, before: usize, now: Millis) -> crate::ports::Uuid {
    let mut hash = blake3::Hasher::new_derive_key("agent-memory rest of a list v1");
    hash.update(&old.id.0);
    hash.update(&news.id.0);
    hash.update(&before.to_le_bytes());
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash.finalize().as_bytes()[..16]);
    uuid_v7_from(now, bytes)
}

/// Ends `older` and writes what `newer` leaves of it. If other news shortened it since the two were compared, what is left of
/// it is shortened further, or ends if the news takes its last item. Returns whether that is done.
pub(super) fn apply(txn: &mut dyn WriteTxn, newer: MemRid, older: MemRid, weight: f32, now: Millis) -> Result<bool, ApiError> {
    let rows = txn.memories(&[newer, older])?;
    let row = |rid| rows.iter().find(|m| m.rid == rid && eligible(m));
    let (Some(new), Some(told)) = (row(newer), row(older)) else {
        return Ok(false);
    };
    cut(txn, new, told, weight, now)
}

fn cut(txn: &mut dyn WriteTxn, new: &Memory, told: &Memory, weight: f32, now: Millis) -> Result<bool, ApiError> {
    let old = latest(txn, told.clone())?;
    let again = old.rid != told.rid;
    // News that is only read now may be older than what has shortened the list already. Both hold.
    let mut open = told.clone();
    open.valid_to = None;
    if old.valid_to.is_some() || !(may_replace(new, &old) || again && may_replace(new, &open)) {
        return Ok(false);
    }
    let sources = txn.links(&[old.rid], Direction::Out, Some(&[LinkType::DerivedFrom]), u32::MAX)?;
    if sources.iter().any(|l| l.to == new.rid) {
        return Ok(true);
    }
    if let Some(rest) = partial::rest(&new.text, &old.text) {
        let done = sources.len() <= NEWS;
        if done {
            write(txn, new, &old, rest.text, weight, now)?;
        }
        return Ok(done);
    }
    let Some(planned) = partial::rest(&new.text, &told.text).filter(|_| again) else {
        return Ok(false);
    };
    match planned.is_all_of(&old.text) {
        Some(true) => retold::end(txn, new.rid, &old, now)?,
        Some(false) => return Ok(false),
        // Other news has taken the same item, and this says so too.
        None => txn.put_links(&[Link {
            from: old.rid,
            kind: LinkType::DerivedFrom,
            to: new.rid,
            weight: 1.0,
            created_at: now,
        }])?,
    }
    Ok(true)
}

/// The list as it was told that `m` is what is left of, or `m` itself.
pub(crate) fn told(m: &Memory) -> MemRid {
    m.supersedes.filter(|_| m.created_by == ACTOR).unwrap_or(m.rid)
}

/// All that was ever left of the list `list`.
pub(crate) fn rests(txn: &dyn ReadTxn, list: MemRid) -> Result<Vec<Memory>, StoreError> {
    let after = txn.links(&[list], Direction::In, Some(&[LinkType::Supersedes]), u32::MAX)?;
    let mut rests = txn.memories(&after.into_iter().map(|l| l.from).collect::<Vec<_>>())?;
    rests.retain(|m| m.created_by == ACTOR && m.supersedes == Some(list));
    Ok(rests)
}

/// What is left of `m` if it was shortened, or `m`.
pub(crate) fn latest(txn: &dyn ReadTxn, m: Memory) -> Result<Memory, StoreError> {
    if m.valid_to.is_none() {
        return Ok(m);
    }
    let open = |m: &Memory| eligible(m) && m.valid_to.is_none();
    Ok(rests(txn, told(&m))?.into_iter().find(open).unwrap_or(m))
}

/// The memory that `rid` goes on as: what is left of it, or itself.
pub(super) fn now_as(txn: &dyn ReadTxn, rid: MemRid) -> Result<MemRid, ApiError> {
    Ok(match txn.memories(&[rid])?.pop() {
        Some(m) => latest(txn, m)?.rid,
        None => rid,
    })
}

/// Whether what is left of a list is among the memories that wait to be found by their meaning. What was told next may bear on
/// it, so that is compared after.
pub(super) fn waits(txn: &dyn ReadTxn, leases: &[Lease]) -> Result<bool, ApiError> {
    let encoded = leases.iter().filter(|l| l.kind == JobKind::Encode);
    let rids: Vec<MemRid> = encoded.filter_map(|l| jobs::parse_target(&l.target)).collect();
    Ok(txn.memories(&rids)?.iter().any(|m| m.created_by == ACTOR))
}

/// `selected` and what is to be forgotten with it: what is left of a list says what the list said. To delete that for good is to
/// delete the list too.
pub(crate) fn with_rests(txn: &dyn ReadTxn, selected: Vec<Memory>, purge: bool) -> Result<Vec<Memory>, ApiError> {
    let mut seen: HashSet<MemRid> = selected.iter().map(|m| m.rid).collect();
    let mut more = Vec::new();
    for m in &selected {
        let list = if purge { told(m) } else { m.rid };
        more.extend(txn.memories(&[list])?);
        more.extend(rests(txn, list)?);
    }
    more.retain(|m| seen.insert(m.rid));
    Ok(selected.into_iter().chain(more).collect())
}

/// Before `gone` is retracted or deleted: a list that it had shortened is what it is without that news. Returns the ids of what
/// changed.
pub(crate) fn undo(txn: &mut dyn WriteTxn, gone: &[Memory], now: Millis) -> Result<Vec<String>, ApiError> {
    let goes: HashSet<MemRid> = gone.iter().map(|m| m.rid).collect();
    let lists: BTreeSet<MemRid> = left_by(txn, &goes.iter().copied().collect::<Vec<_>>())?.iter().map(told).collect();
    let mut changed = Vec::new();
    for list in txn.memories(&lists.into_iter().filter(|rid| !goes.contains(rid)).collect::<Vec<_>>())? {
        let last = latest(txn, list.clone())?;
        // Otherwise the whole list has ended since.
        if eligible(&list) && last.rid != list.rid && !goes.contains(&last.rid) {
            changed.extend(cut_again(txn, &list, &last, &goes, now)?);
        }
    }
    Ok(changed)
}

/// The reverse, once `m`, retracted at `when`, is restored: what was left of it is current again, and what it had taken from a
/// list goes again. Returns the ids of what changed.
pub(crate) fn redo(txn: &mut dyn WriteTxn, m: &Memory, when: Option<Millis>, now: Millis) -> Result<Vec<String>, ApiError> {
    let with_it = |rest: &&Memory| rest.status == Status::Retired && rest.retired_at == when;
    let mut changed = Vec::new();
    if let Some(last) = rests(txn, m.rid)?.iter().filter(with_it).find(|rest| rest.valid_to.is_none()) {
        changed = cut_again(txn, m, last, &HashSet::new(), now)?;
    }
    let left = left_by(txn, &[m.rid])?;
    let lists: BTreeSet<MemRid> = left.iter().filter(with_it).map(told).filter(|list| *list != m.rid).collect();
    // It may have ended itself since it shortened them.
    let mut news = m.clone();
    (news.status, news.valid_to) = (Status::Active, None);
    for list in txn.memories(&lists.into_iter().collect::<Vec<_>>())?.iter().filter(|m| eligible(m)) {
        cut(txn, &news, list, 1.0, now)?;
        changed.push(list.id.hyphenated());
        changed.extend(rests(txn, list.rid)?.iter().map(|rest| rest.id.hyphenated()));
    }
    Ok(changed)
}

/// What is left of lists because of `news`.
fn left_by(txn: &dyn ReadTxn, news: &[MemRid]) -> Result<Vec<Memory>, ApiError> {
    let from = txn.links(news, Direction::In, Some(&[LinkType::DerivedFrom]), u32::MAX)?;
    let mut left = txn.memories(&from.into_iter().map(|l| l.from).collect::<Vec<_>>())?;
    left.retain(|m| m.created_by == ACTOR);
    Ok(left)
}

/// Opens `list` as it was told and takes from it what the news behind `last` took, without `goes` and what was retracted.
fn cut_again(txn: &mut dyn WriteTxn, list: &Memory, last: &Memory, goes: &HashSet<MemRid>, now: Millis) -> Result<Vec<String>, ApiError> {
    let rests_before = rests(txn, list.rid)?;
    let mut changes = vec![MemoryChange {
        rid: list.rid,
        valid_to: Some(None),
        ..Default::default()
    }];
    changes.extend(rests_before.iter().filter(|m| m.status == Status::Active).map(|m| MemoryChange {
        rid: m.rid,
        status: Some((Status::Retired, Some(RetiredReason::Retracted), Some(now))),
        ..Default::default()
    }));
    txn.update_memories(&changes)?;
    let sources = txn.links(&[last.rid], Direction::Out, Some(&[LinkType::DerivedFrom]), u32::MAX)?;
    let mut news = txn.memories(&sources.iter().map(|l| l.to).filter(|rid| !goes.contains(rid)).collect::<Vec<_>>())?;
    let mut stand = HashSet::new();
    for m in news.iter().filter(|m| m.rid != list.rid) {
        if stands(txn, m.clone(), goes)? {
            stand.insert(m.rid);
        }
    }
    news.retain(|m| stand.contains(&m.rid));
    news.sort_by_key(|m| (m.valid_from, m.rid));
    for mut m in news {
        m.valid_to = None;
        if let Some(told) = txn.memories(&[list.rid])?.first() {
            cut(txn, &m, told, 1.0, now)?;
        }
    }
    let mut changed: Vec<String> = rests(txn, list.rid)?.iter().map(|m| m.id.hyphenated()).collect();
    changed.push(list.id.hyphenated());
    Ok(changed)
}

/// Whether `m` is still said, by itself or by the memory that it was merged into. It may have ended: the item went all the same.
fn stands(txn: &dyn ReadTxn, mut m: Memory, goes: &HashSet<MemRid>) -> Result<bool, ApiError> {
    let mut seen = HashSet::new();
    while m.retired_reason == Some(RetiredReason::Merged) && seen.insert(m.rid) {
        let into = txn.links(&[m.rid], Direction::Out, Some(&[LinkType::SameEvent]), 1)?;
        let Some(next) = txn.memories(&into.iter().map(|l| l.to).collect::<Vec<_>>())?.pop() else {
            return Ok(false);
        };
        m = next;
    }
    Ok(m.status == Status::Active && !goes.contains(&m.rid))
}

fn write(txn: &mut dyn WriteTxn, new: &Memory, old: &Memory, text: String, weight: f32, now: Millis) -> Result<(), ApiError> {
    let mentions = txn.mentions_in(&[old.rid])?;
    let kept = [MentionRole::Author as i32, MentionRole::Source as i32];
    let (roles, about): (Vec<_>, Vec<_>) = mentions.into_iter().partition(|m| kept.contains(&m.role));
    // It is still about what somebody filed the list under, but no longer about the names that went.
    let about: Vec<NodeRid> = about.iter().map(|m| m.node).collect();
    let gone = |name: &str| old.text.contains(name) && !text.contains(name);
    let mut about: Vec<String> = txn.nodes(&about)?.into_iter().map(|n| n.name).collect();
    about.retain(|name| !gone(name));
    let names: Vec<&str> = about.iter().map(String::as_str).collect();
    let id = id_of(old, new, rests(txn, told(old))?.len(), now);
    let from = new.valid_from.max(old.valid_from);
    let memory = Memory {
        rid: MemRid(0),
        id,
        r#ref: short_ref(RefKind::Memory, &id),
        text_hash: text_hash(&text),
        search_extra: search_extra(&names, &old.tags),
        text,
        stage: Stage::Received,
        tier: Tier::Hot,
        supersedes: Some(told(old)),
        valid_from: from,
        recorded_at: now,
        appraisal: Appraisal::default(),
        created_by: ACTOR.into(),
        row_version: 0,
        ..old.clone()
    };
    let link_hints = LinkHints {
        about,
        entity_kinds: vec![],
    };
    let rid = txn.insert_memories(&[NewMemory { memory, link_hints }])?[0];
    let roles: Vec<MentionWrite> = roles
        .iter()
        .map(|m| MentionWrite {
            node: m.node,
            memory: rid,
            role: m.role,
            at: now,
        })
        .collect();
    txn.put_mentions(&roles)?;
    let evidence = txn.evidence_of(&[old.rid])?;
    let captured = if old.origin == Origin::Capture {
        txn.linked_messages_of(&[old.rid])?
    } else {
        vec![]
    };
    for citation in evidence.into_iter().chain(captured) {
        txn.put_evidence(rid, citation.episode, &[citation.seq])?;
    }

    let link = |from, kind, to, weight| Link {
        from,
        kind,
        to,
        weight,
        created_at: now,
    };
    let mut links = vec![
        link(rid, LinkType::Supersedes, old.rid, 1.0),
        link(new.rid, LinkType::Supersedes, old.rid, weight),
        link(rid, LinkType::DerivedFrom, new.rid, 1.0),
    ];
    // What is left has the list as it was told and all news about it as its sources, not what was left before.
    if old.created_by == ACTOR {
        links.push(link(rid, LinkType::Supersedes, told(old), 1.0));
        for l in txn.links(&[old.rid], Direction::Out, Some(&[LinkType::DerivedFrom]), u32::MAX)? {
            links.push(link(rid, LinkType::DerivedFrom, l.to, 1.0));
        }
    } else {
        links.push(link(rid, LinkType::DerivedFrom, old.rid, 1.0));
    }
    // Whatever disputes the list or has ended a part of it still does.
    for l in txn.links(
        &[old.rid],
        Direction::Both,
        Some(&[LinkType::Contradicts, LinkType::Supersedes]),
        32,
    )? {
        let other = if l.from == old.rid { l.to } else { l.from };
        let open = txn.memories(&[other])?.iter().any(|m| eligible(m) && m.valid_to.is_none());
        if other != new.rid && open {
            let (from, to) = if l.from == old.rid { (rid, other) } else { (other, rid) };
            links.push(link(from, l.kind, to, l.weight));
        }
    }
    txn.put_links(&links)?;
    txn.update_memories(&[MemoryChange {
        rid: old.rid,
        valid_to: Some(Some(from)),
        ..Default::default()
    }])?;
    txn.enqueue(&[jobs::intake_job(JobKind::Encode, rid, old.trust, now)])?;
    Ok(())
}
