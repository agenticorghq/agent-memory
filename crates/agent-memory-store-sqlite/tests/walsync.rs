//! Durable-commit design B (storage §7.3, P1a-A4): the WAL-sync stage and its three rules, with
//! the lanes and the core's sync stage in front of it. The power-loss side (LazyFS) is the bench's
//! harness; these are the functional and metadata cases that need no fault injection.
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use agent_memory_core::runtime::commit_pool::CommitPool;
use agent_memory_core::runtime::lanes::{Lanes, Priority};
use agent_memory_core::storage::*;
use agent_memory_store_sqlite::{Design, SqliteBackend, SqliteConfig, SqliteStore, SyncMode};

fn root(tag: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!(
        "am-walsync-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&p);
    p
}

struct Fx {
    root: PathBuf,
    cfg: Arc<SqliteConfig>,
    db: PathBuf,
    id: String,
}

fn fixture(tag: &str, design: Design) -> Fx {
    let root = root(tag);
    let mut cfg = SqliteConfig::new(&root);
    cfg.design = design;
    let b = SqliteBackend::open(cfg.clone()).unwrap();
    let id = b
        .create(&NewStore {
            store_id: "st-b".into(),
            agent: "agt_b".into(),
            display_name: "b".into(),
            settings: vec![],
            created_at: 0,
        })
        .unwrap();
    let dir = std::fs::read_dir(root.join("agents")).unwrap().flatten().next().unwrap().path();
    Fx {
        db: dir.join("memory.db"),
        cfg: Arc::new(cfg),
        root,
        id,
    }
}

fn open(fx: &Fx) -> Arc<SqliteStore> {
    Arc::new(SqliteStore::open(fx.cfg.clone(), fx.db.clone(), fx.id.clone(), "agt_b".into(), 0).unwrap())
}

fn write(lanes: &Lanes, s: &Arc<SqliteStore>, n: u64) {
    let store: Arc<dyn Store> = s.clone();
    lanes
        .submit(&"agt_b".to_string(), store, Priority::Ack, move |txn| {
            Ok(txn.enqueue(&[NewJob {
                kind: JobKind::Encode,
                target: format!("m:{n}"),
                priority: 1,
                next_attempt_at: 0,
            }])?)
        })
        .unwrap();
}

fn ready(s: &Arc<SqliteStore>) -> u64 {
    s.read().unwrap().pipeline_depth().unwrap().ready_jobs
}

fn lanes() -> Arc<Lanes> {
    Arc::new(Lanes::new(4096, 64, Arc::new(CommitPool::new(16))))
}

#[test]
fn design_b_acknowledges_after_the_wal_sync_and_shares_syncs() {
    let fx = fixture("share", Design::B(SyncMode::Files));
    let s = open(&fx);
    let lanes = lanes();
    let stage = s.wal_stage().expect("design B has a stage").clone();
    let threads: Vec<_> = (0..16u64)
        .map(|t| {
            let (lanes, s) = (lanes.clone(), s.clone());
            std::thread::spawn(move || {
                for i in 0..40 {
                    write(&lanes, &s, t * 1000 + i);
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(ready(&s), 16 * 40, "every acknowledged write is present");
    let syncs = stage.stats.syncs.load(Ordering::Relaxed);
    assert!(
        (1..16 * 40).contains(&syncs),
        "one fdatasync covers several batches: {syncs} syncs for 640 acks"
    );
    let _ = std::fs::remove_dir_all(fx.root);
}

#[test]
fn design_a_has_no_stage_and_still_works() {
    let fx = fixture("a", Design::A);
    let s = open(&fx);
    assert!(s.wal_stage().is_none());
    write(&lanes(), &s, 1);
    assert_eq!(ready(&s), 1);
    let _ = std::fs::remove_dir_all(fx.root);
}

/// Metadata case 1: WAL creation (the first write after a store opens): the directory is synced
/// before the first acknowledgement.
#[test]
fn the_first_write_syncs_the_directory_for_the_new_wal() {
    let fx = fixture("create", Design::B(SyncMode::Files));
    let s = open(&fx);
    let stage = s.wal_stage().unwrap().clone();
    assert_eq!(stage.stats.dir_syncs.load(Ordering::Relaxed), 0);
    let l = lanes();
    write(&l, &s, 1);
    assert_eq!(
        stage.stats.dir_syncs.load(Ordering::Relaxed),
        1,
        "the WAL's directory entry was synced"
    );
    for i in 2..20 {
        write(&l, &s, i);
    }
    assert_eq!(
        stage.stats.dir_syncs.load(Ordering::Relaxed),
        1,
        "the same inode: no second directory sync"
    );
    let _ = std::fs::remove_dir_all(fx.root);
}

/// Metadata case 2: reopen after eviction. `PERSIST_WAL` keeps the file, a new stage syncs the
/// directory again for the first write, nothing is lost.
#[test]
fn reopen_after_eviction_keeps_the_wal_and_syncs_the_directory_again() {
    let fx = fixture("reopen", Design::B(SyncMode::Files));
    let wal = PathBuf::from(format!("{}-wal", fx.db.display()));
    let l = lanes();
    let ino = {
        let s = open(&fx);
        for i in 0..10 {
            write(&l, &s, i);
        }
        s.close().unwrap();
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(&wal).unwrap().ino()
    };
    // The handle is dropped: with PERSIST_WAL the WAL file is still there.
    use std::os::unix::fs::MetadataExt;
    assert_eq!(std::fs::metadata(&wal).map(|m| m.ino()).ok(), Some(ino), "the WAL survives close");
    let s = open(&fx);
    let stage = s.wal_stage().unwrap().clone();
    write(&l, &s, 100);
    assert_eq!(stage.stats.dir_syncs.load(Ordering::Relaxed), 1);
    assert_eq!(ready(&s), 11);
    assert_eq!(std::fs::metadata(&wal).unwrap().ino(), ino, "no new WAL inode after the reopen");
    let _ = std::fs::remove_dir_all(fx.root);
}

/// Metadata case 3: `wal_checkpoint(TRUNCATE)` followed by writes: same inode, no reopen of the
/// stage's descriptor, writes still synced.
#[test]
fn checkpoint_truncate_then_writes_keep_the_descriptor_valid() {
    let fx = fixture("trunc", Design::B(SyncMode::Files));
    let s = open(&fx);
    let stage = s.wal_stage().unwrap().clone();
    let l = lanes();
    for i in 0..10 {
        write(&l, &s, i);
    }
    s.close().unwrap(); // wal_checkpoint(TRUNCATE)
    let wal = PathBuf::from(format!("{}-wal", fx.db.display()));
    assert_eq!(std::fs::metadata(&wal).unwrap().len(), 0, "the WAL is truncated, not deleted");
    let syncs = stage.stats.syncs.load(Ordering::Relaxed);
    for i in 10..20 {
        write(&l, &s, i);
    }
    assert!(stage.stats.syncs.load(Ordering::Relaxed) > syncs);
    assert_eq!(stage.stats.reopens.load(Ordering::Relaxed), 0);
    assert_eq!(ready(&s), 20);
    let _ = std::fs::remove_dir_all(fx.root);
}

/// Metadata case 4: `journal_size_limit` truncation: a WAL grown past the limit is cut back at the
/// checkpoint, and the stage keeps syncing the same inode.
#[test]
fn journal_size_limit_truncates_without_replacing_the_file() {
    let mut fx = fixture("limit", Design::B(SyncMode::Files));
    let mut cfg = (*fx.cfg).clone();
    cfg.journal_size_limit = 32 * 1024;
    fx.cfg = Arc::new(cfg);
    let s = open(&fx);
    let stage = s.wal_stage().unwrap().clone();
    let l = lanes();
    for i in 0..400 {
        write(&l, &s, i);
    }
    let wal = PathBuf::from(format!("{}-wal", fx.db.display()));
    use std::os::unix::fs::MetadataExt;
    let ino = std::fs::metadata(&wal).unwrap().ino();
    s.close().unwrap();
    assert!(std::fs::metadata(&wal).unwrap().len() <= 32 * 1024, "truncated to the limit");
    assert_eq!(std::fs::metadata(&wal).unwrap().ino(), ino);
    write(&l, &s, 1000);
    assert_eq!(stage.stats.reopens.load(Ordering::Relaxed), 0);
    assert_eq!(ready(&s), 401);
    let _ = std::fs::remove_dir_all(fx.root);
}

/// Rule 2: a WAL deleted and recreated under an open store (an external tool, a restore): the
/// stage notices the inode changed, reopens, and syncs the directory before it answers.
#[test]
fn a_replaced_wal_inode_is_reopened_and_its_directory_synced() {
    let fx = fixture("stale", Design::B(SyncMode::Files));
    let s = open(&fx);
    let stage = s.wal_stage().unwrap().clone();
    let l = lanes();
    for i in 0..5 {
        write(&l, &s, i);
    }
    assert_eq!(
        (
            stage.stats.reopens.load(Ordering::Relaxed),
            stage.stats.dir_syncs.load(Ordering::Relaxed)
        ),
        (0, 1)
    );
    // Replace the file: a copy has a new inode, the old one is unlinked.
    let wal = PathBuf::from(format!("{}-wal", fx.db.display()));
    let copy = PathBuf::from(format!("{}-wal.copy", fx.db.display()));
    std::fs::copy(&wal, &copy).unwrap();
    std::fs::remove_file(&wal).unwrap();
    std::fs::rename(&copy, &wal).unwrap();
    write(&l, &s, 99);
    assert_eq!(stage.stats.reopens.load(Ordering::Relaxed), 1, "the stale descriptor was dropped");
    assert_eq!(
        stage.stats.dir_syncs.load(Ordering::Relaxed),
        2,
        "the new inode's directory entry was synced"
    );
    let _ = std::fs::remove_dir_all(fx.root);
}

#[test]
fn syncfs_mode_is_refused_unless_the_data_root_is_its_own_file_system() {
    let root = root("syncfs");
    let mut cfg = SqliteConfig::new(&root);
    cfg.design = Design::B(SyncMode::Syncfs);
    // No hook: refused.
    assert_eq!(SqliteBackend::open(cfg.clone()).err().unwrap().kind, StoreErrorKind::Unsupported);
    // A hook, but the root shares its parent's file system: refused.
    cfg.syncfs = Some(agent_memory_store_sqlite::SyncfsHook(Arc::new(|_| Ok(()))));
    let e = SqliteBackend::open(cfg).err().unwrap();
    assert_eq!(e.kind, StoreErrorKind::Unsupported);
    assert!(e.message.contains("own file system"), "{}", e.message);
    let _ = std::fs::remove_dir_all(root);
}
