//! Turn-start commitments and touch-triggered reminders. Reading either leaves the watchpoint unchanged.

use std::collections::HashSet;

use crate::model::enums::Trust;
use crate::model::notes::{fired, Touch};
use crate::read::privacy::Privacy;
use crate::sanitize::for_render;
use crate::storage::*;

/// The display limit for legacy touch reminders.
pub const MAX_REMINDERS: usize = 5;
const MAX_BRIEF_CANDIDATES: usize = 32;
const PENDING_PAGE: u32 = 128;

pub(crate) struct Reminders {
    pub(crate) due: Vec<Watchpoint>,
    pub(crate) touched: Vec<Watchpoint>,
    pub(crate) next_due: Option<Millis>,
    pub(crate) remaining_due: u32,
    pub(crate) remaining_touched: u32,
}

/// A defer starts a new occurrence. Acknowledging leaves its key intact, so a host can retry.
pub(crate) fn delivery_key(w: &Watchpoint) -> Option<String> {
    let schedule = w.schedule.as_ref()?;
    if w.done_at.is_some() || schedule.cancelled || w.trust == Trust::External {
        return None;
    }
    let mut hash = blake3::Hasher::new();
    hash.update(&w.id.0);
    hash.update(&schedule.due_at.to_be_bytes());
    hash.update(&schedule.revision.to_be_bytes());
    Some(hash.finalize().to_hex().to_string())
}

pub(crate) fn state(w: &Watchpoint, now: Millis) -> Option<&'static str> {
    let schedule = w.schedule.as_ref()?;
    Some(if schedule.cancelled {
        "cancelled"
    } else if w.done_at.is_some() {
        "completed"
    } else if schedule.acknowledged_at.is_some() {
        "acknowledged"
    } else if schedule.due_at <= now {
        "due"
    } else {
        "scheduled"
    })
}

fn hidden_text(privacy: &Privacy, w: &Watchpoint) -> bool {
    [Some(w.text.as_str()), w.on_file_glob.as_deref(), w.on_tool.as_deref()]
        .into_iter()
        .flatten()
        .any(|text| privacy.hides_text(text))
}

fn hidden_owners(txn: &dyn ReadTxn, privacy: &Privacy, owners: &[NodeRid]) -> Result<HashSet<NodeRid>, StoreError> {
    let merged = txn.merged_into(owners)?;
    let mut rids: Vec<_> = owners.iter().copied().chain(merged.iter().map(|(_, survivor)| *survivor)).collect();
    rids.sort_unstable();
    rids.dedup();
    let mut hidden: HashSet<_> = rids.iter().copied().filter(|&rid| privacy.hides_node(rid)).collect();
    hidden.extend(txn.nodes(&rids)?.into_iter().filter(|n| privacy.hides_text(&n.name)).map(|n| n.rid));
    for (member, survivor) in merged {
        if hidden.contains(&survivor) {
            hidden.insert(member);
        }
    }
    Ok(hidden)
}

pub(crate) fn visible(txn: &dyn ReadTxn, privacy: &Privacy, w: &Watchpoint) -> Result<bool, StoreError> {
    if privacy.is_empty() {
        return Ok(true);
    }
    if hidden_text(privacy, w) {
        return Ok(false);
    }
    match w.on_entity {
        Some(owner) => Ok(!hidden_owners(txn, privacy, &[owner])?.contains(&owner)),
        None => Ok(true),
    }
}

pub(crate) fn retain_visible(txn: &dyn ReadTxn, privacy: &Privacy, watches: &mut Vec<Watchpoint>) -> Result<(), StoreError> {
    if privacy.is_empty() {
        return Ok(());
    }
    let mut owners: Vec<NodeRid> = watches.iter().filter_map(|w| w.on_entity).collect();
    owners.sort_unstable();
    owners.dedup();
    let hidden = hidden_owners(txn, privacy, &owners)?;
    watches.retain(|w| !hidden_text(privacy, w) && !w.on_entity.is_some_and(|rid| hidden.contains(&rid)));
    Ok(())
}

