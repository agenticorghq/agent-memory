use std::path::Path;

use super::{anon_vfs, err, persist_wal, Connection, Durability, OpenFlags, Ordering, SqliteStore, StoreError};

const LARGE_DATABASE_BYTES: i64 = 8 * 1024 * 1024;
const MAINT_CACHE_KIB: i64 = 4096;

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
        let read_only = c
            .pragma_query_value(Some("main"), "query_only", |r| r.get::<_, i64>(0))
            .map_err(|e| err(op, e))?;
        if read_only != 0 {
            return Err(err(
                op,
                rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_READONLY),
                    Some("attempt to write a readonly database".into()),
                ),
            ));
        }
        let large = c
            .query_row("SELECT page_count * page_size FROM pragma_page_count, pragma_page_size", [], |r| {
                r.get::<_, i64>(0)
            })
            .is_ok_and(|bytes| bytes >= LARGE_DATABASE_BYTES);
        if !large {
            return c.execute_batch("VACUUM").map_err(|e| err(op, e));
        }

        // Release only idle readers' caches. Leased readers keep their snapshots.
        // Run VACUUM on a short-lived maintenance connection using the fail-closed
        // `"am_anon_temp"` VFS so the temporary image never enters process RAM or
        // creates a named file on disk, while preserving `c`'s `temp` schema.
        self.compact_anonymous(c, op).map(|_| ())
    }

    fn compact_anonymous(&self, c: &Connection, op: &str) -> Result<u64, StoreError> {
        let _directory = self.admin.read().unwrap_or_else(|e| e.into_inner());
        self.readers.retain_idle(|reader| restore_mmap(reader, release_cache(reader)));
        let mmap = release_cache(c);
        let result = self.vacuum_on_anon_connection(op);
        if !restore_mmap(c, mmap) {
            self.mmap_dirty.store(true, Ordering::Release);
        }
        result
    }

    fn vacuum_on_anon_connection(&self, op: &str) -> Result<u64, StoreError> {
        anon_vfs::register().map_err(|e| err(op, e))?;
        let dir = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let guard = anon_vfs::ScratchGuard::arm(dir, self.cfg.anon_temp.clone());
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let m = Connection::open_with_flags_and_vfs(&self.path, flags, anon_vfs::VFS_NAME).map_err(|e| err(op, e))?;
        let sync = match self.cfg.durability {
            Durability::Full => "FULL",
            Durability::Normal => "NORMAL",
        };
        m.execute_batch(&format!(
            "PRAGMA busy_timeout = 5000; PRAGMA trusted_schema = OFF; PRAGMA main.secure_delete = ON;
             PRAGMA synchronous = {sync}; PRAGMA mmap_size = 0; PRAGMA cache_size = -{MAINT_CACHE_KIB};
             PRAGMA temp_store = FILE;"
        ))
        .map_err(|e| err(op, e))?;
        persist_wal(&m, &self.cfg);
        crate::lexical::create_vocab(&m)?;
        let res = m.execute_batch("VACUUM").map_err(|e| err(op, e));
        drop(m);
        #[cfg(test)]
        let opens = guard.opens();
        #[cfg(not(test))]
        let opens = 0;
        drop(guard);
        res.map(|()| opens)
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
        assert_eq!(
            fs::read_dir(&root)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    !matches!(n.as_str(), "memory.db" | "memory.db-wal" | "memory.db-shm")
                })
                .count(),
            0,
            "no residual scratch files in store directory"
        );
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn anonymous_vacuum_fails_closed_on_open_linked_mode_and_unguarded_errors() {
        use std::io;
        use std::os::unix::fs::OpenOptionsExt;
        use std::sync::atomic::{AtomicUsize, Ordering as AOrd};

        use crate::AnonTempHook;

        let root = std::env::temp_dir().join(format!("am-vacuum-neg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();

        let make_store = |name: &str, hook: Option<AnonTempHook>| {
            let dir = root.join(name);
            fs::create_dir(&dir).unwrap();
            let mut cfg = SqliteConfig::new(dir.clone());
            cfg.anon_temp = hook;
            let store = SqliteStore::open(Arc::new(cfg), dir.join("memory.db"), format!("st-{name}"), format!("agt-{name}"), 0).unwrap();
            let c = store.writer.take().unwrap();
            c.execute_batch(
                "CREATE TEMP TABLE keep(v INTEGER); INSERT INTO temp.keep VALUES (42);
                 CREATE TABLE payload(data BLOB); INSERT INTO payload VALUES (zeroblob(8388608));",
            )
            .unwrap();
            store.writer.put(c);
            (dir, store)
        };

        // 1. Open failure (e.g., ENOSPC / EACCES / unlink error) fails closed before byte 0.
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = calls.clone();
        let (dir1, s1) = make_store(
            "open_fail",
            Some(AnonTempHook(Arc::new(move |_| {
                calls_ref.fetch_add(1, AOrd::Relaxed);
                Err(io::Error::new(io::ErrorKind::StorageFull, "injected open ENOSPC"))
            }))),
        );
        assert!(s1.vacuum().is_err());
        assert!(calls.load(AOrd::Relaxed) >= 1);
        assert!(s1.integrity().unwrap().is_empty());
        let c = s1.writer.take().unwrap();
        assert_eq!(c.query_row("SELECT v FROM temp.keep", [], |r| r.get::<_, i64>(0)).unwrap(), 42);
        s1.writer.put(c);
        drop(s1);
        let _ = dir1;

        // 2. Non-zero nlink (unlinked check bypassed by faulty hook) is rejected before byte 0.
        let leaked_path = root.join("linked_guard_file");
        let leaked_clone = leaked_path.clone();
        let (_dir2, s2) = make_store(
            "linked_fail",
            Some(AnonTempHook(Arc::new(move |_| {
                fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .mode(0o600)
                    .open(&leaked_clone)
            }))),
        );
        assert!(s2.vacuum().is_err());
        assert_eq!(fs::metadata(&leaked_path).unwrap().len(), 0, "zero bytes written to linked file");
        assert!(s2.integrity().unwrap().is_empty());
        drop(s2);

        // 3. Successful large vacuum proves the anon VFS actually opened >= 1 scratch file
        //    and left zero extra entries in the store directory.
        let (dir3, s3) = make_store("ok_anon", None);
        let c = s3.writer.take().unwrap();
        let opens = s3.compact_anonymous(&c, "vacuum").unwrap();
        s3.writer.put(c);
        assert!(opens >= 1, "expected anonymous VFS scratch open during VACUUM");
        let extras: Vec<_> = fs::read_dir(&dir3)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !matches!(n.as_str(), "memory.db" | "memory.db-wal" | "memory.db-shm"))
            .collect();
        assert!(extras.is_empty(), "unexpected files left behind: {extras:?}");
        assert!(s3.integrity().unwrap().is_empty());
        drop(s3);

        // 4. Unguarded open on the am_anon_temp VFS fails closed on any temp file creation.
        anon_vfs::register().unwrap();
        let unguarded = Connection::open_with_flags_and_vfs(
            root.join("ok_anon/memory.db"),
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            anon_vfs::VFS_NAME,
        )
        .unwrap();
        unguarded.execute_batch("PRAGMA temp_store = FILE;").unwrap();
        assert!(
            unguarded.execute_batch("VACUUM").is_err(),
            "unguarded am_anon_temp VACUUM must fail closed"
        );
        drop(unguarded);

        // 5. Real mid-VACUUM kernel ENOSPC test when a tiny tmpfs directory is supplied.
        if let Ok(tiny_dir) = std::env::var("AM_TINY_TMPFS") {
            let tiny = std::path::PathBuf::from(tiny_dir);
            let tiny_clone = tiny.clone();
            let (_dir4, s4) = make_store(
                "enospc_mid_vacuum",
                Some(AnonTempHook(Arc::new(move |_| {
                    let path = tiny_clone.join(format!(".am-enospc-{}", std::process::id()));
                    let f = fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .create_new(true)
                        .mode(0o600)
                        .open(&path)?;
                    fs::remove_file(&path)?;
                    Ok(f)
                }))),
            );
            assert!(s4.vacuum().is_err(), "mid-VACUUM ENOSPC on 2 MiB tmpfs must fail");
            assert_eq!(fs::read_dir(&tiny).unwrap().count(), 0, "tiny tmpfs must have zero files");
            let c = s4.writer.take().unwrap();
            assert_eq!(c.query_row("SELECT v FROM temp.keep", [], |r| r.get::<_, i64>(0)).unwrap(), 42);
            s4.writer.put(c);
            assert!(s4.integrity().unwrap().is_empty());
            drop(s4);
        }

        fs::remove_dir_all(root).unwrap();
    }
}
