//! The fleet extras of the SQLite backend (storage §7.2, §13; P1a-A3): the global reader pool,
//! mmap tuning, stores served on an old schema and migrated in the background.
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::model::enums::Trust;
use agent_memory_core::ports::Uuid;
use agent_memory_core::runtime::commit_pool::CommitPool;
use agent_memory_core::runtime::lanes::{Lanes, Priority};
use agent_memory_core::runtime::store_manager::StoreManager;
use agent_memory_core::storage::*;
use agent_memory_store_sqlite::{SqliteBackend, SqliteConfig, SqliteStore, Step, STORE_STEPS};

fn root(tag: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!(
        "am-fleet-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&p);
    p
}

fn new_store(b: &dyn Backend, n: usize) -> StoreId {
    b.create(&NewStore {
        store_id: format!("st-{n}"),
        agent: format!("agt{n}"),
        display_name: format!("A{n}"),
        settings: vec![],
        created_at: 0,
    })
    .unwrap()
}

const fn step(version: u32, name: &'static str, sql: &'static str, servable_before: bool) -> Step {
    Step {
        version,
        name,
        sql,
        servable_before,
        rewrites_rows: false,
    }
}

const FLEET_A: &str = "CREATE TABLE fleet_a (x INTEGER PRIMARY KEY, note TEXT) STRICT;";
const FLEET_B: &str = "CREATE TABLE fleet_b (x INTEGER PRIMARY KEY) STRICT;";
const FLEET_C: &str = "CREATE TABLE fleet_c (x INTEGER PRIMARY KEY) STRICT;";

/// The build's two real steps: what a store created by an earlier release holds.
static OLD: [Step; 2] = [
    step(1, "0001_initial", STORE_STEPS[0].sql, false),
    step(2, "0002_episode_evidence", STORE_STEPS[1].sql, false),
];
/// Two later additive steps, each servable before it runs.
static NEW: [Step; 4] = [
    step(1, "0001_initial", STORE_STEPS[0].sql, false),
    step(2, "0002_episode_evidence", STORE_STEPS[1].sql, false),
    step(3, "0003_fleet_a", FLEET_A, true),
    step(4, "0004_fleet_b", FLEET_B, true),
];
/// The same, then a step that cannot be served before it runs.
static HARD: [Step; 5] = [
    step(1, "0001_initial", STORE_STEPS[0].sql, false),
    step(2, "0002_episode_evidence", STORE_STEPS[1].sql, false),
    step(3, "0003_fleet_a", FLEET_A, true),
    step(4, "0004_fleet_b", FLEET_B, true),
    step(5, "0005_fleet_c", FLEET_C, false),
];

fn backend(root: &PathBuf, steps: &'static [Step]) -> Arc<SqliteBackend> {
    let mut cfg = SqliteConfig::new(root);
    cfg.steps = steps;
    Arc::new(SqliteBackend::open(cfg).unwrap())
}

fn has_table(b: &SqliteBackend, agent: &str, table: &str) -> bool {
    let dir = std::fs::read_dir(b.root().join("agents"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .contains(&blake3::hash(agent.as_bytes()).to_hex()[..12])
        })
        .unwrap();
    let c = rusqlite::Connection::open(dir.join("memory.db")).unwrap();
    c.query_row("SELECT count(*) FROM sqlite_master WHERE name = ?", [table], |r| r.get::<_, i64>(0))
        .unwrap()
        > 0
}

fn job() -> NewJob {
    NewJob {
        kind: JobKind::Encode,
        target: "m:1".into(),
        priority: 1,
        next_attempt_at: 0,
    }
}

#[test]
fn a_store_behind_by_servable_steps_is_served_then_migrated_in_the_background() {
    let r = root("mig");
    {
        let old = backend(&r, &OLD);
        for n in 0..3 {
            new_store(old.as_ref(), n);
        }
        assert!(
            old.pending_migrations(None, 10).unwrap().is_empty(),
            "current stores are not behind"
        );
    }
    let b = backend(&r, &NEW);
    assert_eq!(b.pending_migrations(None, 10).unwrap().len(), 3);
    assert_eq!(b.pending_migrations(Some(&"agt0".to_string()), 10).unwrap(), ["agt1", "agt2"]);
    let backend_dyn: Arc<dyn Backend> = b.clone();
    let m = StoreManager::new(backend_dyn, 8);
    let lanes = Lanes::new(64, 8, Arc::new(CommitPool::new(2)));

    // Served on the old schema: it opens at once, reads, and takes writes.
    let a0 = "agt0".to_string();
    let (_, s0) = m.active(&a0).unwrap().unwrap();
    assert_eq!(s0.schema_version().unwrap(), 2, "opened on its old schema");
    assert!(!has_table(&b, "agt0", "fleet_a"));
    s0.read().unwrap().revision().unwrap();
    lanes
        .submit(&a0, s0.clone(), Priority::Ack, |txn| Ok(txn.enqueue(&[job()])?))
        .unwrap();

    // A busy lane is left alone.
    let p = m.migrate_some(8, &|_| false).unwrap();
    assert_eq!((p.steps, p.skipped_busy), (0, 3));
    assert_eq!(s0.schema_version().unwrap(), 2);

    // One sweep, one store at a time (`max_stores = 1`), each step its own transaction.
    let mut steps = 0;
    for _ in 0..20 {
        let p = m.migrate_some(1, &|_| true).unwrap();
        steps += p.steps;
        if steps == 6 {
            break;
        }
    }
    assert_eq!(steps, 6, "two steps for each of three stores");
    assert!(
        b.pending_migrations(None, 10).unwrap().is_empty(),
        "the registry follows the stores"
    );
    for n in 0..3 {
        let agent = format!("agt{n}");
        assert!(has_table(&b, &agent, "fleet_a") && has_table(&b, &agent, "fleet_b"), "{agent}");
    }
    // The queued job written on the old schema is still there.
    let (_, s0) = m.active(&a0).unwrap().unwrap();
    assert_eq!(s0.schema_version().unwrap(), 4);
    assert_eq!(s0.read().unwrap().pipeline_depth().unwrap().ready_jobs, 1);
    // Nothing left to do: the next pass is an empty sweep.
    assert!(m.migrate_some(8, &|_| true).unwrap().swept);
    let _ = std::fs::remove_dir_all(r);
}

#[test]
fn the_migrator_yields_between_steps_when_foreground_work_arrives() {
    let r = root("yield");
    {
        let old = backend(&r, &OLD);
        new_store(old.as_ref(), 0);
    }
    let b = backend(&r, &NEW);
    let m = StoreManager::new(b.clone(), 4);
    let calls = AtomicU64::new(0);
    // Idle for the first check, busy after the first step.
    let p = m.migrate_some(4, &|_| calls.fetch_add(1, Ordering::SeqCst) == 0).unwrap();
    assert_eq!((p.steps, p.skipped_busy), (1, 1), "one step, then it yields");
    assert_eq!(
        b.pending_migrations(None, 10).unwrap(),
        ["agt0"],
        "still behind: the next sweep finishes it"
    );
    let p = m.migrate_some(4, &|_| true).unwrap();
    assert_eq!(p.steps, 0, "the cursor moved past it in this sweep");
    let mut done = 0;
    for _ in 0..4 {
        done += m.migrate_some(4, &|_| true).unwrap().steps;
    }
    assert_eq!(done, 1);
    assert!(b.pending_migrations(None, 10).unwrap().is_empty());
    let _ = std::fs::remove_dir_all(r);
}

#[test]
fn a_store_with_a_step_that_cannot_be_served_before_is_migrated_on_open() {
    let r = root("hard");
    {
        let old = backend(&r, &OLD);
        new_store(old.as_ref(), 0);
    }
    let b = backend(&r, &HARD);
    let m = StoreManager::new(b.clone(), 4);
    let (_, s) = m.active(&"agt0".to_string()).unwrap().unwrap();
    assert_eq!(s.schema_version().unwrap(), 5, "all pending steps ran on open");
    assert!(b.pending_migrations(None, 10).unwrap().is_empty());
    for t in ["fleet_a", "fleet_b", "fleet_c"] {
        assert!(has_table(&b, "agt0", t));
    }
    let _ = std::fs::remove_dir_all(r);
}

#[test]
fn migrate_on_a_current_store_applies_nothing() {
    let r = root("cur");
    let b = backend(&r, STORE_STEPS);
    let id = new_store(b.as_ref(), 0);
    let s = b.open(&id).unwrap();
    let rep = s.migrate(&MigrationPlan { max_steps: 0 }).unwrap();
    let version = STORE_STEPS.last().unwrap().version;
    assert_eq!((rep.from, rep.to, rep.remaining), (version, version, 0));
    assert!(rep.applied.is_empty());
    let _ = std::fs::remove_dir_all(r);
}

#[test]
fn scheduled_watches_survive_restart_and_legacy_watches_survive_migration() {
    let r = root("watch-schedules");
    let touch = NewWatchpoint {
        id: Uuid([1; 16]),
        r#ref: "w-touch".to_string(),
        on_entity: None,
        on_file_glob: None,
        on_tool: Some("sync".to_string()),
        text: "Review the sync report".to_string(),
        one_shot: true,
        trust: Trust::Admin,
        created_at: 4,
        created_by: "admin".to_string(),
        schedule: None,
    };
    let id = {
        let b = backend(&r, &STORE_STEPS[..10]);
        let id = new_store(b.as_ref(), 0);
        let s = b.open(&id).unwrap();
        assert_eq!(s.schema_version().unwrap(), 10);
        let mut w = s.write(WriteOpts::default()).unwrap();
        w.put_watchpoint(&touch).unwrap();
        w.commit().unwrap();
        id
    };
    let earlier = WatchSchedule {
        due_at: 19,
        revision: 1,
        acknowledged_at: None,
        cancelled: false,
    };
    let later = WatchSchedule {
        due_at: 20,
        revision: u64::MAX,
        ..earlier
    };
    {
        let b = backend(&r, STORE_STEPS);
        let s = b.open(&id).unwrap();
        assert_eq!(s.schema_version().unwrap(), STORE_STEPS.last().unwrap().version);
        assert!(b.pending_migrations(None, 1).unwrap().is_empty());
        let mut w = s.write(WriteOpts::default()).unwrap();
        // Store creation alone does not run AgentCreate's identity setup.
        let owner = w
            .put_nodes(&[Node {
                rid: NodeRid(0),
                id: Uuid([42; 16]),
                r#ref: "n-2a2a2a2a2a".into(),
                name: "Observer".into(),
                name_key: agent_memory_core::text::name_key("Observer"),
                disambig: String::new(),
                kind: "person".into(),
                is_self: false,
                aliases: vec![],
                identities: vec![],
                summary: None,
                trust: Trust::Admin,
                created_at: 0,
                updated_at: 0,
            }])
            .unwrap()[0];
        let mut schedule = |n, reference: &str, schedule| {
            w.put_watchpoint(&NewWatchpoint {
                id: Uuid([n; 16]),
                r#ref: reference.to_string(),
                on_entity: Some(owner),
                on_tool: None,
                schedule: Some(schedule),
                ..touch.clone()
            })
            .unwrap()
        };
        let later_rid = schedule(2, "w-z", later);
        let same_deadline = schedule(3, "w-a", later);
        let acknowledged = schedule(4, "w-delivered", earlier);
        let cancelled = schedule(5, "w-cancelled", earlier);
        let completed = schedule(6, "w-done", earlier);
        w.update_watch_schedule(
            acknowledged,
            &WatchSchedule {
                acknowledged_at: Some(19),
                ..earlier
            },
        )
        .unwrap();
        w.update_watch_schedule(
            cancelled,
            &WatchSchedule {
                cancelled: true,
                ..earlier
            },
        )
        .unwrap();
        w.finish_watchpoint(completed, 19).unwrap();

        let sp = w.savepoint().unwrap();
        w.finish_watchpoint(same_deadline, 19).unwrap();
        let pending = w.pending_watches_window(Some(19), Some(20), 0, 1).unwrap();
        assert_eq!(pending[0].rid, later_rid);
        w.rollback_to(sp).unwrap();
        let pending = w.pending_watches_window(Some(19), Some(20), 0, 1).unwrap();
        assert_eq!(pending[0].rid, same_deadline);
        w.commit().unwrap();
    }
    let b = backend(&r, STORE_STEPS);
    let s = b.open(&id).unwrap();
    let read = s.read().unwrap();
    let watches = read.watchpoints(true).unwrap();
    assert_eq!(watches.len(), 4);
    let touched = read.touch_watchpoints(true).unwrap();
    assert_eq!(touched.len(), 1);
    assert_eq!((touched[0].id, touched[0].schedule), (touch.id, None));
    let pending = read.pending_watches(20).unwrap();
    assert_eq!(pending.iter().map(|w| w.r#ref.as_str()).collect::<Vec<_>>(), ["w-a", "w-z"]);
    assert!(pending.iter().all(|w| w.schedule == Some(later)));
    drop(read);

    let mut w = s.write(WriteOpts::default()).unwrap();
    let t = Tombstone {
        kind: "watchpoint",
        deleted_at: 30,
        reason: "restored deletion".to_string(),
    };
    assert!(w.delete_watchpoint(pending[0].rid, &t).unwrap());
    assert!(w.tombstone(&pending[0].id.hyphenated()).unwrap().is_some());
    assert_eq!(w.pending_watches(20).unwrap().len(), 1);
    w.purge_all_content(31, "purge").unwrap();
    assert!(w.pending_watches(20).unwrap().is_empty());
    w.commit().unwrap();
    assert!(s.read().unwrap().watchpoints(false).unwrap().is_empty());
    assert!(s.check().unwrap().ok);
    let _ = std::fs::remove_dir_all(r);
}

#[test]
fn newer_schema_refusal_leaves_store_bytes_unchanged() {
    let root = root("future");
    let id = {
        let b = backend(&root, STORE_STEPS);
        new_store(b.as_ref(), 0)
    };
    let dir = std::fs::read_dir(root.join("agents")).unwrap().next().unwrap().unwrap().path();
    let db = dir.join("memory.db");
    {
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch("PRAGMA journal_mode = DELETE;").unwrap();
    }
    let before = std::fs::read(&db).unwrap();
    let old = backend(&root, &STORE_STEPS[..STORE_STEPS.len() - 1]);
    let err = old.open(&id).err().expect("older build must refuse the store");
    assert_eq!(err.kind, StoreErrorKind::VersionUnsupported);
    assert_eq!(std::fs::read(&db).unwrap(), before);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn readers_are_pooled_globally_with_the_most_recently_used_stores() {
    let r = root("readers");
    let mut cfg = SqliteConfig::new(&r);
    cfg.reader_pool = 3;
    let b = Arc::new(SqliteBackend::open(cfg).unwrap());
    let stores: Vec<Arc<dyn Store>> = (0..5)
        .map(|n| {
            let id = new_store(b.as_ref(), n);
            b.open(&id).unwrap()
        })
        .collect();
    let budget = b.reader_budget().clone();
    assert_eq!(budget.max(), 3);
    for s in &stores {
        drop(s.read().unwrap());
        assert!(budget.live() <= 3, "never more than the pool: {}", budget.live());
    }
    assert_eq!(budget.live(), 3, "the pool is full of the three most recent stores' readers");
    // A store that has a pooled reader keeps it: no new connection for stores 2, 3, 4.
    for s in &stores[2..] {
        drop(s.read().unwrap());
    }
    assert_eq!(budget.live(), 3);
    // Store 0 asks again: the least recently used other store gives its reader up.
    drop(stores[0].read().unwrap());
    assert_eq!(budget.live(), 3);

    // Everything in use: a request waits 100 ms for a reader, then answers Busy.
    let held: Vec<_> = (0..3).map(|i| stores[i].read().unwrap()).collect();
    let t = Instant::now();
    let busy = stores[3].read().err().expect("no reader for a fourth store");
    assert_eq!(busy.kind, StoreErrorKind::Busy);
    let waited = t.elapsed();
    assert!(waited >= Duration::from_millis(90) && waited < Duration::from_secs(2), "{waited:?}");
    drop(held);
    drop(stores[3].read().unwrap());
    let _ = std::fs::remove_dir_all(r);
}

#[test]
fn a_store_has_at_most_four_readers() {
    let r = root("two");
    let b = Arc::new(SqliteBackend::open(SqliteConfig::new(&r)).unwrap());
    let id = new_store(b.as_ref(), 0);
    let s = b.open(&id).unwrap();
    let held: Vec<_> = (0..4).map(|_| s.read().unwrap()).collect();
    let busy = s.read().err().unwrap();
    assert_eq!(busy.kind, StoreErrorKind::Busy);
    assert_eq!(busy.message, "no read connection free within 100 ms; retry");
    let mut held = held;
    drop(held.pop());
    drop(s.read().unwrap());
    drop(held);
    let _ = std::fs::remove_dir_all(r);
}

#[test]
fn closing_a_store_returns_its_readers_to_the_pool() {
    let r = root("release");
    let mut cfg = SqliteConfig::new(&r);
    cfg.reader_pool = 4;
    let b = Arc::new(SqliteBackend::open(cfg).unwrap());
    let id = new_store(b.as_ref(), 0);
    let budget = b.reader_budget().clone();
    {
        let s = b.open(&id).unwrap();
        let (x, y) = (s.read().unwrap(), s.read().unwrap());
        drop((x, y));
        assert_eq!(budget.live(), 2);
        s.close().unwrap();
    }
    assert_eq!(budget.live(), 0, "dropping the handle frees its slots");
    let _ = std::fs::remove_dir_all(r);
}

#[test]
fn tune_sets_mmap_on_the_stores_connections() {
    let r = root("mmap");
    let b = SqliteBackend::open(SqliteConfig::new(&r)).unwrap();
    let id = new_store(&b, 0);
    drop(b);
    let cfg = Arc::new(SqliteConfig::new(&r));
    let dir = std::fs::read_dir(r.join("agents")).unwrap().flatten().next().unwrap().path();
    let s = SqliteStore::open(cfg, dir.join("memory.db"), id, "agt0".into(), 0).unwrap();
    assert_eq!(s.reader_mmap_size().unwrap(), 0);
    s.tune(&StoreTuning { mmap_bytes: 64 << 20 }).unwrap();
    assert_eq!(s.reader_mmap_size().unwrap(), 64 << 20);
    // The writer picks it up at its next transaction.
    s.write(WriteOpts::default()).unwrap().commit().unwrap();
    s.tune(&StoreTuning { mmap_bytes: 0 }).unwrap();
    assert_eq!(s.reader_mmap_size().unwrap(), 0);
    let _ = std::fs::remove_dir_all(r);
}

#[test]
fn four_readers_per_store_stay_inside_the_global_pool() {
    // The descriptor formula (storage §7.2) counts `max_open / 2` readers in the whole process,
    // whatever the per-store cap: 4 per store must never raise the live total above the pool.
    let r = root("four_global");
    let mut cfg = SqliteConfig::new(&r);
    assert_eq!(cfg.readers_per_store, 4);
    cfg.reader_pool = 6;
    let b = Arc::new(SqliteBackend::open(cfg).unwrap());
    let stores: Vec<Arc<dyn Store>> = (0..4)
        .map(|n| {
            let id = new_store(b.as_ref(), n);
            b.open(&id).unwrap()
        })
        .collect();
    let budget = b.reader_budget().clone();
    for s in &stores {
        let held: Vec<_> = (0..4).map(|_| s.read().unwrap()).collect();
        assert!(budget.live() <= 6, "{}", budget.live());
        drop(held);
    }
    assert!(budget.live() <= 6);
    let _ = std::fs::remove_dir_all(r);
}

#[test]
fn attach_refuses_a_store_whose_agent_id_breaks_the_grammar() {
    // AM-ADR-79: a store copied from another root may carry any id; it is refused before it moves.
    let r = root("attach_id");
    let b = Arc::new(SqliteBackend::open(SqliteConfig::new(&r)).unwrap());
    let id = new_store(b.as_ref(), 0);
    let dir = b.detach(&id).unwrap();
    {
        let c = rusqlite::Connection::open(dir.join("memory.db")).unwrap();
        c.execute("UPDATE store_meta SET value = 'an agent' WHERE key = 'agent_id'", [])
            .unwrap();
    }
    let err = b.attach(&dir, None).unwrap_err();
    assert_eq!(err.kind, StoreErrorKind::Invalid, "{err:?}");
    assert!(err.message.contains("agent_id"), "{}", err.message);
    assert!(dir.join("memory.db").is_file(), "nothing moved");
    // The same store with a good id attaches.
    {
        let c = rusqlite::Connection::open(dir.join("memory.db")).unwrap();
        c.execute("UPDATE store_meta SET value = 'agt0' WHERE key = 'agent_id'", [])
            .unwrap();
    }
    assert_eq!(b.attach(&dir, None).unwrap().agent, "agt0");
    let _ = std::fs::remove_dir_all(r);
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}

#[test]
fn archiving_dates_the_trash_entry_and_purge_removes_the_suffixed_archive_too() {
    let r = root("purge_suffixed");
    let b = Arc::new(SqliteBackend::open(SqliteConfig::new(&r)).unwrap());
    let id = new_store(b.as_ref(), 0);
    let location = std::fs::read_dir(r.join("agents"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name()
        .to_string_lossy()
        .into_owned();
    // The store directory is old; the archive's age runs from the archiving, not from the files.
    let old = std::time::SystemTime::now() - Duration::from_secs(90 * 24 * 3600);
    std::fs::File::open(r.join("agents").join(&location))
        .unwrap()
        .set_modified(old)
        .unwrap();
    b.archive(&id, ArchiveMode::Archive).unwrap();
    let first = r.join("trash").join(&location);
    assert!(first.join("memory.db").is_file());
    let age = first.metadata().unwrap().modified().unwrap().elapsed().unwrap();
    assert!(age < Duration::from_secs(60), "dated by the archive: {age:?}");
    // The same agent comes back from a copy and is archived again: the name is taken, so the
    // second archive is `<location>.<created_at>`.
    let copy = r.join("copy");
    copy_dir(&first, &copy);
    assert_eq!(b.attach(&copy, None).unwrap().state, AgentState::Active);
    b.archive(&id, ArchiveMode::Archive).unwrap();
    let suffixed = r.join("trash").join(format!("{location}.0"));
    assert!(first.is_dir() && suffixed.is_dir(), "two archives in trash/");
    // Purge takes both, and the registry row.
    b.archive(&id, ArchiveMode::Purge).unwrap();
    assert!(!first.exists() && !suffixed.exists(), "both archives are gone");
    assert_eq!(std::fs::read_dir(r.join("trash")).unwrap().count(), 0);
    assert!(b.registry().store_by_agent(&"agt0".to_string()).unwrap().is_none());
    let _ = std::fs::remove_dir_all(r);
}
