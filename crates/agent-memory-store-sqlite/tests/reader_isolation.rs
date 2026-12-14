#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::storage::{OpsEntry, Store, StoreError, StoreErrorKind, WriteOpts, READER_BUSY_MESSAGE};
use agent_memory_store_sqlite::{FleetCtx, ReaderBudget, SqliteConfig, SqliteStore};

struct Fleet {
    root: PathBuf,
    cfg: Arc<SqliteConfig>,
    context: FleetCtx,
}

impl Fleet {
    fn new(per_store: usize, total: usize) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "am-reader-isolation-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        let mut cfg = SqliteConfig::new(&root);
        cfg.readers_per_store = per_store;
        cfg.reader_pool = total;
        Self {
            root,
            cfg: Arc::new(cfg),
            context: FleetCtx {
                budget: ReaderBudget::new(total),
                on_version: None,
                rounds: None,
            },
        }
    }

    fn store(&self, n: usize) -> SqliteStore {
        SqliteStore::open_with(
            self.cfg.clone(),
            &self.context,
            self.root.join(format!("agent-{n}.db")),
            format!("st-{n}"),
            format!("agt{n}"),
            0,
        )
        .unwrap()
    }
}

impl Drop for Fleet {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn assert_busy(error: Option<StoreError>) {
    let error = error.expect("reader capacity is in use");
    assert_eq!(error.kind, StoreErrorKind::Busy);
    assert_eq!(error.message, READER_BUSY_MESSAGE);
}

#[test]
fn recall_saturation_leaves_room_for_an_ordinary_snapshot() {
    let fleet = Fleet::new(4, 4);
    let handle = fleet.store(1);
    let store: &dyn Store = &handle;
    let mut recalls = Vec::new();
    for expected in [false, false, true] {
        let (snapshot, pressured) = store.read_recall_with_wait(Duration::from_millis(100)).unwrap();
        assert_eq!(pressured, expected);
        recalls.push(snapshot);
    }
    let start = Instant::now();
    assert_busy(store.read_recall().err());
    assert!(start.elapsed() >= Duration::from_millis(90));
    assert_eq!(handle.readers_open(), 3);

    let ordinary = store.read().unwrap();
    ordinary.revision().unwrap();
    assert_eq!(handle.readers_open(), 4);
    drop(recalls.pop());
    recalls.push(store.read_recall().unwrap());
    drop((ordinary, recalls));

    let ordinary: Vec<_> = (0..4).map(|_| store.read().unwrap()).collect();
    assert_eq!(fleet.context.budget.opens(), 4);
    drop(ordinary);
}

#[test]
fn single_slot_recall_respects_the_global_budget_across_eviction_and_reopen() {
    let fleet = Fleet::new(1, 1);
    let first = fleet.store(1);
    let second = fleet.store(2);
    let (held, pressured) = first.read_recall_with_wait(Duration::from_millis(100)).unwrap();
    assert!(!pressured, "an uncontended sole Recall slot is not pressure");
    assert_busy(first.read().err());
    assert_busy(second.read_recall().err());
    assert_eq!(fleet.context.budget.live(), 1);
    drop(held);
    drop(second.read_recall().unwrap());
    assert_eq!(first.readers_open(), 0);
    assert_eq!(second.readers_open(), 1);
    drop((first, second));
    assert_eq!(fleet.context.budget.live(), 0);
    let reopened = fleet.store(1);
    reopened.read_recall().unwrap().revision().unwrap();
    assert_eq!(fleet.context.budget.opens(), 3);
}

#[test]
fn a_reused_recall_connection_starts_a_fresh_snapshot() {
    let fleet = Fleet::new(2, 2);
    let store = fleet.store(1);
    let original = store.read_recall().unwrap();
    let original_revision = original.revision().unwrap();
    let mut writer = store.write(WriteOpts::default()).unwrap();
    let new_revision = writer
        .append_ops(&OpsEntry {
            at: 1,
            op: "test".into(),
            caller: "test".into(),
            session: None,
            affected: vec![],
            idempotency_key: None,
            input_hash: None,
            result: "ok".into(),
            response: None,
        })
        .unwrap();
    assert_eq!(writer.commit().unwrap(), new_revision);
    assert_eq!(original.revision().unwrap(), original_revision);
    assert_eq!(store.read().unwrap().revision().unwrap(), new_revision);
    drop(original);
    assert_eq!(store.read_recall().unwrap().revision().unwrap(), new_revision);
    assert_eq!(fleet.context.budget.opens(), 2);
}
