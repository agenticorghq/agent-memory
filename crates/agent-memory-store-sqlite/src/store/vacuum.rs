use super::{err, Connection, Ordering, SqliteStore, StoreError};

const LARGE_DATABASE_BYTES: i64 = 8 * 1024 * 1024;

/// Release clean pages and forget the main database mapping. Restoring the
/// mapping limit after this is cheap because SQLite maps on the next access.
fn release_cache(c: &Connection) -> Option<i64> {
    let mmap = c
        .pragma_query_value(Some("main"), "mmap_size", |r| r.get::<_, i64>(0))
        .ok()
        .filter(|&bytes| bytes > 0);
    if mmap.is_some() {
        let _ = c.pragma_update(Some("main"), "mmap_size", 0);
    }
    let _ = c.release_memory();
    mmap
}

fn restore_mmap(c: &Connection, mmap: Option<i64>) -> bool {
    mmap.is_none_or(|bytes| c.pragma_update(Some("main"), "mmap_size", bytes).is_ok())
}

impl SqliteStore {
    pub(super) fn compact(&self, c: &Connection, op: &str) -> Result<(), StoreError> {
        let large = c
            .query_row("SELECT page_count * page_size FROM pragma_page_count, pragma_page_size", [], |r| {
                r.get::<_, i64>(0)
            })
            .is_ok_and(|bytes| bytes >= LARGE_DATABASE_BYTES);
        if !large {
            return c.execute_batch("VACUUM").map_err(|e| err(op, e));
        }

        // The scratch image remains in memory. The bundled Unix VFS can fall
        // back to a named file and ignores failure to unlink it before writes.
        // Release only idle readers' caches. Leased readers keep their snapshots.
        self.readers.retain_idle(|reader| restore_mmap(reader, release_cache(reader)));
        let mmap = release_cache(c);
        let result = c.execute_batch("VACUUM").map_err(|e| err(op, e));
        if !restore_mmap(c, mmap) {
            self.mmap_dirty.store(true, Ordering::Release);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, sync::Arc};

    use agent_memory_core::storage::{Store, StoreTuning};

    use super::*;
    use crate::SqliteConfig;

    fn pragma(c: &Connection, name: &str) -> i64 {
        c.pragma_query_value(Some("main"), name, |r| r.get(0)).unwrap()
    }

    fn count(c: &Connection) -> i64 {
        c.query_row("SELECT count(*) FROM payload", [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn maintenance_preserves_temp_schema_mmap_and_reader_snapshots() {
        let root = std::env::temp_dir().join(format!("am-vacuum-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let store = SqliteStore::open(
            Arc::new(SqliteConfig::new(root.clone())),
            root.join("memory.db"),
            "st-vacuum".into(),
            "agt_vacuum".into(),
            0,
        )
        .unwrap();
        let c = store.writer.take().unwrap();
        c.execute_batch(
            "CREATE TEMP TABLE keep(value INTEGER);
             INSERT INTO temp.keep VALUES (7);
             CREATE TABLE payload(data BLOB);
             INSERT INTO payload VALUES (zeroblob(8388608));",
        )
        .unwrap();
        assert_eq!(pragma(&c, "secure_delete"), 1);
        c.pragma_update(Some("main"), "mmap_size", 8 * 1024 * 1024).unwrap();
        let mmap = pragma(&c, "mmap_size");
        store.writer.put(c);
        store
            .tune(&StoreTuning {
                mmap_bytes: 8 * 1024 * 1024,
            })
            .unwrap();

        let active = store.reader().unwrap();
        active.execute_batch("BEGIN").unwrap();
        assert_eq!(count(&active), 1);
        let c = store.writer.take().unwrap();
        c.execute_batch("INSERT INTO payload VALUES (zeroblob(4))").unwrap();
        store.writer.put(c);
        let idle = store.reader().unwrap();
        assert_eq!(count(&idle), 2);
        let reader_mmap = pragma(&idle, "mmap_size");
        drop(idle);
        store.vacuum().unwrap();
        assert_eq!(store.readers_open(), 2);
        assert_eq!(store.reader_mmap_size().unwrap(), reader_mmap);
        assert_eq!(count(&active), 1);
        active.execute_batch("ROLLBACK").unwrap();
        drop(active);

        let c = store.writer.take().unwrap();
        c.execute_batch("PRAGMA query_only = ON").unwrap();
        store.writer.put(c);
        assert!(store.vacuum().is_err());
        let c = store.writer.take().unwrap();
        assert_eq!(pragma(&c, "mmap_size"), mmap);
        assert_eq!(pragma(&c, "temp_store"), 2);
        assert_eq!(c.query_row("SELECT value FROM temp.keep", [], |r| r.get::<_, i64>(0)).unwrap(), 7);
        c.execute_batch("PRAGMA query_only = OFF").unwrap();
        let marker = b"obsolete-private-payload-7ACB";
        c.execute("INSERT INTO payload VALUES (?1)", [marker.as_slice()]).unwrap();
        let id = c.last_insert_rowid();
        c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        let marker_in_file = || {
            fs::read(root.join("memory.db"))
                .unwrap()
                .windows(marker.len())
                .any(|bytes| bytes == marker)
        };
        assert!(marker_in_file());
        assert_eq!(c.execute("DELETE FROM payload WHERE rowid=?1", [id]).unwrap(), 1);
        store.writer.put(c);
        store.secure_cleanup().unwrap();
        assert!(!marker_in_file());
        assert_eq!(fs::metadata(root.join("memory.db-wal")).unwrap().len(), 0);
        let c = store.writer.take().unwrap();
        assert_eq!(count(&c), 2);
        assert_eq!(pragma(&c, "secure_delete"), 1);
        assert_eq!(pragma(&c, "mmap_size"), mmap);
        assert_eq!(c.query_row("SELECT value FROM temp.keep", [], |r| r.get::<_, i64>(0)).unwrap(), 7);
        store.writer.put(c);
        assert!(store.integrity().unwrap().is_empty());
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }
}
