//! P1b capacity fix 1: the pipeline backlog the back-pressure check reads is a counter
//! (`Store::pending_memories`), and it equals the real query (`pipeline_depth`) after intake,
//! stage moves, rolled back work, deletes, a content purge, a reopen and a reconcile.
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use agent_memory_core::model::enums::*;
use agent_memory_core::ports::{IdSource, SeqIds};
use agent_memory_core::storage::*;
use agent_memory_store_sqlite::{SqliteBackend, SqliteConfig};

fn root(tag: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!(
        "am-pend-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&p);
    p
}

fn mem(ids: &SeqIds, text: &str) -> NewMemory {
    let id = ids.uuid_v7(0);
    let (authority, stored_kind) = Kind::Fact.authority_and_stored();
    NewMemory {
        memory: Memory {
            rid: MemRid(0),
            id,
            r#ref: format!("m-{}", id.tail10()),
            authority,
            stored_kind,
            origin: Origin::Remember,
            trust: Trust::Agent,
            status: Status::Active,
            retired_reason: None,
            stage: Stage::Received,
            tier: Tier::Hot,
            sensitivity: Sensitivity::Normal,
            polarity: None,
            rule_scope: None,
            rule_key: None,
            text: text.into(),
            text_hash: agent_memory_core::text::text_hash(text),
            search_extra: String::new(),
            triple: None,
            subject_rid: None,
            object_rid: None,
            confidence: 1.0,
            stack: None,
            epoch: 1,
            session: None,
            trajectory: None,
            supersedes: None,
            valid_from: 0,
            valid_to: None,
            recorded_at: 0,
            retired_at: None,
            appraisal: Appraisal::default(),
            tags: vec![],
            created_by: "dev".into(),
            has_detail: false,
            source: None,
            stale: false,
            row_version: 0,
        },
        link_hints: LinkHints::default(),
    }
}

fn stage_to(rid: MemRid, stage: Stage) -> MemoryChange {
    MemoryChange {
        rid,
        stage: Some(stage),
        ..Default::default()
    }
}

/// The counter and the real count, which must agree.
fn check(s: &Arc<dyn Store>, want: u64, what: &str) {
    let real = s.read().unwrap().pipeline_depth().unwrap().pending_memories;
    assert_eq!(real, want, "{what}: the real query");
    assert_eq!(s.pending_memories().unwrap(), real, "{what}: the counter");
}

fn commit(w: Box<dyn WriteTxn + '_>) {
    w.commit().unwrap();
}

#[test]
fn the_counter_matches_the_real_query() {
    let r = root("counter");
    let cfg = SqliteConfig::new(&r);
    let b = SqliteBackend::open(cfg).unwrap();
    let id = b
        .create(&NewStore {
            store_id: "st-p".into(),
            agent: "agt_p".into(),
            display_name: "P".into(),
            settings: vec![],
            created_at: 0,
        })
        .unwrap();
    let s = b.open(&id).unwrap();
    let ids = SeqIds::new(5);
    check(&s, 0, "empty");

    // Intake: five memories at `received`.
    let mut w = s.write(WriteOpts::default()).unwrap();
    let rids = w
        .insert_memories(&(0..5).map(|n| mem(&ids, &format!("memory number {n}"))).collect::<Vec<_>>())
        .unwrap();
    commit(w);
    check(&s, 5, "intake");

    // A dropped transaction and a savepoint rollback change nothing.
    {
        let mut w = s.write(WriteOpts::default()).unwrap();
        w.insert_memories(&[mem(&ids, "never committed")]).unwrap();
    }
    check(&s, 5, "dropped transaction");
    let mut w = s.write(WriteOpts::default()).unwrap();
    let sp = w.savepoint().unwrap();
    w.insert_memories(&[mem(&ids, "rolled back")]).unwrap();
    w.update_memories(&[stage_to(rids[0], Stage::Consolidated)]).unwrap();
    w.rollback_to(sp).unwrap();
    w.update_memories(&[stage_to(rids[1], Stage::Consolidated)]).unwrap();
    commit(w);
    check(&s, 4, "savepoint rollback kept one stage move");

    // Stages: moving between pending stages changes nothing, reaching `consolidated` takes one off.
    let mut w = s.write(WriteOpts::default()).unwrap();
    w.update_memories(&[stage_to(rids[0], Stage::Encoded), stage_to(rids[2], Stage::Consolidated)])
        .unwrap();
    commit(w);
    check(&s, 3, "stage moves");
    // Moving the same memory twice in one transaction counts once.
    let mut w = s.write(WriteOpts::default()).unwrap();
    w.update_memories(&[stage_to(rids[3], Stage::Consolidated), stage_to(rids[3], Stage::Encoded)])
        .unwrap();
    commit(w);
    check(&s, 3, "consolidated and back");

    // Deletes: a pending one and a consolidated one.
    let mut w = s.write(WriteOpts::default()).unwrap();
    let t = Tombstone {
        kind: "memory",
        deleted_at: 1,
        reason: "test".into(),
    };
    w.delete_memories(&[rids[0], rids[1]], &t).unwrap();
    commit(w);
    check(&s, 2, "delete");

    // An outside change (what the periodic reconcile exists for) is picked up by it, and by a reopen.
    drop(s);
    let dir = std::fs::read_dir(r.join("agents")).unwrap().flatten().next().unwrap().path();
    let raw = rusqlite::Connection::open(dir.join("memory.db")).unwrap();
    raw.execute("UPDATE memories SET stage = 4 WHERE rid = ?", [rids[3].0 as i64])
        .unwrap();
    drop(raw);
    let s = b.open(&id).unwrap();
    check(&s, 1, "reopen counts the file");
    // Skew it by hand through a second write path: committing a transaction keeps the sum right.
    let mut w = s.write(WriteOpts::default()).unwrap();
    w.insert_memories(&[mem(&ids, "after the reopen")]).unwrap();
    commit(w);
    check(&s, 2, "intake after the reopen");
    s.reconcile_pending().unwrap();
    check(&s, 2, "a reconcile changes nothing when the counter was right");

    // A content purge empties it.
    let mut w = s.write(WriteOpts::default()).unwrap();
    w.purge_all_content(9, "wipe").unwrap();
    commit(w);
    check(&s, 0, "purge");
    drop(s);
    let s = b.open(&id).unwrap();
    check(&s, 0, "reopen after the purge");
    let _ = std::fs::remove_dir_all(r);
}

#[test]
fn reconcile_repairs_a_skewed_counter() {
    let r = root("skew");
    let b = SqliteBackend::open(SqliteConfig::new(&r)).unwrap();
    let id = b
        .create(&NewStore {
            store_id: "st-q".into(),
            agent: "agt_q".into(),
            display_name: "Q".into(),
            settings: vec![],
            created_at: 0,
        })
        .unwrap();
    let s = b.open(&id).unwrap();
    let ids = SeqIds::new(6);
    let mut w = s.write(WriteOpts::default()).unwrap();
    let rids = w
        .insert_memories(&[mem(&ids, "one pending memory"), mem(&ids, "another pending memory")])
        .unwrap();
    commit(w);
    assert_eq!(s.pending_memories().unwrap(), 2);
    // Another connection moves a memory on while the store stays open: the counter is stale.
    let dir = std::fs::read_dir(r.join("agents")).unwrap().flatten().next().unwrap().path();
    let raw = rusqlite::Connection::open(dir.join("memory.db")).unwrap();
    raw.execute("UPDATE memories SET stage = 4 WHERE rid = ?", [rids[0].0 as i64])
        .unwrap();
    drop(raw);
    assert_eq!(s.pending_memories().unwrap(), 2, "the counter is not told");
    s.reconcile_pending().unwrap();
    check(&s, 1, "reconciled");
    let _ = std::fs::remove_dir_all(r);
}

#[test]
fn the_manager_reconciles_open_stores_when_due() {
    use agent_memory_core::runtime::store_manager::StoreManager;
    use std::time::Duration;
    let r = root("manager");
    let b = Arc::new(SqliteBackend::open(SqliteConfig::new(&r)).unwrap());
    b.create(&NewStore {
        store_id: "st-m".into(),
        agent: "agt_m".into(),
        display_name: "M".into(),
        settings: vec![],
        created_at: 0,
    })
    .unwrap();
    let m = StoreManager::new(b, 4);
    let (_, s) = m.active(&"agt_m".to_string()).unwrap().unwrap();
    let ids = SeqIds::new(7);
    let mut w = s.write(WriteOpts::default()).unwrap();
    let rids = w.insert_memories(&[mem(&ids, "pending one"), mem(&ids, "pending two")]).unwrap();
    commit(w);
    let dir = std::fs::read_dir(r.join("agents")).unwrap().flatten().next().unwrap().path();
    let raw = rusqlite::Connection::open(dir.join("memory.db")).unwrap();
    raw.execute("UPDATE memories SET stage = 4 WHERE rid = ?", [rids[0].0 as i64])
        .unwrap();
    drop(raw);
    // Not due yet: a store opened a moment ago keeps its counter.
    assert_eq!(m.reconcile_pending(Duration::from_secs(30), 16), 0);
    assert_eq!(s.pending_memories().unwrap(), 2);
    assert_eq!(m.reconcile_pending(Duration::ZERO, 16), 1);
    check(&s, 1, "reconciled by the manager");
    let _ = std::fs::remove_dir_all(r);
}
