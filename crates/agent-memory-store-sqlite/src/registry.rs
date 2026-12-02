//! `registry.db` (storage §7.5): the agent catalogue. Metadata about stores, never memory content;
//! the credential tables exist from schema version 1 and are used from P0.

use std::path::Path;
use std::sync::Mutex;

use agent_memory_core::storage::*;
use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::migrate;
use crate::rows::err;

/// The registry connection (small and rarely written: one connection behind a lock; its writes
/// are durable one-shot commits, storage §7.1).
pub struct SqliteRegistry {
    conn: Mutex<Connection>,
}

fn state_word(s: AgentState) -> &'static str {
    s.word()
}

fn state(w: &str) -> AgentState {
    match w {
        "archived" => AgentState::Archived,
        "detached" | "migrating" => AgentState::Detached,
        _ => AgentState::Active,
    }
}

const SELECT: &str =
    "SELECT store_id, agent_id, display_name, state, layout, created_at, location, (SELECT max(at) FROM registry_log l WHERE l.store = stores.rid AND l.change = 'touch') FROM stores";

fn record(r: &Row<'_>) -> rusqlite::Result<(StoreRecord, String)> {
    Ok((
        StoreRecord {
            id: r.get(0)?,
            agent: r.get(1)?,
            display_name: r.get(2)?,
            state: state(&r.get::<_, String>(3)?),
            layout: r.get(4)?,
            created_at: r.get(5)?,
            last_used_at: r.get(7)?,
        },
        r.get(6)?,
    ))
}

impl SqliteRegistry {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let c = Connection::open(path).map_err(|e| err("open registry", e))?;
        c.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000; PRAGMA trusted_schema = OFF;",
        )
        .map_err(|e| err("registry pragmas", e))?;
        migrate::run(&c, migrate::REGISTRY, |_, _| Ok(()))?;
        Ok(Self { conn: Mutex::new(c) })
    }

    fn c(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A store's record and its directory name.
    pub fn by_store_id(&self, id: &str) -> Result<Option<(StoreRecord, String)>, StoreError> {
        self.c()
            .query_row(&format!("{SELECT} WHERE store_id = ?"), [id], record)
            .optional()
            .map_err(|e| err("registry", e))
    }

    pub fn insert(&self, id: &str, spec: &NewStore, location: &str, schema_version: u32) -> Result<(), StoreError> {
        let c = self.c();
        let settings = crate::json::object(&spec.settings);
        c.execute(
            "INSERT INTO stores(store_id, agent_id, display_name, location, layout, state, schema_version, settings, created_at)
             VALUES (?, ?, ?, ?, 'embedded', 'active', ?, ?, ?)",
            params![
                id,
                spec.agent,
                spec.display_name,
                location,
                i64::from(schema_version),
                settings,
                spec.created_at
            ],
        )
        .map_err(|e| err("registry insert", e))?;
        c.execute(
            "INSERT INTO registry_log(at, actor, change, store, detail) VALUES (?, 'engine', 'create', last_insert_rowid(), '{}')",
            [spec.created_at],
        )
        .map_err(|e| err("registry log", e))?;
        Ok(())
    }

    pub fn remove(&self, id: &str) -> Result<(), StoreError> {
        let c = self.c();
        c.execute(
            "DELETE FROM registry_log WHERE store = (SELECT rid FROM stores WHERE store_id = ?)",
            [id],
        )
        .map_err(|e| err("registry remove", e))?;
        c.execute("DELETE FROM stores WHERE store_id = ?", [id])
            .map_err(|e| err("registry remove", e))?;
        Ok(())
    }
}

impl Registry for SqliteRegistry {
    fn store_by_agent(&self, agent: &AgentId) -> Result<Option<StoreRecord>, StoreError> {
        Ok(self
            .c()
            .query_row(&format!("{SELECT} WHERE agent_id = ?"), [agent], record)
            .optional()
            .map_err(|e| err("registry", e))?
            .map(|r| r.0))
    }

    fn apply(&self, change: RegistryChange) -> Result<(), StoreError> {
        let c = self.c();
        match change {
            RegistryChange::SetState { agent, state } => {
                let n = c
                    .execute(
                        "UPDATE stores SET state = ?, archived_at = CASE WHEN ? = 'archived' THEN coalesce(archived_at, 0) END
                         WHERE agent_id = ?",
                        params![state_word(state), state_word(state), agent],
                    )
                    .map_err(|e| err("registry state", e))?;
                if n == 0 {
                    return Err(StoreError::new(StoreErrorKind::NotFound, "unknown agent"));
                }
            }
            RegistryChange::Touch { agent, at } => {
                // SPEC: storage §7.5 has no last-used column for `RegistryChange::Touch`; E1a keeps one
                // `touch` row per store in `registry_log`.
                c.execute(
                    "DELETE FROM registry_log WHERE change = 'touch' AND store = (SELECT rid FROM stores WHERE agent_id = ?)",
                    [&agent],
                )
                .map_err(|e| err("registry touch", e))?;
                c.execute(
                    "INSERT INTO registry_log(at, actor, change, store) SELECT ?, 'engine', 'touch', rid FROM stores WHERE agent_id = ?",
                    params![at, agent],
                )
                .map_err(|e| err("registry touch", e))?;
            }
        }
        Ok(())
    }

    fn stores(&self, after: Option<&AgentId>, limit: u32) -> Result<Vec<StoreRecord>, StoreError> {
        let c = self.c();
        let mut st = c
            .prepare_cached(&format!("{SELECT} WHERE agent_id > ? ORDER BY agent_id LIMIT ?"))
            .map_err(|e| err("registry stores", e))?;
        let rows = st
            .query_map(params![after.map(String::as_str).unwrap_or(""), i64::from(limit)], record)
            .map_err(|e| err("registry stores", e))?;
        rows.map(|r| r.map(|x| x.0))
            .collect::<rusqlite::Result<_>>()
            .map_err(|e| err("registry stores", e))
    }
}
