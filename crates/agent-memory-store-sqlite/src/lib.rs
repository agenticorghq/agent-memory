//! The embedded backend (storage §7): one SQLite file per agent under `<root>/agents/<slug>--<hash12>/`
//! plus `<root>/registry.db`; schema version 1 of §7.4 and §7.5 applied by the migrations runner
//! (§13); WAL, foreign keys and the pragmas of §7.1; FTS5 (`porter unicode61 remove_diacritics 2`)
//! for gists, details and messages and the `trigram` tokenizer for names. No SQLite extension is
//! loaded: vector search runs in the core over `memory_codes` and `memory_vectors`.
//!
//! Durability (§7.1, §7.3 design A): a foreground batch commits with `synchronous = FULL` (or
//! `NORMAL` by configuration) through the commit pool, off the lane thread; background batches
//! commit with `NORMAL`. The store manager of the core owns handle caching; the fleet extras
//! (global reader budget, idle close, `store.lock`, mmap and fadvise) arrive with P1a.
#![deny(unsafe_code)]

mod activation;
mod appraisal;
mod attach;
#[doc(hidden)]
pub mod code_snapshot;
mod commit;
mod credentials;
mod episode_search;
mod episodes;
mod export;
mod fleet;
mod forget;
mod history;
mod identity;
mod json;
mod lease;
mod lengths;
mod lexical;
mod links;
mod maintain;
mod mentions;
mod merges;
mod migrate;
mod notes;
mod ops;
mod pending;
mod query;
mod ranked;
mod read;
mod read_vectors;
mod readers;
mod registry;
mod rows;
mod sources;
mod spaces;
mod store;
mod threads;
mod walsync;
mod write;

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use agent_memory_core::storage::*;

pub use export::VECTOR_PAGE;
pub use migrate::{latest as latest_version, Step, REGISTRY as REGISTRY_STEPS, STORE as STORE_STEPS};
pub use readers::ReaderBudget;
pub use registry::SqliteRegistry;
pub use store::{FleetCtx, SqliteStore, APPLICATION_ID};
pub use walsync::{Design, Rounds, StageStats, SyncMode, SyncfsHook, WalStage};

/// A hook the platform layer fills in: `posix_fadvise(WILLNEED)` on a store file when it opens
/// (storage §7.2). The crate itself forbids `unsafe`, so the server passes the platform call in.
#[derive(Clone)]
pub struct PrefetchHook(pub Arc<dyn Fn(&Path) + Send + Sync>);

impl std::fmt::Debug for PrefetchHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PrefetchHook")
    }
}

/// A hook the platform layer fills in to open an anonymous (`nlink == 0`), private (`0600`)
/// scratch file in a store's directory before byte 0 is written (M18 bounded-memory `VACUUM`).
#[derive(Clone)]
#[allow(clippy::type_complexity)]
pub struct AnonTempHook(pub Arc<dyn Fn(&Path) -> std::io::Result<std::fs::File> + Send + Sync>);

impl std::fmt::Debug for AnonTempHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AnonTempHook")
    }
}

/// The commit mode of acknowledged batches (storage §7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Durability {
    /// `synchronous = FULL`: an acknowledgement is durable (the default).
    Full,
    /// `synchronous = NORMAL`: by configuration only (tests, benches on throwaway data).
    Normal,
}

/// Settings of the embedded backend.
#[derive(Debug, Clone)]
pub struct SqliteConfig {
    /// The data root (§2.2).
    pub root: PathBuf,
    pub durability: Durability,
    /// Reader connections per open store (§7.2: up to 6, and one less for Recalls).
    pub readers_per_store: usize,
    /// Page cache per connection (§7.2: writers 256 KiB, readers 1.5 MiB).
    pub writer_cache_kib: i64,
    pub reader_cache_kib: i64,
    /// Reader connections kept in the whole process (§7.2: `max_open / 2`, 128 by default),
    /// pooled globally with the most recently used stores.
    pub reader_pool: usize,
    /// The schema steps of agent stores (the build's `STORE_STEPS`; a test passes its own).
    pub steps: &'static [Step],
    pub prefetch: Option<PrefetchHook>,
    /// The durable-commit design (storage §7.3): A, `FULL` commits on the commit pool (default),
    /// or B, `NORMAL` commits and a WAL-sync stage.
    pub design: Design,
    /// `journal_size_limit` in bytes (§7.1: 64 MiB): a WAL larger after a checkpoint is truncated.
    pub journal_size_limit: i64,
    /// **Negative control only** (the power-loss suite): design B's stage acknowledges without
    /// syncing, which must lose acknowledged writes.
    pub skip_wal_sync: bool,
    /// `syncfs(2)`, for design B's `syncfs` mode (the platform crate's call).
    pub syncfs: Option<SyncfsHook>,
    /// Anonymous scratch file opener (`O_TMPFILE | O_EXCL` on Linux) for maintenance `VACUUM`.
    pub anon_temp: Option<AnonTempHook>,
}

