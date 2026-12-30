//! P2 C7c (round 45): code snapshot files (storage §10.3). A store of at least `SNAPSHOT_MIN`
//! codes writes a contiguous copy of them when it closes; reads serve the codes from the file
//! plus what changed since, and equal the table's at every step: after flag updates, deletions,
//! new vectors, a reused top rid, a damaged file, and with no file after a secure cleanup.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use agent_memory_core::model::enums::*;
use agent_memory_core::model::vectors::{center_hash, centred_code};
use agent_memory_core::ports::{IdSource, SeqIds};
use agent_memory_core::storage::*;
use agent_memory_store_sqlite::code_snapshot::{self, SNAPSHOT_MIN};
use agent_memory_store_sqlite::{SqliteBackend, SqliteConfig};

fn root(tag: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!(
        "am-snap-{tag}-{}-{}",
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

const DIMS: u32 = 16;

fn space() -> EmbeddingSpace {
    let centre: Vec<f32> = (0..DIMS).map(|i| if i % 2 == 0 { 0.1 } else { -0.1 }).collect();
    EmbeddingSpace {
        id: 0,
        name: format!("test-model@abc/{DIMS}/c01234567"),
        model: "test-model".into(),
        weights_hash: "abc".into(),
        dims: DIMS,
        pooling: "cls".into(),
        query_prefix: String::new(),
        doc_prefix: String::new(),
        max_tokens: 512,
        center_hash: center_hash(&centre),
        code_center: centre,
        state: SpaceState::Active,
        created_at: 1,
    }
}

/// Adds `n` memories with a vector each (vector `k` differs from its neighbours).
fn add(s: &Arc<dyn Store>, ids: &SeqIds, sp: &EmbeddingSpace, id: SpaceId, from: usize, n: usize) -> Vec<MemRid> {
    let mut w = s.write(WriteOpts::default()).unwrap();
    let mems: Vec<NewMemory> = (from..from + n).map(|k| mem(ids, &format!("memory {k}"))).collect();
    let rids = w.insert_memories(&mems).unwrap();
    let writes: Vec<VectorWrite> = rids
        .iter()
        .enumerate()
        .map(|(j, m)| {
            let k = from + j;
            let vec: Vec<f32> = (0..DIMS as usize)
                .map(|i| if (k >> (i % 20)) & 1 == 1 { 0.3 } else { -0.2 })
                .collect();
            VectorWrite {
                memory: *m,
                code: centred_code(&vec, &sp.code_center),
                vec,
            }
        })
        .collect();
    w.put_vectors(id, &writes).unwrap();
    w.commit().unwrap();
    rids
}

type Codes = Vec<(u64, Vec<u8>, u8)>;

/// The table's codes and the store's served codes, which must agree.
fn check(s: &Arc<dyn Store>, id: SpaceId, what: &str) -> Codes {
    let r = s.read().unwrap();
    let table: Codes = r.codes(id).unwrap().into_iter().map(|c| (c.rid.0, c.code, c.flags)).collect();
    let mut served: Codes = Vec::new();
    r.scan_codes(id, &mut |rid, code, flags| served.push((rid.0, code.to_vec(), flags)))
        .unwrap();
    assert_eq!(served.len(), table.len(), "{what}: count");
    assert!(served == table, "{what}: served codes equal the table's");
    table
}

/// Whether the snapshot file serves `space` now (read with a connection of its own).
fn from_file(db: &Path, id: SpaceId) -> Option<Codes> {
    let c = rusqlite::Connection::open(db).unwrap();
    c.execute_batch("BEGIN").unwrap();
    let mut out: Codes = Vec::new();
    let used = code_snapshot::load(&c, id, &mut |rid, code, flags| out.push((rid.0, code.to_vec(), flags))).unwrap();
    used.then_some(out)
}

fn db_file(dir: &Path) -> PathBuf {
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.file_name().is_some_and(|n| n == "memory.db") {
                out.push(p);
            }
        }
    }
    let mut v = Vec::new();
    walk(dir, &mut v);
    assert_eq!(v.len(), 1, "one store file under {dir:?}");
    v.remove(0)
}

