//! The registry's side of the background migrator (P1a-A3, storage §13): which stores are on an
//! older schema than this build, and recording a store's schema version after it changed.

use agent_memory_core::storage::{AgentId, StoreError};
use rusqlite::params;

use crate::registry::SqliteRegistry;
use crate::rows::err;

impl SqliteRegistry {
    /// Records the schema version a store reached (open or migration), for the migrator.
    pub fn set_schema_version(&self, store_id: &str, version: u32) -> Result<(), StoreError> {
        let c = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        c.execute(
            "UPDATE stores SET schema_version = ? WHERE store_id = ? AND schema_version <> ?",
            params![i64::from(version), store_id, i64::from(version)],
        )
        .map_err(|e| err("registry schema_version", e))?;
        Ok(())
    }

    /// Active agents whose store is below `latest`, by agent id after `after`.
    pub fn behind(&self, latest: u32, after: Option<&AgentId>, limit: u32) -> Result<Vec<AgentId>, StoreError> {
        let c = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut st = c
            .prepare_cached(
                "SELECT agent_id FROM stores WHERE state = 'active' AND schema_version < ? AND agent_id > ?
                 ORDER BY agent_id LIMIT ?",
            )
            .map_err(|e| err("registry behind", e))?;
        let rows = st
            .query_map(
                params![i64::from(latest), after.map(String::as_str).unwrap_or(""), i64::from(limit)],
                |r| r.get::<_, String>(0),
            )
            .map_err(|e| err("registry behind", e))?;
        rows.collect::<rusqlite::Result<_>>().map_err(|e| err("registry behind", e))
    }
}