impl SqliteConfig {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            durability: Durability::Full,
            readers_per_store: 6,
            writer_cache_kib: 256,
            reader_cache_kib: 1536,
            reader_pool: 128,
            steps: STORE_STEPS,
            prefetch: None,
            design: Design::A,
            journal_size_limit: 64 << 20,
            skip_wal_sync: false,
            syncfs: None,
            anon_temp: None,
        }
    }
}

/// `<slug>--<hash12>`: the display name folded to `[a-z0-9-]` (at most 32), and the first 12 hex
/// digits of blake3 of the agent id (§2.2).
pub fn store_dir_name(agent: &str, display_name: &str) -> String {
    let mut slug = String::new();
    for c in display_name.chars().flat_map(char::to_lowercase) {
        let c = if c.is_ascii_alphanumeric() { c } else { '-' };
        if !(c == '-' && (slug.is_empty() || slug.ends_with('-'))) {
            slug.push(c);
        }
        if slug.len() >= 32 {
            break;
        }
    }
    let slug = slug.trim_end_matches('-');
    let slug = if slug.is_empty() { "agent" } else { slug };
    let hash = blake3::hash(agent.as_bytes()).to_hex();
    format!("{slug}--{}", &hash[..12])
}

/// The embedded backend over one data root.
pub struct SqliteBackend {
    cfg: Arc<SqliteConfig>,
    registry: Arc<SqliteRegistry>,
    budget: Arc<ReaderBudget>,
    rounds: Option<Arc<Rounds>>,
    /// Serializes create, archive and purge (directory moves).
    admin: Arc<RwLock<()>>,
}

fn io(op: &str, e: std::io::Error) -> StoreError {
    StoreError::new(StoreErrorKind::Io, format!("{op}: {}", e.kind()))
}

impl SqliteBackend {
    /// Opens (creating) the data root and its registry.
    pub fn open(cfg: SqliteConfig) -> Result<Self, StoreError> {
        for d in [cfg.root.clone(), cfg.root.join("agents"), cfg.root.join("trash")] {
            std::fs::create_dir_all(&d).map_err(|e| io("data root", e))?;
        }
        let registry = Arc::new(SqliteRegistry::open(&cfg.root.join("registry.db"))?);
        let budget = ReaderBudget::new(cfg.reader_pool);
        let rounds = match (cfg.design, &cfg.syncfs) {
            (Design::B(SyncMode::Syncfs), hook) => {
                // storage §7.3 rule 3: `syncfs` flushes every dirty page of the file system, other
                // tenants' included, so only a data root that is a file system of its own may use it.
                use std::os::unix::fs::MetadataExt;
                let hook = hook
                    .clone()
                    .ok_or_else(|| StoreError::new(StoreErrorKind::Unsupported, "syncfs mode needs the platform syncfs call"))?;
                let root_dev = std::fs::metadata(&cfg.root).map_err(|e| io("data root", e))?.dev();
                let parent_dev = cfg
                    .root
                    .canonicalize()
                    .ok()
                    .and_then(|p| p.parent().map(|p| p.to_path_buf()))
                    .and_then(|p| std::fs::metadata(p).ok())
                    .map(|m| m.dev());
                if parent_dev == Some(root_dev) {
                    return Err(StoreError::new(
                        StoreErrorKind::Unsupported,
                        "syncfs mode needs the data root to be the root of its own file system",
                    ));
                }
                let anchor = std::fs::File::open(&cfg.root).map_err(|e| io("data root", e))?;
                Some(Arc::new(Rounds::new(hook, anchor)))
            }
            _ => None,
        };
        Ok(Self {
            cfg: Arc::new(cfg),
            registry,
            budget,
            rounds,
            admin: Arc::new(RwLock::new(())),
        })
    }

    /// The process-wide reader budget (status, tests).
    pub fn reader_budget(&self) -> &Arc<ReaderBudget> {
        &self.budget
    }

    pub fn root(&self) -> &Path {
        &self.cfg.root
    }

    fn store_path(&self, location: &str) -> PathBuf {
        self.cfg.root.join("agents").join(location).join("memory.db")
    }
}

