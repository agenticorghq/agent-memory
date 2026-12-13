//! Start checkpointing on the existing pipeline pool before the committing writer would
//! have to do the work. SQLite's 1,000-page autocheckpoint remains the backstop.

use std::time::{Duration, Instant};

use super::{Connection, OpenFlags, SqliteStore, APPLICATION_ID};

const START_PAGES: i64 = 512;
const RETRY_AFTER: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct State {
    last_probe: Option<Instant>,
    pub(super) closed: bool,
}

fn backlog(c: &Connection) -> rusqlite::Result<i64> {
    // NOOP reads counters without starting a checkpoint or acquiring its exclusive lock.
    // The file's size is not a useful proxy: SQLite reuses it across WAL generations.
    c.prepare_cached("PRAGMA main.wal_checkpoint(NOOP)")?.query_row([], |r| {
        let log: i64 = r.get(1)?;
        let copied: i64 = r.get(2)?;
        Ok(log - copied)
    })
}

impl SqliteStore {
    pub(super) fn passive_checkpoint(&self) -> rusqlite::Result<()> {
        // The separate WAL sync design owns descriptor lifetime and sync ordering.
        if self.stage.is_some() {
            return Ok(());
        }
        let Ok(mut state) = self.checkpoint_gate.try_lock() else {
            return Ok(());
        };
        if state.closed || state.last_probe.is_some_and(|t| t.elapsed() < RETRY_AFTER) {
            return Ok(());
        }
        {
            // Never queue behind a foreground transaction. Release the slot before I/O.
            let Ok(slot) = self.writer.conn.try_lock() else {
                return Ok(());
            };
            let Some(c) = slot.as_ref() else { return Ok(()) };
            state.last_probe = Some(Instant::now());
            if backlog(c)? < START_PAGES {
                return Ok(());
            }
        }

        // At most one short-lived connection per running worker. No CREATE, no busy
        // handler, no application writes. A pinned reader can leave part of the WAL
        // uncheckpointed. Back off even if the connection or checkpoint fails.
        let Ok(_directory) = self.admin.try_read() else { return Ok(()) };
        let Some(_slot) = self.readers.try_spare() else { return Ok(()) };
        let c = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        c.execute_batch("PRAGMA busy_timeout=0; PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;")?;
        if c.query_row("PRAGMA application_id", [], |row| row.get::<_, i64>(0))? == APPLICATION_ID
            && c.query_row("SELECT value FROM store_meta WHERE key = 'store_id'", [], |r| r.get::<_, String>(0))? == self.id
        {
            c.execute_batch("PRAGMA main.wal_checkpoint(PASSIVE)")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{Design, SqliteConfig, SyncMode};
    use agent_memory_core::storage::Store;

    fn exercise(case: &str, design: Design, check: impl FnOnce(&SqliteStore)) {
        let root = std::env::temp_dir().join(format!("am-checkpoint-{}-{case}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let mut cfg = SqliteConfig::new(root.clone());
        cfg.design = design;
        let store = SqliteStore::open(Arc::new(cfg), root.join("memory.db"), "st-test".into(), "agt_test".into(), 0).unwrap();
        let c = store.writer.take().unwrap();
        c.execute_batch("CREATE TABLE payload (data BLOB); PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
        store.writer.put(c);
        check(&store);
        store.checkpoint().unwrap();
        assert_eq!(frames(&store), 0);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn frames(store: &SqliteStore) -> i64 {
        let c = store.writer.take().unwrap();
        let result = backlog(&c).unwrap();
        store.writer.put(c);
        result
    }

    fn grow(store: &SqliteStore) {
        let c = store.writer.take().unwrap();
        let page: i64 = c.query_row("PRAGMA page_size", [], |r| r.get(0)).unwrap();
        c.execute("INSERT INTO payload VALUES (zeroblob(?))", [page * (START_PAGES + 10)])
            .unwrap();
        // Writer checked out: a background attempt must return without queuing.
        store.passive_checkpoint().unwrap();
        store.writer.put(c);
        assert!(frames(store) >= START_PAGES);
    }

    #[test]
    fn background_progress_preserves_the_writer_and_automatic_fallback() {
        exercise("progress", Design::A, |s| {
            grow(s);
            s.passive_checkpoint().unwrap();
            assert_eq!(frames(s), 0);
            let c = s.writer.take().unwrap();
            assert_eq!(c.query_row("PRAGMA wal_autocheckpoint", [], |r| r.get::<_, i64>(0)).unwrap(), 1000);
            assert_eq!(c.query_row("PRAGMA synchronous", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
            assert_eq!(c.query_row("SELECT count(*) FROM payload", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
            s.writer.put(c);
        });
    }

    #[test]
    fn pinned_reader_can_delay_progress_without_changing_its_snapshot() {
        exercise("pinned", Design::A, |s| {
            let old = s.reader().unwrap();
            old.execute_batch("BEGIN").unwrap();
            let count = || old.query_row("SELECT count(*) FROM payload", [], |r| r.get::<_, i64>(0)).unwrap();
            assert_eq!(count(), 0);
            grow(s);
            s.passive_checkpoint().unwrap();
            assert!(frames(s) > 0);
            assert_eq!(count(), 0);
            old.execute_batch("ROLLBACK").unwrap();
            s.give_back(old);
            s.checkpoint_gate.lock().unwrap().last_probe = None;
            s.passive_checkpoint().unwrap();
            assert_eq!(frames(s), 0);
        });
    }

    #[test]
    fn directory_operations_and_retired_handles_exclude_maintenance() {
        exercise("lifecycle", Design::A, |s| {
            grow(s);
            let before = frames(s);
            let moving = s.admin.write().unwrap();
            s.passive_checkpoint().unwrap();
            assert_eq!(frames(s), before);
            drop(moving);
            s.checkpoint_gate.lock().unwrap().last_probe = None;
            s.close().unwrap();
            grow(s);
            s.passive_checkpoint().unwrap();
            assert!(frames(s) >= START_PAGES);
        });
    }

    #[test]
    fn truncate_cannot_report_success_with_a_pinned_snapshot() {
        exercise("truncate", Design::A, |s| {
            let old = s.reader().unwrap();
            old.execute_batch("BEGIN; SELECT * FROM payload").unwrap();
            grow(s);
            let c = s.writer.take().unwrap();
            c.execute_batch("PRAGMA busy_timeout=0").unwrap();
            assert_eq!(
                crate::store::truncate_wal(&c).unwrap_err().kind,
                agent_memory_core::storage::StoreErrorKind::Busy
            );
            s.writer.put(c);
            old.execute_batch("ROLLBACK").unwrap();
            s.give_back(old);
        });
    }

    #[test]
    fn external_wal_sync_keeps_its_own_policy() {
        exercise("stage", Design::B(SyncMode::Files), |s| {
            grow(s);
            let before = frames(s);
            s.passive_checkpoint().unwrap();
            assert_eq!(frames(s), before);
        });
    }
}
