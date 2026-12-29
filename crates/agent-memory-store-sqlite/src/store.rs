//! One agent store file (storage §7.1, §7.2): the writer connection (owned by the store's writer
//! lane through its slot) and up to `readers` read-only connections opened lazily, each read a
//! consistent snapshot (a deferred transaction started by its first read).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use agent_memory_core::model::predicates::BUILTIN;
use agent_memory_core::storage::*;
use rusqlite::{params, Connection, OpenFlags};

use crate::lengths::Lengths;
use crate::pending::Pending;
use crate::read::{read_impl, Reads};
use crate::readers::{ReaderBudget, ReaderKind, ReaderLease, ReaderPool};
use crate::rows::err;
use crate::walsync::{Design, Rounds, WalStage};
use crate::write::SqliteWriteTxn;
use crate::{migrate, Durability, SqliteConfig};

mod anon_vfs;
mod checkpoint;
mod vacuum;

/// SQLite reports a blocked TRUNCATE as a successful statement with a busy
/// result row. Treat it as incomplete, especially before confirming erasure.
pub(crate) fn truncate_wal(c: &Connection) -> Result<(), StoreError> {
    let busy: i64 = c
        .query_row("PRAGMA main.wal_checkpoint(TRUNCATE)", [], |r| r.get(0))
        .map_err(|e| err("checkpoint", e))?;
    if busy != 0 {
        return Err(StoreError::new(StoreErrorKind::Busy, "WAL checkpoint blocked"));
    }
    Ok(())
}

/// `application_id` of agent stores ("AMEM").
pub const APPLICATION_ID: i64 = 0x414d_454d;

/// The writer connection, lent to one write transaction at a time (a durable commit in flight
/// holds it until `COMMIT` returns: the store's next batch starts after).
pub struct WriterSlot {
    conn: Mutex<Option<Connection>>,
    cv: Condvar,
    /// Last applied `PRAGMA synchronous` state (`true` = FULL, `false` = NORMAL).
    pub(crate) sync_full: AtomicBool,
}

impl WriterSlot {
    fn new(c: Connection, sync_full: bool) -> Self {
        Self {
            conn: Mutex::new(Some(c)),
            cv: Condvar::new(),
            sync_full: AtomicBool::new(sync_full),
        }
    }

    fn take(&self) -> Result<Connection, StoreError> {
        let mut g = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(c) = g.take() {
                return Ok(c);
            }
            g = self.cv.wait(g).unwrap_or_else(|e| e.into_inner());
        }
    }

    pub(crate) fn put(&self, c: Connection) {
        let mut g = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        *g = Some(c);
        self.cv.notify_one();
    }
}

fn pragmas(c: &Connection, cache_kib: i64, sync: &str, mmap: u64) -> Result<(), StoreError> {
    c.execute_batch(&format!(
        "PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000; PRAGMA trusted_schema = OFF;
         PRAGMA temp_store = MEMORY; PRAGMA cache_size = -{cache_kib}; PRAGMA synchronous = {sync};
         PRAGMA mmap_size = {mmap};"
    ))
    .map_err(|e| err("pragmas", e))?;
    c.set_prepared_statement_cache_capacity(128);
    Ok(())
}

