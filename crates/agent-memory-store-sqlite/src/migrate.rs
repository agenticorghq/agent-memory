//! The migrations runner (storage §13), in the cheap style: forward-only numbered steps, each in
//! its own transaction with `user_version` set in it; a store newer than the build is refused
//! and never written to. Steps that only add tables or indexes take no backup; a step that
//! rewrites rows would declare it (none yet). Every step says whether the engine can serve a store
//! that has not run it (additive steps can; the background migrator then applies them).

use rusqlite::Connection;

use agent_memory_core::storage::{StoreError, StoreErrorKind};

use crate::rows::err;

/// One schema step.
#[derive(Debug)]
pub struct Step {
    pub version: u32,
    pub name: &'static str,
    pub sql: &'static str,
    /// The engine can serve a store before this step ran.
    pub servable_before: bool,
    /// The step rewrites existing rows (a `VACUUM INTO` backup first, §13).
    pub rewrites_rows: bool,
}

/// Agent store steps (`migrations/sqlite/store`).
pub const STORE: &[Step] = &[
    Step {
        version: 1,
        name: "0001_initial",
        sql: include_str!("../../../migrations/sqlite/store/0001_initial.sql"),
        servable_before: false,
        rewrites_rows: false,
    },
    Step {
        version: 2,
        name: "0002_episode_evidence",
        sql: include_str!("../../../migrations/sqlite/store/0002_episode_evidence.sql"),
        servable_before: false,
        rewrites_rows: false,
    },
    Step {
        version: 3,
        name: "0003_feedback_marks",
        sql: include_str!("../../../migrations/sqlite/store/0003_feedback_marks.sql"),
        servable_before: false,
        rewrites_rows: false,
    },
    // T1 (round 27): threads and provenance; the engine reads and writes the new columns.
    Step {
        version: 4,
        name: "0004_threads",
        sql: include_str!("../../../migrations/sqlite/store/0004_threads.sql"),
        servable_before: false,
        rewrites_rows: false,
    },
    // P2 C4c (round 36): job kind 16; the jobs table is rebuilt to widen its CHECK.
    Step {
        version: 5,
        name: "0005_project_workspace",
        sql: include_str!("../../../migrations/sqlite/store/0005_project_workspace.sql"),
        servable_before: false,
        rewrites_rows: true,
    },
    // P2 C6b (round 41): the index reads use to gather the nodes merged into one.
    Step {
        version: 6,
        name: "0006_node_merges",
        sql: include_str!("../../../migrations/sqlite/store/0006_node_merges.sql"),
        servable_before: false,
        rewrites_rows: false,
    },
    // P2 C7a (round 42): new memories queue for lexical indexing instead of indexing on commit.
    Step {
        version: 7,
        name: "0007_lexical_pending",
        sql: include_str!("../../../migrations/sqlite/store/0007_lexical_pending.sql"),
        servable_before: false,
        rewrites_rows: false,
    },
    // P2 C7b (round 44): the mention indexes carry their reads' whole order.
    Step {
        version: 8,
        name: "0008_mention_order",
        sql: include_str!("../../../migrations/sqlite/store/0008_mention_order.sql"),
        servable_before: false,
        rewrites_rows: false,
    },
    // P2 C7c (round 45): the change log of the code snapshot files.
    Step {
        version: 9,
        name: "0009_code_snapshots",
        sql: include_str!("../../../migrations/sqlite/store/0009_code_snapshots.sql"),
        servable_before: false,
        rewrites_rows: false,
    },
    Step {
        version: 10,
        name: "0010_knowledge_revisions",
        sql: include_str!("../../../migrations/sqlite/store/0010_knowledge_revisions.sql"),
        servable_before: false,
        rewrites_rows: false,
    },
    Step {
        version: 11,
        name: "0011_watch_schedules",
        sql: include_str!("../../../migrations/sqlite/store/0011_watch_schedules.sql"),
        servable_before: false,
        rewrites_rows: false,
    },
    Step {
        version: 12,
        name: "0012_jobs_ready_by_kind",
        sql: include_str!("../../../migrations/sqlite/store/0012_jobs_ready_by_kind.sql"),
        servable_before: true,
        rewrites_rows: false,
    },
    Step {
        version: 13,
        name: "0013_standing_wishes",
        sql: include_str!("../../../migrations/sqlite/store/0013_standing_wishes.sql"),
        servable_before: true,
        rewrites_rows: false,
    },
];

/// Registry steps (`migrations/sqlite/registry`).
pub const REGISTRY: &[Step] = &[
    Step {
        version: 1,
        name: "0001_initial",
        sql: include_str!("../../../migrations/sqlite/registry/0001_initial.sql"),
        servable_before: false,
        rewrites_rows: false,
    },
    // Round 18 (P1a A1): admin credentials by key only. The number is assigned at merge.
    Step {
        version: 2,
        name: "0002_admin_credentials_v2",
        sql: include_str!("../../../migrations/sqlite/registry/0002_admin_credentials_v2.sql"),
        servable_before: false,
        rewrites_rows: true,
    },
];

