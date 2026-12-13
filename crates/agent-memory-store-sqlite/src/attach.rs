//! P1a-A11: `Backend::detach` and `Backend::attach` (storage §12): file-level moves of an agent
//! store between data roots, and the restore of an archived one from `trash/`.

use std::path::{Path, PathBuf};

use agent_memory_core::storage::*;
use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::rows::err;
use crate::{migrate, store_dir_name, SqliteBackend, APPLICATION_ID};

fn io(op: &str, e: std::io::Error) -> StoreError {
    StoreError::new(StoreErrorKind::Io, format!("{op}: {}", e.kind()))
}

fn bad(msg: impl Into<String>) -> StoreError {
    StoreError::new(StoreErrorKind::Conflict, msg)
}

/// What a store file says about itself.
struct Meta {
    agent: String,
    store_id: String,
    display_name: String,
    created_at: i64,
    version: u32,
}

fn read_meta(dir: &Path) -> Result<Meta, StoreError> {
    let file = dir.join("memory.db");
    if !file.is_file() {
        return Err(StoreError::new(StoreErrorKind::NotFound, "no memory.db in that directory"));
    }
    let c = Connection::open_with_flags(&file, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| err("attach", e))?;
    let app: i64 = c
        .query_row("PRAGMA application_id", [], |r| r.get(0))
        .map_err(|e| err("attach", e))?;
    if app != APPLICATION_ID {
        return Err(StoreError::new(StoreErrorKind::Integrity, "that is not an agent-memory store"));
    }
    let version = migrate::user_version(&c)?;
    let meta = |k: &str| -> Result<Option<String>, StoreError> {
        c.query_row("SELECT value FROM store_meta WHERE key = ?", [k], |r| r.get(0))
            .optional()
            .map_err(|e| err("attach", e))
    };
    let agent = meta("agent_id")?.ok_or_else(|| StoreError::new(StoreErrorKind::Integrity, "the store has no agent_id"))?;
    let display_name = c
        .query_row(
            "SELECT a.alias FROM node_aliases a JOIN nodes n ON n.rid = a.node_rid WHERE n.is_self = 1 ORDER BY a.alias LIMIT 1",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .unwrap_or(None)
        .unwrap_or_else(|| agent.clone());
    Ok(Meta {
        store_id: meta("store_id")?.unwrap_or_default(),
        created_at: meta("created_at")?.and_then(|v| v.parse().ok()).unwrap_or(0),
        display_name,
        agent,
        version,
    })
}

/// Moves a directory: a rename, or (across file systems) a copy and a removal.
fn move_dir(from: &Path, to: &Path) -> Result<(), StoreError> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io("attach", e))?;
    }
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    copy_dir(from, to)?;
    std::fs::remove_dir_all(from).map_err(|e| io("attach", e))
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), StoreError> {
    std::fs::create_dir_all(to).map_err(|e| io("attach", e))?;
    for entry in std::fs::read_dir(from).map_err(|e| io("attach", e))? {
        let entry = entry.map_err(|e| io("attach", e))?;
        let dest = to.join(entry.file_name());
        if entry.file_type().map_err(|e| io("attach", e))?.is_dir() {
            copy_dir(&entry.path(), &dest)?;
        } else {
            std::fs::copy(entry.path(), &dest).map_err(|e| io("attach", e))?;
        }
    }
    Ok(())
}

impl SqliteBackend {
    pub(crate) fn detach_store(&self, id: &StoreId) -> Result<PathBuf, StoreError> {
        let _g = self.admin.write().unwrap_or_else(|e| e.into_inner());
        let (rec, location) = self
            .registry
            .by_store_id(id)?
            .ok_or_else(|| StoreError::new(StoreErrorKind::NotFound, "unknown store"))?;
        if rec.state != AgentState::Active {
            return Err(bad(format!("the agent is {}, not active", rec.state.word())));
        }
        let dir = self.cfg.root.join("agents").join(&location);
        // The registry first, so no new handle is handed out; then everything into the file, nothing
        // left in the log: the directory alone is the store.
        let c = Connection::open_with_flags(dir.join("memory.db"), rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|e| err("detach", e))?;
        c.execute_batch("PRAGMA busy_timeout = 5000").map_err(|e| err("detach", e))?;
        self.registry.apply(RegistryChange::SetState {
            agent: rec.agent.clone(),
            state: AgentState::Detached,
        })?;
        if let Err(e) = crate::store::truncate_wal(&c) {
            self.registry.apply(RegistryChange::SetState {
                agent: rec.agent,
                state: AgentState::Active,
            })?;
            return Err(e);
        }
        Ok(dir)
    }

    pub(crate) fn attach_store(&self, path: &Path, agent: Option<&AgentId>) -> Result<StoreRecord, StoreError> {
        let _g = self.admin.write().unwrap_or_else(|e| e.into_inner());
        let dir = if path.is_file() { path.parent().unwrap_or(path) } else { path };
        let meta = read_meta(dir)?;
        // AM-ADR-79: a store from another data root or an older build may carry any id; it is
        // refused before anything moves.
        agent_memory_core::dispatch::check_id_grammar("agent_id", &meta.agent)
            .map_err(|e| StoreError::new(StoreErrorKind::Invalid, format!("the store's {}", e.message)))?;
        if agent.is_some_and(|a| *a != meta.agent) {
            return Err(bad("the store belongs to another agent"));
        }
        if meta.version > migrate::latest(self.cfg.steps) {
            return Err(StoreError::new(
                StoreErrorKind::VersionUnsupported,
                "the store's schema is newer than this build",
            ));
        }
        let agents = self.cfg.root.join("agents");
        let same = |a: &Path, b: &Path| a.canonicalize().ok().zip(b.canonicalize().ok()).is_some_and(|(x, y)| x == y);
        match self.registry.store_by_agent(&meta.agent)? {
            Some(rec) if rec.state == AgentState::Active => Err(bad("the agent is active here")),
            Some(rec) => {
                let (_, location) = self
                    .registry
                    .by_store_id(&rec.id)?
                    .ok_or_else(|| StoreError::new(StoreErrorKind::NotFound, "unknown store"))?;
                let dest = agents.join(&location);
                if !same(dir, &dest) {
                    if dest.exists() {
                        return Err(bad("the agent's directory here is taken"));
                    }
                    move_dir(dir, &dest)?;
                }
                self.registry.apply(RegistryChange::SetState {
                    agent: rec.agent.clone(),
                    state: AgentState::Active,
                })?;
                self.registry
                    .store_by_agent(&rec.agent)?
                    .ok_or_else(|| StoreError::new(StoreErrorKind::NotFound, "unknown agent"))
            }
            None => {
                if meta.store_id.is_empty() || self.registry.by_store_id(&meta.store_id)?.is_some() {
                    return Err(bad("the store's id is empty or taken here"));
                }
                let location = store_dir_name(&meta.agent, &meta.display_name);
                let dest = agents.join(&location);
                if dest.exists() && !same(dir, &dest) {
                    return Err(bad("the store directory exists"));
                }
                if !same(dir, &dest) {
                    move_dir(dir, &dest)?;
                }
                let spec = NewStore {
                    store_id: meta.store_id.clone(),
                    agent: meta.agent.clone(),
                    display_name: meta.display_name,
                    settings: vec![],
                    created_at: meta.created_at,
                };
                self.registry.insert(&meta.store_id, &spec, &location, meta.version)?;
                self.registry
                    .store_by_agent(&meta.agent)?
                    .ok_or_else(|| StoreError::new(StoreErrorKind::NotFound, "unknown agent"))
            }
        }
    }
}