/// Opens (creating if needed) the writer connection and brings the schema to the latest version.
pub fn open_writer(path: &Path, cfg: &SqliteConfig, agent: &str, store_id: &str, now: i64) -> Result<Connection, StoreError> {
    if path.exists() {
        let reader = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| err("open", e))?;
        migrate::compatible_version(&reader, cfg.steps)?;
    }
    let c = Connection::open(path).map_err(|e| err("open", e))?;
    let version = migrate::compatible_version(&c, cfg.steps)?;
    let sync = match cfg.durability {
        Durability::Full => "FULL",
        Durability::Normal => "NORMAL",
    };
    c.execute_batch(&format!(
        "PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 1000; PRAGMA journal_size_limit = {};",
        cfg.journal_size_limit
    ))
    .map_err(|e| err("pragmas", e))?;
    pragmas(&c, cfg.writer_cache_kib, sync, 0)?;
    c.execute_batch("PRAGMA main.secure_delete = ON")
        .map_err(|e| err("secure delete", e))?;
    persist_wal(&c, cfg);
    // Storage §13: a store whose pending steps can all be served before they run opens at once on
    // its old schema; the background migrator applies them later. A new file, or a store with a
    // step that cannot be served before, migrates here.
    let pending = migrate::pending(&c, cfg.steps)?;
    let serve_old = version >= 1 && !pending.is_empty() && pending.iter().all(|s| s.servable_before);
    if !serve_old {
        migrate::run(&c, cfg.steps, |c, step| {
            if step.version == 1 {
                seed(c, agent, store_id, now)?;
            }
            Ok(())
        })?;
    }
    crate::lexical::create_vocab(&c)?;
    let stored: Option<String> = c
        .query_row("SELECT value FROM store_meta WHERE key = 'agent_id'", [], |r| r.get(0))
        .map_err(|e| err("store_meta", e))
        .ok();
    if stored.as_deref() != Some(agent) {
        // storage §2.2: a store is never opened under another agent's name.
        return Err(StoreError::new(StoreErrorKind::Integrity, "the store belongs to another agent"));
    }
    Ok(c)
}

/// Version 1's rows: `store_meta`, the predicate registry, `application_id`.
fn seed(c: &Connection, agent: &str, store_id: &str, now: i64) -> Result<(), StoreError> {
    let meta = [
        ("schema_version", "1".to_string()),
        ("store_id", store_id.to_string()),
        ("agent_id", agent.to_string()),
        ("engine_version", env!("CARGO_PKG_VERSION").to_string()),
        ("active_space", String::new()),
        ("created_at", now.to_string()),
    ];
    for (k, v) in meta {
        c.execute("INSERT INTO store_meta(key, value) VALUES (?, ?)", params![k, v])
            .map_err(|e| err("seed", e))?;
    }
    for p in BUILTIN {
        let kinds = |k: &[&str]| if k.is_empty() { "*".to_string() } else { k.join(",") };
        c.execute(
            "INSERT INTO predicates(name, family, cardinality, inverse, symmetric, subject_kinds, object_kinds, in_check, builtin, description)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1, ?)",
            params![
                p.name,
                p.family,
                if p.single { "one" } else { "many" },
                p.inverse,
                p.symmetric,
                kinds(p.subject_kinds),
                kinds(p.object_kinds),
                p.in_check,
                format!("built-in {} predicate", p.family)
            ],
        )
        .map_err(|e| err("seed", e))?;
    }
    c.execute_batch(&format!("PRAGMA application_id = {APPLICATION_ID}"))
        .map_err(|e| err("seed", e))
}

/// `SQLITE_FCNTL_PERSIST_WAL` under design B: the `-wal` file is created once and survives close
/// (idle close and eviction would otherwise delete it, and every reopen create a new inode), so the
/// WAL-sync stage's descriptor stays valid; `journal_size_limit` and `wal_checkpoint(TRUNCATE)`
/// still bound it by truncating.
fn persist_wal(c: &Connection, cfg: &SqliteConfig) {
    if matches!(cfg.design, Design::B(_)) {
        let mut on: i32 = 1;
        let _ = c.file_control(Some("main"), rusqlite::FileControl::PersistWal(&mut on));
    }
}

/// Loads the schema and the FTS5 structure pages into the page cache and the OS cache on open
/// (storage §7.2), so the first request to a freshly opened store does not pay for them.
fn prefetch(c: &Connection, cfg: &SqliteConfig, path: &Path) {
    if let Some(hook) = &cfg.prefetch {
        // The head of the file holds the schema; the platform hook issues `posix_fadvise(WILLNEED)`.
        hook.0(path);
    }
    let _ = c.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0));
    // FTS5 keeps its structure record (id 1) and averages record (id 10) in `<fts>_data`.
    for fts in ["memory_fts", "detail_fts", "node_names", "episode_fts"] {
        let _ = c.query_row(&format!("SELECT count(*) FROM {fts}_data WHERE id IN (1, 10)"), [], |r| {
            r.get::<_, i64>(0)
        });
    }
}

