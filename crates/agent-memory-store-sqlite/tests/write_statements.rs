//! Reuse the writer connection across commits, savepoints and a deferred commit error.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::storage::*;
use agent_memory_store_sqlite::{SqliteConfig, SqliteStore};
use rusqlite::Connection;

fn receipt(key: &str) -> OpsEntry {
    OpsEntry {
        at: 0,
        op: "Remember".into(),
        caller: "test".into(),
        session: None,
        affected: Vec::new(),
        idempotency_key: Some(key.into()),
        input_hash: Some(format!("input-{key}")),
        result: "ok".into(),
        response: Some(key.as_bytes().to_vec()),
    }
}

#[test]
fn writer_reuses_statements_after_savepoint_and_commit_failure() {
    let root = std::env::temp_dir().join(format!("am-write-statements-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("memory.db");
    let cfg = Arc::new(SqliteConfig::new(root.clone()));
    let store = SqliteStore::open(cfg.clone(), path.clone(), "st-writes".into(), "agt_writes".into(), 0).unwrap();
    // Let the receipt insert succeed and fail only in COMMIT.
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE parent (id INTEGER PRIMARY KEY);
             CREATE TABLE child (id INTEGER REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED);
             CREATE TRIGGER reject_receipt AFTER INSERT ON ops_log WHEN new.idempotency_key = 'reject'
             BEGIN INSERT INTO child VALUES (1); END;",
        )
        .unwrap();

    let caller = "test".to_owned();
    let initial_knowledge = store.read().unwrap().knowledge_revision().unwrap();
    let mut w = store.write(WriteOpts::default()).unwrap();
    let first = w.append_ops(&receipt("first")).unwrap();
    let outer = w.savepoint().unwrap();
    let rolled = w.append_ops(&receipt("outer")).unwrap();
    let inner = w.savepoint().unwrap();
    let newer = w.append_ops(&receipt("inner")).unwrap();
    assert!(newer > rolled && rolled > first);
    assert_eq!(w.revision().unwrap(), newer);
    w.rollback_to(inner).unwrap();
    assert_eq!(w.revision().unwrap(), rolled);
    w.rollback_to(outer).unwrap();
    assert_eq!(w.commit().unwrap(), first);
    let committed_knowledge = Revision(initial_knowledge.0 + 1);

    let mut w = store.write(WriteOpts::default()).unwrap();
    w.savepoint().unwrap();
    w.savepoint().unwrap();
    w.append_ops(&receipt("reject")).unwrap();
    let CommitStep::Durable(durable) = w.prepare_commit().unwrap() else {
        panic!("a foreground write with default settings prepares a durable commit");
    };
    {
        let r = store.read().unwrap();
        assert_eq!(r.revision().unwrap(), first);
        assert!(r.idempotent_response(&caller, "reject").unwrap().is_none());
    }
    assert!(durable().is_err());
    {
        let r = store.read().unwrap();
        assert_eq!(r.revision().unwrap(), first);
        assert_eq!(r.knowledge_revision().unwrap(), committed_knowledge);
        for key in ["outer", "inner", "reject"] {
            assert!(r.idempotent_response(&caller, key).unwrap().is_none());
        }
    }

    let mut w = store.write(WriteOpts { background: true }).unwrap();
    w.savepoint().unwrap();
    assert_eq!(w.commit().unwrap(), first);
    let mut w = store.write(WriteOpts::default()).unwrap();
    w.savepoint().unwrap();
    let next = w.append_ops(&receipt("next")).unwrap();
    assert!(next > first);
    let CommitStep::Durable(durable) = w.prepare_commit().unwrap() else {
        panic!("a foreground write after a background batch prepares a durable commit");
    };
    assert_eq!(durable().unwrap(), next);
    store.checkpoint().unwrap();
    drop(store);

    let store = SqliteStore::open(cfg, path, "st-writes".into(), "agt_writes".into(), 0).unwrap();
    {
        let r = store.read().unwrap();
        assert_eq!(r.revision().unwrap(), next);
        assert_eq!(r.knowledge_revision().unwrap(), Revision(committed_knowledge.0 + 2));
        for (key, rev) in [("first", first), ("next", next)] {
            let stored = r.idempotent_response(&caller, key).unwrap().unwrap();
            assert_eq!(stored.revision, rev);
            assert_eq!(stored.input_hash, format!("input-{key}"));
            assert_eq!(stored.response, key.as_bytes());
        }
        for key in ["outer", "inner", "reject"] {
            assert!(r.idempotent_response(&caller, key).unwrap().is_none());
        }
    }
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}
