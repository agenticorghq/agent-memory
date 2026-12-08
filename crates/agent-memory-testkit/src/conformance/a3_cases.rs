//! P1a-A3 conformance cases: the migration and tuning port methods on a current store.

use agent_memory_core::storage::*;

use super::*;
use crate::backends::BackendKind;

/// `Store::migrate`, `Store::tune` and `Backend::pending_migrations` on a store that is already
/// on the build's schema: nothing is applied, nothing is pending, and the store keeps working.
pub(super) fn migrate_and_tune_leave_a_current_store_alone(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "a3")?;
    let version = s(f.store.schema_version())?;
    let r = s(f.store.migrate(&MigrationPlan { max_steps: 0 }))?;
    ensure!(r.applied.is_empty() && r.remaining == 0, "nothing to apply: {r:?}");
    ensure!(r.from == version && r.to == version, "the version is unchanged: {r:?}");
    let r = s(f.store.migrate(&MigrationPlan { max_steps: 1 }))?;
    ensure!(r.applied.is_empty(), "one step of none: {r:?}");
    ensure!(
        s(f.inst.backend.pending_migrations(None, 10))?.is_empty(),
        "a current store is not behind"
    );
    s(f.store.tune(&StoreTuning { mmap_bytes: 64 << 20 }))?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let m = mem(&f.ids, "tuned store still writes", Kind::Fact, 0);
    let rid = s(w.insert_memories(&[m]))?[0];
    s(w.commit())?;
    s(f.store.tune(&StoreTuning { mmap_bytes: 0 }))?;
    let r = s(f.store.read())?;
    ensure!(s(r.memories(&[rid]))?.len() == 1, "the write survived the tuning");
    Ok(())
}
