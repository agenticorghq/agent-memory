//! P1b-gaps conformance cases: the port additions that closed the last P1b gaps (round 23).

use agent_memory_core::storage::*;

use super::*;
use crate::backends::BackendKind;

/// F12: a memory starts at support 1, `support_add` accumulates, a rolled-back add is gone, a
/// memory that does not exist reports nothing and the count leaves with the memory.
pub(super) fn support_counts(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "gaps-support")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let a = s(w.insert_memories(&[mem(&f.ids, "alpha", Kind::Fact, 1)]))?[0];
    let b = s(w.insert_memories(&[mem(&f.ids, "beta", Kind::Fact, 2)]))?[0];
    ensure!(
        s(w.support_counts(&[a, b, MemRid(999)]))? == vec![(a, 1), (b, 1)],
        "support starts at 1"
    );
    s(w.update_memories(&[MemoryChange {
        rid: a,
        support_add: Some(1),
        ..Default::default()
    }]))?;
    let sp = s(w.savepoint())?;
    s(w.update_memories(&[MemoryChange {
        rid: a,
        support_add: Some(5),
        ..Default::default()
    }]))?;
    s(w.rollback_to(sp))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    ensure!(
        s(r.support_counts(&[b, a]))? == vec![(a, 2), (b, 1)],
        "the add persists and the rolled-back one does not: {:?}",
        s(r.support_counts(&[a, b]))?
    );
    drop(r);
    let mut w = s(f.store.write(WriteOpts::default()))?;
    s(w.delete_memories(
        &[a],
        &Tombstone {
            kind: "memory",
            deleted_at: 9,
            reason: "test".into(),
        },
    ))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    ensure!(s(r.support_counts(&[a, b]))? == vec![(b, 1)], "the count goes with the memory");
    Ok(())
}

/// F1: feedback marks are stored per memory in time order, a rolled-back mark is gone, a mark on a
/// missing memory is skipped, clearing removes a memory's marks, `drop_feedback_terms` removes
/// only the `query` marks holding a term, and the marks leave with the memory.
pub(super) fn feedback_marks(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "f1-marks")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let a = s(w.insert_memories(&[mem(&f.ids, "alpha", Kind::Fact, 1)]))?[0];
    let b = s(w.insert_memories(&[mem(&f.ids, "beta", Kind::Fact, 2)]))?[0];
    let mark = |memory, any, terms: Vec<u64>, at| FeedbackMark {
        memory,
        verdict: MarkVerdict::Irrelevant,
        any,
        terms,
        at,
    };
    let (q1, q2, any_a) = (
        mark(a, false, vec![1, 5, 9], 20),
        mark(a, false, vec![2, 7], 10),
        mark(a, true, vec![], 30),
    );
    let on_b = FeedbackMark {
        verdict: MarkVerdict::Harmful,
        ..mark(b, false, vec![5], 40)
    };
    s(w.put_feedback_marks(&[
        q1.clone(),
        q2.clone(),
        any_a.clone(),
        on_b.clone(),
        mark(MemRid(999), true, vec![], 1),
    ]))?;
    let sp = s(w.savepoint())?;
    s(w.put_feedback_marks(&[mark(b, true, vec![], 50)]))?;
    s(w.rollback_to(sp))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    let got = s(r.feedback_marks(&[b, a, MemRid(999)]))?;
    ensure!(
        got == vec![q2.clone(), q1.clone(), any_a.clone(), on_b.clone()],
        "by memory, then time; the rolled-back and the missing memory's marks are not there: {got:?}"
    );
    drop(r);
    let mut w = s(f.store.write(WriteOpts::default()))?;
    ensure!(s(w.drop_feedback_terms(&[5]))? == 2, "the two query marks holding term 5 go");
    s(w.commit())?;
    let r = s(f.store.read())?;
    ensure!(
        s(r.feedback_marks(&[a, b]))? == vec![q2.clone(), any_a.clone()],
        "an any mark and a query mark without the term stay"
    );
    drop(r);
    let mut w = s(f.store.write(WriteOpts::default()))?;
    s(w.put_feedback_marks(std::slice::from_ref(&on_b)))?;
    ensure!(s(w.clear_feedback_marks(&[a]))? == 2, "clearing removes both of a's marks");
    s(w.delete_memories(
        &[b],
        &Tombstone {
            kind: "memory",
            deleted_at: 9,
            reason: "test".into(),
        },
    ))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    ensure!(s(r.feedback_marks(&[a, b]))?.is_empty(), "cleared, and b's marks went with b");
    Ok(())
}