impl Backend for SqliteBackend {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            name: "sqlite".into(),
            durable: true,
            stemming: true,
            fuzzy: true,
            vector: true,
        }
    }

    fn registry(&self) -> &dyn Registry {
        self.registry.as_ref()
    }

    fn open(&self, id: &StoreId) -> Result<Arc<dyn Store>, StoreError> {
        let (rec, location) = self
            .registry
            .by_store_id(id)?
            .ok_or_else(|| StoreError::new(StoreErrorKind::NotFound, "unknown store"))?;
        // The registry's `schema_version` follows the store's: what the background migrator reads.
        let registry = self.registry.clone();
        let sid = rec.id.clone();
        let on_version: Arc<dyn Fn(u32) + Send + Sync> = Arc::new(move |v| {
            let _ = registry.set_schema_version(&sid, v);
        });
        let ctx = FleetCtx {
            budget: self.budget.clone(),
            on_version: Some(on_version),
            rounds: self.rounds.clone(),
        };
        let mut store = SqliteStore::open_with(
            self.cfg.clone(),
            &ctx,
            self.store_path(&location),
            rec.id,
            rec.agent,
            rec.created_at,
        )?;
        store.admin = self.admin.clone();
        Ok(Arc::new(store))
    }

    fn pending_migrations(&self, after: Option<&AgentId>, limit: u32) -> Result<Vec<AgentId>, StoreError> {
        self.registry.behind(migrate::latest(self.cfg.steps), after, limit)
    }

    // P1a-A11: file-level moves (the work is in `attach.rs`)
    fn detach(&self, id: &StoreId) -> Result<PathBuf, StoreError> {
        self.detach_store(id)
    }

    fn attach(&self, path: &Path, agent: Option<&AgentId>) -> Result<StoreRecord, StoreError> {
        self.attach_store(path, agent)
    }

    fn create(&self, spec: &NewStore) -> Result<StoreId, StoreError> {
        let _g = self.admin.write().unwrap_or_else(|e| e.into_inner());
        if self.registry.store_by_agent(&spec.agent)?.is_some() {
            return Err(StoreError::new(StoreErrorKind::Conflict, "the agent exists"));
        }
        // The store id is the core's UUIDv7 (round 14): backends mint no ids.
        let id = spec.store_id.clone();
        if id.is_empty() || self.registry.by_store_id(&id)?.is_some() {
            return Err(StoreError::new(StoreErrorKind::Conflict, "the store id is empty or taken"));
        }
        let location = store_dir_name(&spec.agent, &spec.display_name);
        let dir = self.cfg.root.join("agents").join(&location);
        if dir.exists() {
            return Err(StoreError::new(StoreErrorKind::Conflict, "the store directory exists"));
        }
        std::fs::create_dir_all(&dir).map_err(|e| io("store directory", e))?;
        // Create and migrate the file, then register it: a crash between leaves an unregistered
        // directory, never a registered store without a schema.
        let made = store::open_writer(&dir.join("memory.db"), &self.cfg, &spec.agent, &id, spec.created_at);
        if let Err(e) = made {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
        drop(made);
        self.registry.insert(&id, spec, &location, migrate::latest(self.cfg.steps))?;
        Ok(id)
    }

    fn archive(&self, id: &StoreId, mode: ArchiveMode) -> Result<(), StoreError> {
        let _g = self.admin.write().unwrap_or_else(|e| e.into_inner());
        let (rec, location) = self
            .registry
            .by_store_id(id)?
            .ok_or_else(|| StoreError::new(StoreErrorKind::NotFound, "unknown store"))?;
        let dir = self.cfg.root.join("agents").join(&location);
        match mode {
            // P1a A11: the registry says archived and the directory moves to `trash/` (storage
            // §12, restorable for 30 days); the store manager refuses an archived agent.
            ArchiveMode::Archive => {
                self.registry.apply(RegistryChange::SetState {
                    agent: rec.agent,
                    state: AgentState::Archived,
                })?;
                if dir.exists() {
                    let trash = self.cfg.root.join("trash");
                    std::fs::create_dir_all(&trash).map_err(|e| io("trash", e))?;
                    let mut dest = trash.join(&location);
                    if dest.exists() {
                        dest = trash.join(format!("{location}.{}", rec.created_at.max(0)));
                    }
                    std::fs::rename(&dir, &dest).map_err(|e| io("archive", e))?;
                    // The archive's age is the directory's modification time: now (the rename
                    // keeps the store's older one), so the 30 days run from the deletion.
                    if let Ok(f) = std::fs::File::open(&dest) {
                        let _ = f.set_modified(std::time::SystemTime::now());
                    }
                }
            }
            ArchiveMode::Purge => {
                // An archive that found its name taken is `<location>.<created_at>` (storage §12).
                let trash = self.cfg.root.join("trash");
                let suffixed = trash.join(format!("{location}.{}", rec.created_at.max(0)));
                for d in [dir.clone(), trash.join(&location), suffixed] {
                    if d.exists() {
                        std::fs::remove_dir_all(&d).map_err(|e| io("purge", e))?;
                    }
                }
                self.registry.remove(id)?;
            }
        }
        Ok(())
    }
}
