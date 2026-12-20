//! The backends the harness and the conformance suite run against: the memory backend, and the
//! embedded SQLite backend on a fresh data root in the temporary directory (removed on drop).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use agent_memory_core::storage::Backend;
use agent_memory_store_memory::MemoryBackend;
use agent_memory_store_sqlite::{Durability, SqliteBackend, SqliteConfig};

/// Which backend a run uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    Memory,
    /// SQLite with `synchronous = FULL` commits (design A).
    Sqlite,
    /// SQLite with `NORMAL` commits (faster test runs; not the durable configuration).
    SqliteNormal,
    /// SQLite with durable-commit design B, the WAL-sync stage in `files` mode (P1a-A4).
    SqliteStage,
}

impl BackendKind {
    pub fn parse(s: &str) -> Option<BackendKind> {
        Some(match s {
            "memory" => BackendKind::Memory,
            "sqlite" => BackendKind::Sqlite,
            "sqlite-normal" => BackendKind::SqliteNormal,
            "sqlite-stage" => BackendKind::SqliteStage,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            BackendKind::Memory => "memory",
            BackendKind::Sqlite => "sqlite",
            BackendKind::SqliteNormal => "sqlite-normal",
            BackendKind::SqliteStage => "sqlite-stage",
        }
    }

    /// A fresh, empty backend.
    pub fn make(self) -> Result<Instance, String> {
        match self {
            BackendKind::Memory => Ok(Instance {
                backend: Arc::new(MemoryBackend::new()),
                dir: None,
            }),
            BackendKind::Sqlite | BackendKind::SqliteNormal | BackendKind::SqliteStage => {
                let dir = TempDir::new("agent-memory-testkit")?;
                let mut cfg = SqliteConfig::new(dir.path.clone());
                cfg.anon_temp = Some(agent_memory_store_sqlite::AnonTempHook(Arc::new(
                    agent_memory_server::open_anonymous_temp,
                )));
                if self == BackendKind::SqliteNormal {
                    cfg.durability = Durability::Normal;
                }
                if self == BackendKind::SqliteStage {
                    cfg.design = agent_memory_store_sqlite::Design::B(agent_memory_store_sqlite::SyncMode::Files);
                }
                let backend = SqliteBackend::open(cfg).map_err(|e| e.to_string())?;
                Ok(Instance {
                    backend: Arc::new(backend),
                    dir: Some(dir),
                })
            }
        }
    }
}

/// A backend with the temporary data root it lives in.
pub struct Instance {
    pub backend: Arc<dyn Backend>,
    pub dir: Option<TempDir>,
}

/// A directory removed (with everything in it) on drop.
pub struct TempDir {
    pub path: PathBuf,
}

impl TempDir {
    pub fn new(prefix: &str) -> Result<TempDir, String> {
        static N: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "{prefix}-{}-{}-{nanos}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(TempDir { path })
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}
