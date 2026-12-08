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
    pub(crate) conn: Mutex<Connection>,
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

const SELECT: &str = "SELECT store_id, agent_id, display_name, state, layout, created_at, location, last_used_at FROM stores";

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
        for table in ["rule_index", "identity_index", "source_index"] {
            c.execute(
                &format!("DELETE FROM {table} WHERE store = (SELECT rid FROM stores WHERE store_id = ?)"),
                [id],
            )
            .map_err(|e| err("registry remove", e))?;
        }
        c.execute("DELETE FROM stores WHERE store_id = ?", [id])
            .map_err(|e| err("registry remove", e))?;
        Ok(())
    }
}

impl Registry for SqliteRegistry {
    fn stores_with_rule(&self, key: &RuleKey) -> Result<Vec<AgentId>, StoreError> {
        crate::links::stores_with_rule(&self.c(), key)
    }

    fn stores_knowing(&self, identity: &str) -> Result<Vec<AgentId>, StoreError> {
        crate::links::stores_knowing(&self.c(), identity)
    }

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
            RegistryChange::Credentials(changes) => {
                drop(c);
                return crate::credentials::apply(&self.c(), &changes);
            }
            RegistryChange::Compact => c
                .execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE)")
                .map_err(|e| err("registry compact", e))?,
            RegistryChange::RuleKey { agent, key, held } => crate::links::rule_key(&c, &agent, &key, held)?,
            RegistryChange::Identities { agent, identities, known } => crate::links::identities(&c, &agent, &identities, known)?,
            RegistryChange::Touch { agent, at } => {
                // `stores.last_used_at` (round 14); the core throttles touches to one per store every
                // 10 minutes and one on close, so this is a rare one-row update.
                c.execute(
                    "UPDATE stores SET last_used_at = max(coalesce(last_used_at, ?1), ?1) WHERE agent_id = ?2",
                    params![at, agent],
                )
                .map_err(|e| err("registry touch", e))?;
            }
        }
        Ok(())
    }

    fn token(
        &self,
        hash: &agent_memory_core::credentials::TokenHash,
    ) -> Result<Option<agent_memory_core::credentials::AccessToken>, StoreError> {
        crate::credentials::token_by_hash(&self.c(), hash)
    }

    fn credential(&self, id: &CredentialId) -> Result<Option<agent_memory_core::credentials::Credential>, StoreError> {
        crate::credentials::credential_by_id(&self.c(), id)
    }

    fn enrollment(
        &self,
        code_hash: &agent_memory_core::credentials::CodeHash,
    ) -> Result<Option<agent_memory_core::credentials::EnrollmentRec>, StoreError> {
        crate::credentials::enrollment_by_code(&self.c(), code_hash)
    }

    fn credential_snapshot(&self) -> Result<agent_memory_core::credentials::CredentialSnapshot, StoreError> {
        crate::credentials::snapshot(&self.c())
    }

    fn auth_log(&self, after: i64, limit: u32) -> Result<Vec<agent_memory_core::credentials::AuthLogRow>, StoreError> {
        crate::credentials::auth_log(&self.c(), after, limit)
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
