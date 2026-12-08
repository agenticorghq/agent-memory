//! One agent store file (storage §7.1, §7.2): the writer connection (owned by the store's writer
//! lane through its slot) and up to `readers` read-only connections opened lazily, each read a
//! consistent snapshot (a deferred transaction started by its first read).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use agent_memory_core::model::predicates::BUILTIN;
use agent_memory_core::storage::*;
use rusqlite::{params, Connection, OpenFlags};

use crate::read::{read_impl, Reads};
use crate::rows::err;
use crate::write::SqliteWriteTxn;
use crate::{migrate, Durability, SqliteConfig};

/// `application_id` of agent stores ("AMEM").
pub const APPLICATION_ID: i64 = 0x414d_454d;

/// The writer connection, lent to one write transaction at a time (a durable commit in flight
/// holds it until `COMMIT` returns: the store's next batch starts after).
pub struct WriterSlot {
    conn: Mutex<Option<Connection>>,
    cv: Condvar,
}

impl WriterSlot {
    fn new(c: Connection) -> Self {
        Self {
            conn: Mutex::new(Some(c)),
            cv: Condvar::new(),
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

fn pragmas(c: &Connection, cache_kib: i64, sync: &str) -> Result<(), StoreError> {
    c.execute_batch(&format!(
        "PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000; PRAGMA trusted_schema = OFF;
         PRAGMA temp_store = MEMORY; PRAGMA cache_size = -{cache_kib}; PRAGMA synchronous = {sync};"
    ))
    .map_err(|e| err("pragmas", e))?;
    c.set_prepared_statement_cache_capacity(128);
    Ok(())
}

/// Opens (creating if needed) the writer connection and brings the schema to the latest version.
pub fn open_writer(path: &Path, cfg: &SqliteConfig, agent: &str, store_id: &str, now: i64) -> Result<Connection, StoreError> {
    let c = Connection::open(path).map_err(|e| err("open", e))?;
    let sync = match cfg.durability {
        Durability::Full => "FULL",
        Durability::Normal => "NORMAL",
    };
    c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 1000; PRAGMA journal_size_limit = 67108864;")
        .map_err(|e| err("pragmas", e))?;
    pragmas(&c, cfg.writer_cache_kib, sync)?;
    migrate::run(&c, migrate::STORE, |c, step| {
        if step.version == 1 {
            seed(c, agent, store_id, now)?;
        }
        Ok(())
    })?;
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

/// One open agent store.
pub struct SqliteStore {
    id: StoreId,
    agent: AgentId,
    path: PathBuf,
    cfg: Arc<SqliteConfig>,
    writer: Arc<WriterSlot>,
    readers: Mutex<(Vec<Connection>, usize)>,
    readers_cv: Condvar,
}

impl SqliteStore {
    pub fn open(cfg: Arc<SqliteConfig>, path: PathBuf, id: StoreId, agent: AgentId, now: i64) -> Result<Self, StoreError> {
        let w = open_writer(&path, &cfg, &agent, &id, now)?;
        Ok(Self {
            id,
            agent,
            path,
            cfg,
            writer: Arc::new(WriterSlot::new(w)),
            readers: Mutex::new((Vec::new(), 0)),
            readers_cv: Condvar::new(),
        })
    }

    fn open_reader(&self) -> Result<Connection, StoreError> {
        let c = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
            .map_err(|e| err("open reader", e))?;
        pragmas(&c, self.cfg.reader_cache_kib, "NORMAL")?;
        crate::lexical::create_vocab(&c)?;
        c.execute_batch("PRAGMA query_only = 1").map_err(|e| err("open reader", e))?;
        Ok(c)
    }

    /// A reader connection: a pooled one, a new one below the limit, or one freed within 100 ms
    /// (storage §7.2), else `Busy`.
    fn reader(&self) -> Result<Connection, StoreError> {
        let deadline = Instant::now() + Duration::from_millis(100);
        let mut g = self.readers.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(c) = g.0.pop() {
                return Ok(c);
            }
            if g.1 < self.cfg.readers_per_store {
                g.1 += 1;
                drop(g);
                let c = self.open_reader();
                if c.is_err() {
                    self.readers.lock().unwrap_or_else(|e| e.into_inner()).1 -= 1;
                }
                return c;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(StoreError::new(StoreErrorKind::Busy, "no reader within 100 ms"));
            }
            g = self.readers_cv.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    fn give_back(&self, c: Connection) {
        let mut g = self.readers.lock().unwrap_or_else(|e| e.into_inner());
        g.0.push(c);
        self.readers_cv.notify_one();
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// A read snapshot on a pooled reader.
pub struct SqliteReadTxn<'s> {
    conn: Option<Connection>,
    store: &'s SqliteStore,
}

impl SqliteReadTxn<'_> {
    fn reads(&self) -> Reads<'_> {
        match &self.conn {
            Some(c) => Reads(c),
            None => unreachable!("a read transaction holds its connection until dropped"),
        }
    }
}

impl Drop for SqliteReadTxn<'_> {
    fn drop(&mut self) {
        if let Some(c) = self.conn.take() {
            if c.execute_batch("ROLLBACK").is_ok() {
                self.store.give_back(c);
            } else {
                self.store.readers.lock().unwrap_or_else(|e| e.into_inner()).1 -= 1;
            }
        }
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
        let v = migrate::user_version(&c);
        self.give_back(c);
        v
    }

    fn read(&self) -> Result<Box<dyn ReadTxn + '_>, StoreError> {
        let c = self.reader()?;
        // The snapshot starts with the transaction's first read: take it now.
        let begun = c
            .execute_batch("BEGIN")
            .and_then(|_| c.query_row("SELECT count(*) FROM store_meta", [], |r| r.get::<_, i64>(0)));
        if let Err(e) = begun {
            let _ = c.execute_batch("ROLLBACK");
            self.give_back(c);
            return Err(err("read", e));
        }
        Ok(Box::new(SqliteReadTxn {
            conn: Some(c),
            store: self,
        }))
    }

    fn write(&self, opts: WriteOpts) -> Result<Box<dyn WriteTxn + '_>, StoreError> {
        let c = self.writer.take()?;
        let full = self.cfg.durability == Durability::Full;
        Ok(Box::new(SqliteWriteTxn::begin(c, self.writer.clone(), opts.background, full)?))
    }

    fn close(&self) -> Result<(), StoreError> {
        // Connections close when the last handle drops; checkpoint the WAL now (idle close).
        let c = self.writer.take()?;
        let r = c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").map_err(|e| err("checkpoint", e));
        self.writer.put(c);
        r
    }

    fn check(&self) -> Result<CheckReport, StoreError> {
        let c = self.reader()?;
        let r = crate::maintain::check(&c);
        self.give_back(c);
        r
    }

    fn backup_into(&self, dest: &std::path::Path) -> Result<(), StoreError> {
        // The writer connection is idle between batches; `VACUUM INTO` reads a consistent snapshot.
        let c = self.writer.take()?;
        let r = crate::maintain::backup_into(&c, dest);
        self.writer.put(c);
        r
    }

    fn vacuum(&self) -> Result<(), StoreError> {
        let c = self.writer.take()?;
        let r = c.execute_batch("VACUUM").map_err(|e| err("vacuum", e));
        self.writer.put(c);
        r
    }

    fn checkpoint(&self) -> Result<(), StoreError> {
        let c = self.writer.take()?;
        let r = c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").map_err(|e| err("checkpoint", e));
        self.writer.put(c);
        r
    }
}