#[test]
fn snapshot_serves_the_table_exactly() {
    let dir = root("exact");
    let b = SqliteBackend::open(SqliteConfig::new(&dir)).unwrap();
    let sid = b
        .create(&NewStore {
            store_id: "st-s".into(),
            agent: "agt_s".into(),
            display_name: "S".into(),
            settings: vec![],
            created_at: 0,
        })
        .unwrap();
    let s = b.open(&sid).unwrap();
    let ids = SeqIds::new(5);
    let sp = space();
    let id = {
        let mut w = s.write(WriteOpts::default()).unwrap();
        let id = w.put_space(&sp).unwrap();
        w.commit().unwrap();
        id
    };
    let n = SNAPSHOT_MIN as usize + 1000;
    let rids = add(&s, &ids, &sp, id, 0, n);
    let db = db_file(&dir);
    let file = code_snapshot::path_of(&db, id);
    check(&s, id, "before any snapshot");
    assert!(from_file(&db, id).is_none(), "no file before the store closes");

    s.close().unwrap();
    assert!(file.exists(), "a large space keeps a snapshot");
    let table = check(&s, id, "right after the snapshot");
    assert!(from_file(&db, id).as_ref() == Some(&table), "the file alone serves the table");

    // Flag updates, deletions and new vectors after the file: served from the file plus the log.
    let mut w = s.write(WriteOpts::default()).unwrap();
    let changes: Vec<MemoryChange> = rids[..300]
        .iter()
        .step_by(3)
        .map(|r| MemoryChange {
            rid: *r,
            tier: Some(Tier::Cold),
            ..Default::default()
        })
        .collect();
    w.update_memories(&changes).unwrap();
    let t = Tombstone {
        kind: "memory",
        deleted_at: 1,
        reason: "test".into(),
    };
    w.delete_memories(&rids[1000..1200], &t).unwrap();
    w.commit().unwrap();
    let mut all = rids.clone();
    all.extend(add(&s, &ids, &sp, id, n, 50));
    let table = check(&s, id, "after changes");
    assert!(from_file(&db, id).as_ref() == Some(&table), "the file plus the log serve the table");

    // A second close rewrites the file and prunes the log; an unchanged store keeps it.
    s.close().unwrap();
    let table = check(&s, id, "after the second snapshot");
    assert!(from_file(&db, id).as_ref() == Some(&table), "second");
    let stamp = std::fs::metadata(&file).unwrap().modified().unwrap();
    s.close().unwrap();
    assert_eq!(
        std::fs::metadata(&file).unwrap().modified().unwrap(),
        stamp,
        "nothing changed: no rewrite"
    );

    // A few flag changes and new codes are served from the log; the close keeps the file.
    let mut w = s.write(WriteOpts::default()).unwrap();
    w.update_memories(&[MemoryChange {
        rid: rids[7],
        tier: Some(Tier::Warm),
        ..Default::default()
    }])
    .unwrap();
    w.commit().unwrap();
    all.extend(add(&s, &ids, &sp, id, n + 50, 5));
    s.close().unwrap();
    assert_eq!(
        std::fs::metadata(&file).unwrap().modified().unwrap(),
        stamp,
        "a few changes: no rewrite"
    );
    let table = check(&s, id, "a few changes after the file");
    assert!(from_file(&db, id).as_ref() == Some(&table));
    assert!(code_snapshot::serves(&db, id).unwrap());

    // The top rows deleted (the file's top among them) and their rids reused: the table is read.
    let top8: Vec<MemRid> = {
        let r = s.read().unwrap();
        let mut of = r.codes_of(id, &all).unwrap();
        of.sort_by_key(|(_, c)| c.rid);
        of[of.len() - 8..].iter().map(|(m, _)| *m).collect()
    };
    let mut w = s.write(WriteOpts::default()).unwrap();
    w.delete_memories(&top8, &t).unwrap();
    w.commit().unwrap();
    add(&s, &ids, &sp, id, n + 60, 2);
    assert!(from_file(&db, id).is_none(), "a deleted top row sends the read to the table");
    check(&s, id, "after a reused top rid");

    // A file the store's record does not name (another store's, or an older one) is not used.
    s.close().unwrap();
    assert!(from_file(&db, id).is_some());
    let other = rusqlite::Connection::open(&db).unwrap();
    let key = format!("codes_snapshot:{id}");
    let was: String = other
        .query_row("SELECT value FROM store_meta WHERE key = ?", [&key], |r| r.get(0))
        .unwrap();
    let (seq, _) = was.split_once(':').unwrap();
    other
        .execute(
            "UPDATE store_meta SET value = ? WHERE key = ?",
            [format!("{seq}:{}", "0".repeat(64)), key.clone()],
        )
        .unwrap();
    assert!(from_file(&db, id).is_none(), "the recorded hash names another file");
    check(&s, id, "with another store's file");
    other.execute("UPDATE store_meta SET value = ? WHERE key = ?", [was, key]).unwrap();
    drop(other);

    // A damaged file is not used.
    assert!(from_file(&db, id).is_some());
    let mut bytes = std::fs::read(&file).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0x40;
    std::fs::write(&file, &bytes).unwrap();
    assert!(from_file(&db, id).is_none(), "a damaged file fails its hash");
    check(&s, id, "with a damaged file");

    // Secure cleanup removes the copy with the content.
    s.secure_cleanup().unwrap();
    assert!(!file.exists(), "secure cleanup removes the snapshot");
    check(&s, id, "after secure cleanup");

    // The first step of a space that goes takes its file, and what the store noted about it: so the next ones log
    // nothing. A close before the last step writes no new file.
    s.close().unwrap();
    add(&s, &ids, &sp, id, n + 70, 3);
    assert!(file.exists());
    let c = rusqlite::Connection::open(&db).unwrap();
    for (max, gone) in [(10, false), (1_000_000, true)] {
        let mut w = s.write(WriteOpts::default()).unwrap();
        assert_eq!(w.drop_space(id, max).unwrap(), gone);
        w.commit().unwrap();
        s.close().unwrap();
        let noted = "SELECT (SELECT count(*) FROM memory_codes_log)
                          + (SELECT count(*) FROM store_meta WHERE key LIKE 'codes_snapshot:%')";
        assert_eq!(c.query_row(noted, [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert!(!file.exists());
    }
    assert!(s.read().unwrap().spaces().unwrap().is_empty() && s.read().unwrap().codes(id).unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_small_space_keeps_no_file() {
    let dir = root("small");
    let b = SqliteBackend::open(SqliteConfig::new(&dir)).unwrap();
    let sid = b
        .create(&NewStore {
            store_id: "st-m".into(),
            agent: "agt_m".into(),
            display_name: "M".into(),
            settings: vec![],
            created_at: 0,
        })
        .unwrap();
    let s = b.open(&sid).unwrap();
    let ids = SeqIds::new(5);
    let sp = space();
    let id = {
        let mut w = s.write(WriteOpts::default()).unwrap();
        let id = w.put_space(&sp).unwrap();
        w.commit().unwrap();
        id
    };
    add(&s, &ids, &sp, id, 0, 100);
    s.close().unwrap();
    let db = db_file(&dir);
    assert!(!code_snapshot::path_of(&db, id).exists(), "a small space reads the table");
    assert!(from_file(&db, id).is_none());
    check(&s, id, "small space");
    let _ = std::fs::remove_dir_all(&dir);
}
