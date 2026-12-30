//! A memory told again.
//!
//! If nothing has changed in between, it is kept once, and its copies say when it was told ([`crate::read::recall`] shows the last
//! day). If something has, the fact holds again from the day on which it is told again: the new memory stays and has that day, and
//! the old one ends where the change began. So a question about an earlier time still finds that it held, then did not, and now does.

use crate::error::ApiError;
use crate::model::enums::Status;
use crate::read::said_by::SaidBy;
use crate::storage::*;

use super::consolidate::{apply_links, ConsolidatePlan};
use super::link::dedupe;
use super::shorten;

/// What happened between two memories that say the same.
#[derive(Debug, PartialEq)]
pub(super) enum Between {
    Nothing,
    /// The older one held until then.
    Change(Millis),
    /// Nothing, but the newer one ends other memories, so it is needed itself.
    Apart,
}

/// Settles `m` with an older memory of the same words. Returns whether `m` was merged into it.
///
/// Goes after `m` has been compared, if anything compares memories: only then is it known what `m` ends or disputes.
/// If the curator `objected` to what `m` would end, `m` may be news all the same, so it isn't merged.
pub(super) fn settle(txn: &mut dyn WriteTxn, m: &Memory, objected: bool, now: Millis) -> Result<bool, ApiError> {
    let twins = dedupe::twins(txn, m, now)?;
    let Some(twin) = twins.first() else {
        whole_again(txn, m, now)?;
        return Ok(false);
    };
    // Of a wish the newest stays, however often it was told.
    if dedupe::renew(txn, m, twin, now)? {
        for wish in &twins[1..] {
            dedupe::renew(txn, m, wish, now)?;
        }
        return Ok(false);
    }
    match between(txn, m, twin)? {
        Between::Nothing if objected => (),
        Between::Nothing => dedupe::merge(txn, m, twin, now)?,
        Between::Change(at) => end_at(txn, m.rid, twin, at, now)?,
        Between::Apart => (),
    }
    Ok(txn.memories(&[m.rid])?.iter().any(|m| m.status == Status::Retired))
}

/// What happened between `older` and `newer`, which say the same.
pub(super) fn between(txn: &dyn ReadTxn, newer: &Memory, older: &Memory) -> Result<Between, ApiError> {
    let ends = txn.links(&[newer.rid], Direction::Out, Some(&[LinkType::Supersedes]), u32::MAX)?;
    let ended = told_between(txn, newer, older, ends.iter().map(|l| l.to))?;
    if let Some(change) = ended.iter().map(|m| m.valid_from).min() {
        return Ok(Between::Change(change));
    }
    // A dispute, or the end of a part of it: the fact itself held all the time.
    let mut other = txn.links(&[newer.rid, older.rid], Direction::In, Some(&[LinkType::Supersedes]), u32::MAX)?;
    other.extend(txn.links(&[newer.rid, older.rid], Direction::Both, Some(&[LinkType::Contradicts]), u32::MAX)?);
    if !told_between(txn, newer, older, other.iter().flat_map(|l| [l.from, l.to]))?.is_empty() {
        return Ok(Between::Change(newer.valid_from));
    }
    let needed = !ends.is_empty() || newer.supersedes.is_some();
    Ok(if needed { Between::Apart } else { Between::Nothing })
}

/// Those of `rids` that were told after `older` and before `newer`.
fn told_between(txn: &dyn ReadTxn, newer: &Memory, older: &Memory, rids: impl Iterator<Item = MemRid>) -> Result<Vec<Memory>, ApiError> {
    let told = |m: &Memory| (m.valid_from, m.rid);
    let mut rows = txn.memories(&rids.collect::<Vec<_>>())?;
    rows.retain(|m| told(older) < told(m) && told(m) < told(newer));
    Ok(rows)
}

/// A list told again in full has the items again that news had taken from it, so what was left of it ends.
fn whole_again(txn: &mut dyn WriteTxn, m: &Memory, now: Millis) -> Result<(), ApiError> {
    if m.is_rule() || m.triple.is_some() || !m.valid_at(now) {
        return Ok(());
    }
    let rids: Vec<MemRid> = txn.by_text_hash(m.text_hash)?.into_iter().filter(|rid| *rid < m.rid).collect();
    for list in txn.memories(&rids)?.into_iter().filter(|list| list.valid_to.is_some()) {
        let rest = shorten::latest(txn, list)?;
        if rest.created_by == shorten::ACTOR && SaidBy::load(txn, &[m.rid, rest.rid])?.one_voice(m, &rest) {
            end(txn, m.rid, &rest, now)?;
        }
    }
    Ok(())
}

/// Ends `older` because of `newer`, if `newer` may do that.
pub(super) fn end(txn: &mut dyn WriteTxn, newer: MemRid, older: &Memory, now: Millis) -> Result<(), ApiError> {
    let at = txn.memories(&[newer])?.first().map_or(older.valid_from, |m| m.valid_from);
    end_at(txn, newer, older, at, now)
}

pub(super) fn end_at(txn: &mut dyn WriteTxn, newer: MemRid, older: &Memory, at: Millis, now: Millis) -> Result<(), ApiError> {
    let plan = ConsolidatePlan {
        supersedes: vec![(newer, older.rid, at, 1.0)],
        ..Default::default()
    };
    apply_links(txn, &plan, None, now)?;
    Ok(())
}
