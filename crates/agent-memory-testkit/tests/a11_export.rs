//! A1a-5 (P1a A11): an export from the memory backend imported into SQLite, and the reverse, gives
//! identical streams by the deterministic order (storage §14, §15 "Export/import").
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::model::export::WatchRec;
use agent_memory_core::model::{short_ref, RefKind};
use agent_memory_core::ports::{IdSource, SeqIds};
use agent_memory_core::storage::*;
use agent_memory_testkit::conformance::{dump, fill_rich, load};
use agent_memory_testkit::BackendKind;

fn store(kind: BackendKind, agent: &str) -> (agent_memory_testkit::backends::Instance, Arc<dyn Store>) {
    let inst = kind.make().expect("backend");
    let id = inst
        .backend
        .create(&NewStore {
            store_id: format!("st-{agent}"),
            agent: agent.into(),
            display_name: agent.into(),
            settings: vec![],
            created_at: 0,
        })
        .expect("create");
    let st = inst.backend.open(&id).expect("open");
    (inst, st)
}

fn round_trip(from: BackendKind, to: BackendKind) {
    let (_a, src) = store(from, "agt-src");
    fill_rich(&*src, &SeqIds::new(42)).expect("fill");
    let stream = dump(&*src, true, 9).expect("dump");
    assert!(stream.len() >= 20, "a rich stream: {}", stream.len());
    let (_b, dst) = store(to, "agt-src");
    load(&*dst, &stream, ConflictPolicy::Skip).expect("load");
    let back = dump(&*dst, true, 1_000).expect("dump again");
    let names = |v: &[agent_memory_core::storage::ExportRecord]| v.iter().map(|r| r.type_name()).collect::<Vec<_>>();
    assert_eq!(names(&back), names(&stream));
    assert_eq!(back.len(), stream.len());
    for (i, (x, y)) in stream.iter().zip(&back).enumerate() {
        assert_eq!(x, y, "record {i} differs between {from:?} and {to:?}");
    }
    // And on to a third store of the first kind: the order is stable under every hop.
    let (_c, again) = store(from, "agt-src");
    load(&*again, &back, ConflictPolicy::Skip).expect("load back");
    assert_eq!(
        dump(&*again, true, 3).expect("dump third"),
        stream,
        "{from:?} -> {to:?} -> {from:?}"
    );
}

#[test]
fn memory_to_sqlite_and_back_gives_identical_streams() {
    round_trip(BackendKind::Memory, BackendKind::Sqlite);
}

#[test]
fn sqlite_to_memory_and_back_gives_identical_streams() {
    round_trip(BackendKind::Sqlite, BackendKind::Memory);
}

#[test]
fn design_b_sqlite_round_trips_too() {
    round_trip(BackendKind::Memory, BackendKind::SqliteStage);
}