/// The schema version a set of steps reaches.
pub fn latest(steps: &[Step]) -> u32 {
    steps.iter().map(|s| s.version).max().unwrap_or(0)
}

pub fn user_version(c: &Connection) -> Result<u32, StoreError> {
    // SQLite reads the header cookie on each execution of this PRAGMA.
    c.prepare_cached("PRAGMA user_version")
        .and_then(|mut s| s.query_row([], |r| r.get::<_, i64>(0)))
        .map(|v| v as u32)
        .map_err(|e| err("user_version", e))
}

pub fn compatible_version(c: &Connection, steps: &[Step]) -> Result<u32, StoreError> {
    let current = user_version(c)?;
    let supported = latest(steps);
    if current > supported {
        return Err(StoreError::new(
            StoreErrorKind::VersionUnsupported,
            format!("schema version {current} is newer than this build ({supported})"),
        ));
    }
    Ok(current)
}

/// The steps of `steps` newer than the store's `user_version`.
pub fn pending<'a>(c: &Connection, steps: &'a [Step]) -> Result<Vec<&'a Step>, StoreError> {
    let current = user_version(c)?;
    Ok(steps.iter().filter(|s| s.version > current).collect())
}

/// Applies the pending steps, each in its own transaction; `after` runs inside a step's
/// transaction (seeding). Returns the steps applied.
pub fn run(
    c: &Connection,
    steps: &[Step],
    after: impl FnMut(&Connection, &Step) -> Result<(), StoreError>,
) -> Result<Vec<&'static str>, StoreError> {
    run_limited(c, steps, 0, after)
}

/// Like [`run`], at most `max` steps (0: all). The background migrator applies one step per
/// call so that a foreground batch waits for at most one step.
pub fn run_limited(
    c: &Connection,
    steps: &[Step],
    max: u32,
    mut after: impl FnMut(&Connection, &Step) -> Result<(), StoreError>,
) -> Result<Vec<&'static str>, StoreError> {
    let current = compatible_version(c, steps)?;
    let mut applied = Vec::new();
    for step in steps.iter().filter(|s| s.version > current) {
        if max > 0 && applied.len() as u32 >= max {
            break;
        }
        c.execute_batch("BEGIN IMMEDIATE").map_err(|e| err("migrate", e))?;
        // Another connection may have run this step since `current` was read: look again under the lock.
        if user_version(c).map(|v| v >= step.version).unwrap_or(false) {
            let _ = c.execute_batch("ROLLBACK");
            continue;
        }
        let r = (|| {
            c.execute_batch(step.sql).map_err(|e| err(step.name, e))?;
            after(c, step)?;
            if step.name == "0010_knowledge_revisions" {
                crate::history::seed(c)?;
            }
            foreign_key_check(c)?;
            c.execute_batch(&format!("PRAGMA user_version = {}", step.version))
                .map_err(|e| err(step.name, e))?;
            c.execute_batch("COMMIT").map_err(|e| err(step.name, e))
        })();
        if let Err(e) = r {
            let _ = c.execute_batch("ROLLBACK");
            return Err(e);
        }
        applied.push(step.name);
    }
    Ok(applied)
}

/// The foreign-key check of the tables a step touched (§13; v1 creates them empty).
pub fn foreign_key_check(c: &Connection) -> Result<(), StoreError> {
    let bad: i64 = c
        .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get(0))
        .map_err(|e| err("foreign_key_check", e))?;
    if bad > 0 {
        return Err(StoreError::new(StoreErrorKind::Integrity, "foreign key check failed"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_user_version_reads_the_current_header_cookie() {
        let c = Connection::open_in_memory().unwrap();
        assert_eq!(user_version(&c).unwrap(), 0);
        c.execute_batch("BEGIN IMMEDIATE; CREATE TABLE a (id INTEGER); PRAGMA user_version = 1")
            .unwrap();
        assert_eq!(user_version(&c).unwrap(), 1);
        c.execute_batch("SAVEPOINT sp; PRAGMA user_version = 2").unwrap();
        assert_eq!(user_version(&c).unwrap(), 2);
        c.execute_batch("ROLLBACK TO sp").unwrap();
        assert_eq!(user_version(&c).unwrap(), 1);
        c.execute_batch("ROLLBACK").unwrap();
        assert_eq!(user_version(&c).unwrap(), 0);
        c.execute_batch("BEGIN IMMEDIATE; CREATE TABLE a (id INTEGER); PRAGMA user_version = 3; COMMIT")
            .unwrap();
        assert_eq!(user_version(&c).unwrap(), 3);
    }
}