/// One open agent store.
pub struct SqliteStore {
    id: StoreId,
    agent: AgentId,
    path: PathBuf,
    cfg: Arc<SqliteConfig>,
    writer: Arc<WriterSlot>,
    readers: ReaderPool,
    /// `mmap_size` for new connections (`Store::tune`); the writer picks a change up at its next
    /// transaction.
    mmap: AtomicU64,
    mmap_dirty: AtomicBool,
    /// Told the schema version after open and after a migration (the registry's `schema_version`).
    on_version: Option<Arc<dyn Fn(u32) + Send + Sync>>,
    /// Design B's WAL-sync stage.
    stage: Option<Arc<WalStage>>,
    /// Memories still in the pipeline, as a counter (ingestion §3.5).
    pending: Pending,
    /// The row lengths of the full-text indexes, for the readers.
    lengths: Lengths,
    /// Serializes passive work with explicit checkpoints and physical removal.
    checkpoint_gate: Mutex<checkpoint::State>,
    /// Directory moves and detach exclude auxiliary opens across all store handles.
    pub(crate) admin: Arc<std::sync::RwLock<()>>,
}

/// What a store shares with the rest of the process.
#[derive(Clone)]
pub struct FleetCtx {
    pub budget: Arc<ReaderBudget>,
    /// Told the schema version after open and after a migration.
    pub on_version: Option<Arc<dyn Fn(u32) + Send + Sync>>,
    /// The `syncfs` rounds of design B's `syncfs` mode.
    pub rounds: Option<Arc<Rounds>>,
}

impl SqliteStore {
    /// Opens a store with its own reader budget of `cfg.reader_pool` connections.
    pub fn open(cfg: Arc<SqliteConfig>, path: PathBuf, id: StoreId, agent: AgentId, now: i64) -> Result<Self, StoreError> {
        let ctx = FleetCtx {
            budget: ReaderBudget::new(cfg.reader_pool),
            on_version: None,
            rounds: None,
        };
        Self::open_with(cfg, &ctx, path, id, agent, now)
    }

    /// Opens a store whose readers count against the process-wide `budget` (storage §7.2).
    pub fn open_with(
        cfg: Arc<SqliteConfig>,
        ctx: &FleetCtx,
        path: PathBuf,
        id: StoreId,
        agent: AgentId,
        now: i64,
    ) -> Result<Self, StoreError> {
        let mut w = open_writer(&path, &cfg, &agent, &id, now)?;
        let lengths = Lengths::default();
        lengths.follow(&mut w)?;
        prefetch(&w, &cfg, &path);
        let version = migrate::user_version(&w)?;
        let pending = Pending::counted(&w)?;
        if let Some(f) = &ctx.on_version {
            f(version);
        }
        let (budget, on_version) = (&ctx.budget, ctx.on_version.clone());
        let sync_full = cfg.durability == Durability::Full;
        let stage = matches!(cfg.design, Design::B(_))
            .then(|| Arc::new(WalStage::new(path.clone(), ctx.rounds.clone()).skipping(cfg.skip_wal_sync)));
        Ok(Self {
            stage,
            pending,
            lengths,
            id,
            agent,
            path,
            readers: ReaderPool::new(budget, cfg.readers_per_store),
            cfg,
            writer: Arc::new(WriterSlot::new(w, sync_full)),
            checkpoint_gate: Mutex::default(),
            admin: Arc::default(),
            mmap: AtomicU64::new(0),
            mmap_dirty: AtomicBool::new(false),
            on_version,
        })
    }

    fn open_reader(&self) -> Result<Connection, StoreError> {
        let c = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
            .map_err(|e| err("open reader", e))?;
        pragmas(&c, self.cfg.reader_cache_kib, "NORMAL", self.mmap.load(Ordering::Relaxed))?;
        persist_wal(&c, &self.cfg);
        crate::lexical::create_vocab(&c)?;
        c.execute_batch("PRAGMA query_only = 1").map_err(|e| err("open reader", e))?;
        Ok(c)
    }