/// Visit eligible pending occurrences in deadline/ref order. The visitor can stop at any point.
pub(crate) fn scan_pending(
    txn: &dyn ReadTxn,
    privacy: &Privacy,
    after_due: Option<Millis>,
    through_due: Option<Millis>,
    mut visit: impl FnMut(Watchpoint) -> bool,
) -> Result<(), StoreError> {
    let mut offset = 0;
    loop {
        let mut page = txn.pending_watches_window(after_due, through_due, offset, PENDING_PAGE)?;
        let total = page.len() as u32;
        retain_visible(txn, privacy, &mut page)?;
        for w in page {
            if w.trust != Trust::External && !visit(w) {
                return Ok(());
            }
        }
        if total < PENDING_PAGE {
            return Ok(());
        }
        offset += total;
    }
}

pub(crate) fn candidates(
    txn: &dyn ReadTxn,
    entities: &[NodeRid],
    files: &[String],
    tools: &[String],
    privacy: &Privacy,
    now: Millis,
    person: Option<NodeRid>,
) -> Result<Reminders, StoreError> {
    let mut owners: HashSet<NodeRid> = txn.self_node()?.map(|n| n.rid).into_iter().collect();
    if let Some(person) = person.filter(|&rid| !privacy.hides_node(rid)) {
        owners.insert(person);
        owners.extend(txn.merged_members(person)?);
    }
    let owned = |w: &Watchpoint| w.on_entity.is_some_and(|rid| owners.contains(&rid));
    let mut due = Vec::new();
    let mut remaining_due = 0u32;
    scan_pending(txn, privacy, None, Some(now), |w| {
        if !owned(&w) {
            return true;
        }
        if due.len() < MAX_BRIEF_CANDIDATES {
            due.push(w);
        } else {
            remaining_due = remaining_due.saturating_add(1);
        }
        true
    })?;
    let mut next_due = None;
    scan_pending(txn, privacy, Some(now), None, |w| {
        if !owned(&w) {
            return true;
        }
        next_due = w.schedule.map(|schedule| schedule.due_at);
        false
    })?;

    let touches = Touch { entities, files, tools };
    let all = matching(txn, &touches, privacy)?;
    let hits = fired(&all, &touches, usize::MAX);
    let remaining_touched = u32::try_from(hits.len().saturating_sub(MAX_BRIEF_CANDIDATES)).unwrap_or(u32::MAX);
    let touched = hits.into_iter().take(MAX_BRIEF_CANDIDATES).cloned().collect();
    Ok(Reminders {
        due,
        touched,
        next_due,
        remaining_due,
        remaining_touched,
    })
}

fn matching(txn: &dyn ReadTxn, touch: &Touch<'_>, privacy: &Privacy) -> Result<Vec<Watchpoint>, StoreError> {
    if touch.entities.is_empty() && touch.files.is_empty() && touch.tools.is_empty() {
        return Ok(vec![]);
    }
    let mut all = txn.touch_watchpoints(true)?;
    retain_visible(txn, privacy, &mut all)?;
    Ok(all)
}

/// The lines `- <text> (w-…)` of the active watchpoints that match, oldest first.
pub fn lines(txn: &dyn ReadTxn, entities: &[NodeRid], files: &[String], tools: &[String]) -> Result<Vec<String>, StoreError> {
    scoped_lines(txn, entities, files, tools, &Privacy::default())
}

pub fn scoped_lines(
    txn: &dyn ReadTxn,
    entities: &[NodeRid],
    files: &[String],
    tools: &[String],
    privacy: &Privacy,
) -> Result<Vec<String>, StoreError> {
    let touch = Touch { entities, files, tools };
    let all = matching(txn, &touch, privacy)?;
    Ok(fired(&all, &touch, MAX_REMINDERS)
        .into_iter()
        .map(|w| format!("- {} ({})", for_render(&w.text), w.r#ref))
        .collect())
}
