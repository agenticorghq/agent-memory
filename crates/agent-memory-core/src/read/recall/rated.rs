//! The factors that come from what agents said about a memory: `U`, the utility of a rated
//! preference or lesson (C2, recall §11), and `D`, the demotion of a feedback mark (F1). Each
//! multiplies the score; each factor other than 1.0 is also kept in `rescaled`, so that it is
//! applied again after the cross-encoder (recall §3.7), which would otherwise undo it. So is the
//! status factor `S` (suspect, probation, own staged), already in the score.

use std::collections::HashMap;

use crate::model::feedback::{self, FeedbackMark};
use crate::model::utility::{self, Utility};
use crate::storage::{MemRid, Memory, Millis, ReadTxn, StoreError};

/// C2: `U` for rated preferences and lessons; 1.0 for every other memory.
pub fn utility(txn: &dyn ReadTxn, scored: &mut [(Memory, f64)], rescaled: &mut HashMap<MemRid, f64>) -> Result<(), StoreError> {
    let rids: Vec<MemRid> = scored
        .iter()
        .filter(|(m, _)| utility::applies(m.kind()))
        .map(|(m, _)| m.rid)
        .collect();
    if rids.is_empty() {
        return Ok(());
    }
    let us: HashMap<MemRid, Utility> = txn.utilities(&rids)?.into_iter().collect();
    if !us.values().any(|u| u.obs > 0) {
        return Ok(());
    }
    let n = crate::write::utility::events(txn)?;
    for (m, s) in scored.iter_mut() {
        if let Some(u) = us.get(&m.rid) {
            let f = u.factor(n);
            *s *= f;
            if f != 1.0 {
                *rescaled.entry(m.rid).or_insert(1.0) *= f;
            }
        }
    }
    Ok(())
}

/// `S` other than 1.0 (suspect 0.7 after an epoch bump, probation 0.5, own staged 0.85; stale 0.7, C4a2), already
/// in the score, kept for after the cross-encoder.
pub fn status(scored: &[(Memory, f64)], rescaled: &mut HashMap<MemRid, f64>) {
    for (m, _) in scored {
        let f = super::rank::row_factor(m);
        if f != 1.0 {
            *rescaled.entry(m.rid).or_insert(1.0) *= f;
        }
    }
}

/// F1: `D`, the smallest `d` of the open marks that apply to this question, multiplies the score
/// (demoted, never hidden). Returns the marks still strong enough to be named to the agent.
pub fn feedback(
    txn: &dyn ReadTxn,
    scored: &mut [(Memory, f64)],
    query: &str,
    t: Millis,
    rescaled: &mut HashMap<MemRid, f64>,
) -> Result<HashMap<MemRid, FeedbackMark>, StoreError> {
    let mut marked = HashMap::new();
    let rids: Vec<MemRid> = scored.iter().map(|(m, _)| m.rid).collect();
    let marks = txn.feedback_marks(&rids)?;
    if marks.is_empty() {
        return Ok(marked);
    }
    let q = feedback::query_terms(query);
    let mut by: HashMap<MemRid, Vec<FeedbackMark>> = HashMap::new();
    for m in marks {
        by.entry(m.memory).or_default().push(m);
    }
    for (m, s) in scored.iter_mut() {
        let Some(ms) = by.get(&m.rid) else { continue };
        let (d, mark) = feedback::demotion(ms, &q, t);
        *s *= d;
        if d < 1.0 {
            *rescaled.entry(m.rid).or_insert(1.0) *= d;
        }
        if let Some(mark) = mark.filter(|_| d < feedback::SHOW_BELOW) {
            marked.insert(m.rid, mark.clone());
        }
    }
    Ok(marked)
}