    /// A reader connection: a pooled one, a new one below the store's and the process' limits, or
    /// one freed within the wait (storage §7.2), else `Busy`.
    fn reader(&self) -> Result<ReaderLease<'_>, StoreError> {
        self.readers.take(ReaderKind::Ordinary, || self.open_reader())
    }

    fn snapshot(&self, kind: ReaderKind, wait: Duration) -> Result<SqliteReadTxn<'_>, StoreError> {
        let c = self.readers.take_with_wait(kind, wait, || self.open_reader())?;
        // The snapshot starts with the transaction's first read: take it now.
        c.execute_batch("BEGIN")
            .and_then(|_| c.query_row("SELECT count(*) FROM store_meta", [], |r| r.get::<_, i64>(0)))
            .map_err(|e| err("read", e))?;
        Ok(SqliteReadTxn {
            conn: c,
            lengths: &self.lengths,
        })
    }

    /// `PRAGMA integrity_check` and `foreign_key_check` of the whole store: the problems found,
    /// empty when the store is sound (the power-loss verifier; `maintain check` is A10's).
    pub fn integrity(&self) -> Result<Vec<String>, StoreError> {
        let c = self.reader()?;
        (|| -> rusqlite::Result<Vec<String>> {
            let mut out = Vec::new();
            let mut st = c.prepare("PRAGMA integrity_check")?;
            for row in st.query_map([], |r| r.get::<_, String>(0))? {
                let m = row?;
                if m != "ok" {
                    out.push(format!("integrity: {m}"));
                }
            }
            let mut st = c.prepare("PRAGMA foreign_key_check")?;
            let n = st.query_map([], |_| Ok(()))?.count();
            if n > 0 {
                out.push(format!("foreign_key_check: {n} violations"));
            }
            Ok(out)
        })()
        .map_err(|e| err("integrity", e))
    }

    /// The `mmap_size` a reader connection of this store runs with (tests, status).
    pub fn reader_mmap_size(&self) -> Result<i64, StoreError> {
        let c = self.reader()?;
        c.query_row("PRAGMA mmap_size", [], |r| r.get::<_, i64>(0))
            .map_err(|e| err("mmap_size", e))
    }

    /// Design B's WAL-sync stage, when this store runs it.
    pub fn wal_stage(&self) -> Option<&Arc<WalStage>> {
        self.stage.as_ref()
    }

    /// Reader connections of this store alive now.
    pub fn readers_open(&self) -> usize {
        self.readers.live()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// A read snapshot on a pooled reader.
pub struct SqliteReadTxn<'s> {
    conn: ReaderLease<'s>,
    lengths: &'s Lengths,
}

impl SqliteReadTxn<'_> {
    fn reads(&self) -> Reads<'_> {
        Reads(&self.conn, Some(self.lengths))
    }
}

