//! Partial-update resolution on Recall (T-A1459).
//!
//! When a newer memory partially updates an older multi-part memory, consolidation keeps `older`
//! open (`valid_to = None`) and records `LinkType::Supersedes(newer -> older)`. When both `newer`
//! and `older` answer the same query, `newer` wins for the changed part while `older` stays
//! available in `related` (and continues answering queries about its unchanged parts).

use std::collections::HashSet;

use crate::ports::VerifierScores;
use crate::storage::{MemRid, Memory};

/// Drops any `older` memory from `top_mems` when a `newer` memory that partially supersedes it
/// (`(newer, older) ∈ partial_updates`) is also present in `top_mems`.
///
/// The dropped `older` memory remains in `scoped.eligible` so `Decision::with_related` keeps it
/// right behind `newer` in `related` without triggering `Conflict` or `Alternatives`.
pub(super) fn drop_partially_superseded(top_mems: &mut Vec<(&Memory, VerifierScores)>, partial_updates: &[(MemRid, MemRid)]) {
    if partial_updates.is_empty() || top_mems.len() < 2 {
        return;
    }
    let present: HashSet<MemRid> = top_mems.iter().map(|(m, _)| m.rid).collect();
    let superseded: HashSet<MemRid> = partial_updates
        .iter()
        .filter(|&&(newer, older)| present.contains(&newer) && present.contains(&older))
        .map(|&(_, older)| older)
        .collect();
    if superseded.is_empty() {
        return;
    }
    // Guard against a cycle (should never happen, but never empty the answer set).
    if superseded.len() < top_mems.len() {
        top_mems.retain(|(m, _)| !superseded.contains(&m.rid));
    }
}

/// Reorders `ids` in place so that for every `(newer, older)` pair in `partial_updates` where
/// both appear in `ids`, `newer` precedes `older`. Returns `true` if the order changed.
pub(super) fn order_rids(ids: &mut [MemRid], partial_updates: &[(MemRid, MemRid)]) -> bool {
    if partial_updates.is_empty() || ids.len() < 2 {
        return false;
    }
    let mut changed = false;
    // Bounded passes (at most `ids.len()`) handle short chains without risking an infinite loop.
    for _ in 0..ids.len() {
        let mut swapped = false;
        for &(newer, older) in partial_updates {
            let Some(ni) = ids.iter().position(|&r| r == newer) else {
                continue;
            };
            let Some(oi) = ids.iter().position(|&r| r == older) else {
                continue;
            };
            if ni > oi {
                // Move `newer` just ahead of `older`, preserving relative order of other entries.
                ids[oi..=ni].rotate_right(1);
                swapped = true;
                changed = true;
            }
        }
        if !swapped {
            break;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_rids_puts_newer_before_older_preserving_other_items() {
        let mut ids = vec![MemRid(1), MemRid(2), MemRid(3)];
        assert!(order_rids(&mut ids, &[(MemRid(3), MemRid(1))]));
        assert_eq!(ids, vec![MemRid(3), MemRid(1), MemRid(2)]);
        assert!(!order_rids(&mut ids, &[(MemRid(3), MemRid(1))]));
    }

    #[test]
    fn order_rids_handles_chains() {
        let mut ids = vec![MemRid(1), MemRid(2), MemRid(3)];
        assert!(order_rids(&mut ids, &[(MemRid(2), MemRid(1)), (MemRid(3), MemRid(2))]));
        assert_eq!(ids, vec![MemRid(3), MemRid(2), MemRid(1)]);
    }
}
