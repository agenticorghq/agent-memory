//! A1a-5 (P1a A11): an export from the memory backend imported into SQLite, and the reverse, gives
//! identical streams by the deterministic order (storage §14, §15 "Export/import").
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::SeqIds;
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