#[test]
fn scheduled_watches_round_trip_restart_and_resist_replay_after_purge() {
    let (_memory, src) = store(BackendKind::Memory, "agt-src");
    let ids = SeqIds::new(42);
    fill_rich(&*src, &ids).expect("fill");
    let mut write = src.write(WriteOpts::default()).unwrap();
    let owner = write.self_node().unwrap().unwrap().rid;
    for (n, ack, done, cancelled) in [
        (0, None, None, false),
        (1, Some(101_000), None, false),
        (2, None, Some(101_000), false),
        (3, Some(101_000), Some(102_000), true),
    ] {
        let id = ids.uuid_v7(90_000 + n);
        let rid = write
            .put_watchpoint(&NewWatchpoint {
                id,
                r#ref: short_ref(RefKind::Watchpoint, &id),
                on_entity: Some(owner),
                on_file_glob: None,
                on_tool: None,
                text: format!("Follow up on task {n}"),
                one_shot: true,
                trust: agent_memory_core::model::enums::Trust::Agent,
                created_at: 90_000 + n,
                created_by: "dev".into(),
                schedule: Some(WatchSchedule {
                    due_at: 100_000 + n,
                    revision: 3,
                    acknowledged_at: ack,
                    cancelled,
                }),
            })
            .unwrap();
        if let Some(at) = done {
            write.finish_watchpoint(rid, at).unwrap();
        }
    }
    write.commit().unwrap();
    let stream = dump(&*src, true, 9).expect("dump");

    let (disk, dst) = store(BackendKind::Sqlite, "agt-src");
    load(&*dst, &stream, ConflictPolicy::Skip).expect("load on SQLite");
    let store_id = dst.id().clone();
    dst.close().unwrap();
    drop(dst);
    let dst = disk.backend.open(&store_id).unwrap();
    let exported = dump(&*dst, true, 9).expect("dump after reopening");
    assert_eq!(exported, stream);
    let pending = dst.read().unwrap().pending_watches(20).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].schedule.unwrap().due_at, 100_000);

    let (_memory, restored) = store(BackendKind::Memory, "agt-src");
    load(&*restored, &exported, ConflictPolicy::Skip).expect("load back into memory");
    assert_eq!(dump(&*restored, true, 9).unwrap(), stream);

    let original = stream
        .iter()
        .find_map(|r| match r {
            ExportRecord::Watchpoint(w) if w.id == pending[0].id => Some(w.clone()),
            _ => None,
        })
        .unwrap();
    check_schedule_overwrite(&*dst, original);

    let mut write = dst.write(WriteOpts::default()).unwrap();
    write.purge_all_content(200_000, "test purge").unwrap();
    write.commit().unwrap();
    let purged = dump(&*dst, false, 9).unwrap();
    let watch_tombstones: Vec<_> = purged
        .into_iter()
        .filter(|record| matches!(record, ExportRecord::Tombstone(t) if t.kind == "watchpoint"))
        .collect();
    assert_eq!(watch_tombstones.len(), 5);
    load(&*restored, &watch_tombstones, ConflictPolicy::Overwrite).expect("import watchpoint tombstones");

    let watches: Vec<_> = stream
        .into_iter()
        .filter(|record| matches!(record, ExportRecord::Watchpoint(_)))
        .collect();
    for target in [&*dst, &*restored] {
        let mut write = target.write(WriteOpts::default()).unwrap();
        for watch in &watches {
            assert_eq!(write.import(watch, ConflictPolicy::Overwrite).unwrap(), ImportEffect::Skipped);
        }
        write.commit().unwrap();
        let read = target.read().unwrap();
        assert!(read.watchpoints(false).unwrap().is_empty());
        assert!(read.pending_watches(20).unwrap().is_empty());
    }
}

fn check_schedule_overwrite(store: &dyn Store, original: WatchRec) {
    let mut write = store.write(WriteOpts::default()).unwrap();
    let schedule = original.schedule.unwrap();
    let update = |txn: &mut dyn WriteTxn, row: &WatchRec| txn.import(&ExportRecord::Watchpoint(row.clone()), ConflictPolicy::Overwrite);
    let mut current = original.clone();
    current.schedule.as_mut().unwrap().acknowledged_at = Some(101_000);
    assert_eq!(update(&mut *write, &current).unwrap(), ImportEffect::Overwritten);
    update(&mut *write, &original).unwrap();
    let row = write.watchpoints(false).unwrap().into_iter().find(|r| r.id == original.id).unwrap();
    assert_eq!(row.schedule.unwrap().acknowledged_at, Some(101_000));

    current.schedule = Some(WatchSchedule {
        revision: schedule.revision + 1,
        due_at: 300_000,
        acknowledged_at: None,
        cancelled: false,
    });
    update(&mut *write, &current).unwrap();
    let mut old_cancel = original;
    old_cancel.schedule.as_mut().unwrap().cancelled = true;
    old_cancel.done_at = Some(200_000);
    assert_eq!(update(&mut *write, &old_cancel).unwrap(), ImportEffect::Skipped);
    let mut cancel = current.clone();
    cancel.schedule.as_mut().unwrap().cancelled = true;
    cancel.done_at = Some(200_000);
    update(&mut *write, &cancel).unwrap();
    assert_eq!(update(&mut *write, &current).unwrap(), ImportEffect::Skipped);
    let row = write.watchpoints(false).unwrap().into_iter().find(|r| r.id == current.id).unwrap();
    assert_eq!(row.schedule, cancel.schedule);
    assert_eq!(row.done_at, cancel.done_at);
    write.commit().unwrap();
}
