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