read_impl!(SqliteReadTxn<'_>);

impl Store for SqliteStore {
    fn id(&self) -> &StoreId {
        &self.id
    }

    fn agent(&self) -> &AgentId {
        &self.agent
    }

    fn schema_version(&self) -> Result<SchemaVersion, StoreError> {
        let c = self.reader()?;
        migrate::user_version(&c)
    }

    fn read(&self) -> Result<Box<dyn ReadTxn + '_>, StoreError> {
        Ok(Box::new(self.snapshot(ReaderKind::Ordinary, READER_WAIT)?))
    }

    fn read_recall(&self) -> Result<Box<dyn ReadTxn + '_>, StoreError> {
        Ok(Box::new(self.snapshot(ReaderKind::Recall, READER_WAIT)?))
    }

    fn read_recall_with_wait(&self, wait: Duration) -> Result<(Box<dyn ReadTxn + '_>, bool), StoreError> {
        let snapshot = self.snapshot(ReaderKind::Recall, wait)?;
        let pressured = snapshot.conn.pressured;
        Ok((Box::new(snapshot), pressured))
    }

    fn prefers_split_recall(&self) -> bool {
        self.readers.prefers_split_recall()
    }

    fn write(&self, opts: WriteOpts) -> Result<Box<dyn WriteTxn + '_>, StoreError> {
        let c = self.writer.take()?;
        if self.mmap_dirty.swap(false, Ordering::AcqRel) {
            let _ = c.execute_batch(&format!("PRAGMA mmap_size = {}", self.mmap.load(Ordering::Relaxed)));
        }
        let full = self.cfg.durability == Durability::Full && self.stage.is_none();
        Ok(Box::new(SqliteWriteTxn::begin(
            c,
            self.writer.clone(),
            opts.background,
            full,
            self.stage.clone(),
            self.pending.clone(),
            migrate::latest(self.cfg.steps),
        )?))
    }

    fn pending_memories(&self) -> Result<u64, StoreError> {
        Ok(self.pending.get())
    }

    fn reconcile_pending(&self) -> Result<(), StoreError> {
        // On the writer connection: a commit applies its change before the slot is free again.
        let c = self.writer.take()?;
        let r = self.pending.reconcile(&c);
        self.writer.put(c);
        r
    }

    fn migrate(&self, plan: &MigrationPlan) -> Result<MigrationReport, StoreError> {
        let c = self.writer.take()?;
        let from = migrate::user_version(&c);
        let ran = from.and_then(|from| {
            let applied = migrate::run_limited(&c, self.cfg.steps, plan.max_steps, |_, _| Ok(()))?;
            let to = migrate::user_version(&c)?;
            let remaining = self.cfg.steps.iter().filter(|s| s.version > to).count() as u32;
            Ok(MigrationReport {
                from,
                to,
                applied: applied.into_iter().map(String::from).collect(),
                remaining,
            })
        });
        self.writer.put(c);
        let report = ran?;
        if report.to != report.from {
            if let Some(f) = &self.on_version {
                f(report.to);
            }
        }
        Ok(report)
    }

    fn tune(&self, t: &StoreTuning) -> Result<(), StoreError> {
        if self.mmap.swap(t.mmap_bytes, Ordering::AcqRel) != t.mmap_bytes {
            self.mmap_dirty.store(true, Ordering::Release);
            // Idle readers take the new setting in place (a reopen would parse the schema again);
            // one that cannot is closed. A reader in use keeps its old setting until it is closed.
            let pragma = format!("PRAGMA mmap_size = {}", t.mmap_bytes);
            self.readers.retain_idle(|c| c.execute_batch(&pragma).is_ok());
        }
        Ok(())
    }

    fn close(&self) -> Result<(), StoreError> {
        let mut guard = self.checkpoint_gate.lock().unwrap_or_else(|e| e.into_inner());
        guard.closed = true;
        // Connections close when the last handle drops; checkpoint the WAL now (idle close). The
        // code snapshots are written first (best effort: without one the next open reads the table).
        let c = self.writer.take()?;
        let _ = crate::code_snapshot::write_all(&c);
        let r = truncate_wal(&c);
        self.writer.put(c);
        r
    }

    fn check(&self) -> Result<CheckReport, StoreError> {
        let c = self.reader()?;
        crate::maintain::check(&c)
    }

    fn backup_into(&self, dest: &std::path::Path) -> Result<(), StoreError> {
        // The writer connection is idle between batches; `VACUUM INTO` reads a consistent snapshot.
        let c = self.writer.take()?;
        let r = crate::maintain::backup_into(&c, dest);
        self.writer.put(c);
        r
    }

    fn vacuum(&self) -> Result<(), StoreError> {
        let _guard = self.checkpoint_gate.lock().unwrap_or_else(|e| e.into_inner());
        let c = self.writer.take()?;
        let r = self.compact(&c, "vacuum");
        self.writer.put(c);
        r
    }

    fn secure_cleanup(&self) -> Result<(), StoreError> {
        let _guard = self.checkpoint_gate.lock().unwrap_or_else(|e| e.into_inner());
        let c = self.writer.take()?;
        crate::code_snapshot::remove_all(&c);
        let r = crate::forget::optimize_indexes(&c)
            .and_then(|_| self.compact(&c, "secure cleanup"))
            .and_then(|_| truncate_wal(&c));
        self.writer.put(c);
        r
    }

    fn background_checkpoint(&self) {
        // An unavailable or busy worker connection just leaves this to SQLite's normal
        // autocheckpoint. A failed opportunistic checkpoint must not fail the job queue.
        let _ = self.passive_checkpoint();
    }

    fn checkpoint(&self) -> Result<(), StoreError> {
        let _guard = self.checkpoint_gate.lock().unwrap_or_else(|e| e.into_inner());
        let c = self.writer.take()?;
        let _ = crate::code_snapshot::write_all(&c);
        let r = truncate_wal(&c);
        self.writer.put(c);
        r
    }
}
