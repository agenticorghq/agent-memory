//! The migrations runner (storage §13), in the cheap style: forward-only numbered steps, each in
//! its own transaction with `user_version` set in it; a store newer than the build is refused
//! and never written to. Steps that only add tables or indexes take no backup; a step that
//! rewrites rows would declare it (none yet). Every step says whether the engine can serve a store
//! that has not run it (additive steps can; the background migrator then applies them).

use rusqlite::Connection;

use agent_memory_core::storage::{StoreError, StoreErrorKind};

use crate::rows::err;

/// One schema step.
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
    c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
        .map(|v| v as u32)
        .map_err(|e| err("user_version", e))
}

/// Applies the pending steps, each in its own transaction; `after` runs inside a step's
/// transaction (seeding). Returns the steps applied.
pub fn run(
    c: &Connection,
    steps: &[Step],
    mut after: impl FnMut(&Connection, &Step) -> Result<(), StoreError>,
) -> Result<Vec<&'static str>, StoreError> {
    let current = user_version(c)?;
    if current > latest(steps) {
        return Err(StoreError::new(
            StoreErrorKind::VersionUnsupported,
            format!("schema version {current} is newer than this build ({})", latest(steps)),
        ));
    }
    let mut applied = Vec::new();
    for step in steps.iter().filter(|s| s.version > current) {
        c.execute_batch("BEGIN IMMEDIATE").map_err(|e| err("migrate", e))?;
        let r = (|| {
            c.execute_batch(step.sql).map_err(|e| err(step.name, e))?;
            after(c, step)?;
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
