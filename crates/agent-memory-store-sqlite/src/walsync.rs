//! The WAL-sync stage of durable-commit design B (storage §7.3, P1a-A4).
//!
//! The lane commits with `synchronous = NORMAL` and the core's sync stage calls
//! [`WalStage::wait_durable`]; this stage makes the store's `-wal` durable, so a store's next batch
//! commits while the previous sync is in flight and one `fdatasync` covers several batches. Because
//! SQLite then never syncs the WAL itself, the stage owns three rules that its `FULL` path would
//! otherwise cover:
//!
//! 1. **The WAL's directory entry.** Whenever the stage sees a WAL inode it has not synced the
//!    directory for (the first after open, or any new one) it `fsync`s the store's directory before
//!    it reports anything durable. Connections set `SQLITE_FCNTL_PERSIST_WAL`, so the file is created
//!    once and survives close.
//! 2. **No stale descriptor.** The stage opens its `-wal` descriptor only after SQLite created the
//!    file, never with `O_CREAT`, and compares the descriptor's `(st_dev, st_ino)` with the path's
//!    before every sync; on a mismatch (deleted and recreated: a reopen, an external tool, a
//!    restore) it reopens, syncs it and the directory first, so it never syncs an unlinked inode in
//!    place of the real WAL.
//! 3. **`syncfs` only on a file system of its own** (checked by the backend at open): one `syncfs()`
//!    round covers every store, metadata included, but also every other tenant's dirty pages.

use std::fs::File;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use agent_memory_core::storage::{StoreError, StoreErrorKind, WalSync};

/// How the stage makes a WAL durable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncMode {
    /// `fdatasync` of each dirty `-wal` (std's `sync_data`), one per store at a time; on macOS
    /// std's `sync_data` is `F_FULLFSYNC`.
    Files,
    /// One `syncfs()` round for every store at once; refused unless the data root is its own file
    /// system.
    Syncfs,
}

/// The durable-commit design of the store (storage §7.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Design {
    /// `FULL` commits on the commit pool: SQLite's own durability logic (the default).
    A,
    /// `NORMAL` commits and a WAL-sync stage.
    B(SyncMode),
}

/// `syncfs(2)` on the file system holding a file (the platform crate's call, passed in because this
/// crate forbids `unsafe`).
#[derive(Clone)]
pub struct SyncfsHook(pub Arc<SyncfsFn>);

/// The shape of the `syncfs` call.
pub type SyncfsFn = dyn Fn(&File) -> io::Result<()> + Send + Sync;

impl std::fmt::Debug for SyncfsHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SyncfsHook")
    }
}

/// What the stage did, for tests and the bench.
#[derive(Debug, Default)]
pub struct StageStats {
    /// `fdatasync` calls (or `syncfs` rounds led by this stage).
    pub syncs: AtomicU64,
    /// Directory `fsync`s (rule 1).
    pub dir_syncs: AtomicU64,
    /// Descriptors reopened because the path's inode changed (rule 2).
    pub reopens: AtomicU64,
    /// Largest number of waiters one sync covered.
    pub max_covered: AtomicU64,
}

fn ident(m: &std::fs::Metadata) -> (u64, u64) {
    (m.dev(), m.ino())
}

fn io_err(op: &str, e: io::Error) -> StoreError {
    StoreError::new(StoreErrorKind::Io, format!("{op}: {}", e.kind()))
}

/// The `syncfs` rounds shared by every store of a backend.
pub struct Rounds {
    hook: SyncfsHook,
    /// A directory on the file system, kept open for `syncfs`.
    anchor: File,
    st: Mutex<RoundState>,
    cv: Condvar,
}

#[derive(Default)]
struct RoundState {
    started: u64,
    finished: u64,
    running: bool,
    failed: Option<String>,
}

impl Rounds {
    pub fn new(hook: SyncfsHook, anchor: File) -> Self {
        Self {
            hook,
            anchor,
            st: Mutex::new(RoundState::default()),
            cv: Condvar::new(),
        }
    }

    /// Returns once a round that started after this call has finished: it covers every commit
    /// made before the call.
    fn wait_round(&self) -> Result<(), StoreError> {
        let mut g = self.st.lock().unwrap_or_else(|e| e.into_inner());
        let need = g.started + 1;
        loop {
            if g.finished >= need {
                return match g.failed.take() {
                    Some(m) => Err(StoreError::new(StoreErrorKind::Io, m)),
                    None => Ok(()),
                };
            }
            if g.running {
                g = self.cv.wait(g).unwrap_or_else(|e| e.into_inner());
                continue;
            }
            g.running = true;
            g.started += 1;
            let idx = g.started;
            drop(g);
            let r = (self.hook.0)(&self.anchor);
            g = self.st.lock().unwrap_or_else(|e| e.into_inner());
            g.running = false;
            g.finished = idx;
            g.failed = r.err().map(|e| format!("syncfs: {}", e.kind()));
            self.cv.notify_all();
        }
    }
}

struct Inner {
    file: Option<File>,
    ident: Option<(u64, u64)>,
    dir_synced: Option<(u64, u64)>,
    committed: u64,
    synced: u64,
    syncing: bool,
}

/// One store's WAL-sync stage.
pub struct WalStage {
    wal: PathBuf,
    db: PathBuf,
    dir: PathBuf,
    rounds: Option<Arc<Rounds>>,
    skip: bool,
    st: Mutex<Inner>,
    cv: Condvar,
    pub stats: StageStats,
}

impl WalStage {
    /// `rounds`: `Some` for `syncfs` mode.
    pub fn new(db: PathBuf, rounds: Option<Arc<Rounds>>) -> Self {
        let mut wal = db.clone().into_os_string();
        wal.push("-wal");
        let dir = db.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
        Self {
            wal: PathBuf::from(wal),
            db,
            dir,
            rounds,
            skip: false,
            st: Mutex::new(Inner {
                file: None,
                ident: None,
                dir_synced: None,
                committed: 0,
                synced: 0,
                syncing: false,
            }),
            cv: Condvar::new(),
            stats: StageStats::default(),
        }
    }

    /// The negative control: answer without syncing anything.
    pub fn skipping(mut self, skip: bool) -> Self {
        self.skip = skip;
        self
    }

    /// Called right after a foreground batch's `COMMIT` returned: the number a later sync must
    /// reach for the batch to be durable.
    pub fn commit_seq(&self) -> u64 {
        let mut g = self.st.lock().unwrap_or_else(|e| e.into_inner());
        g.committed += 1;
        g.committed
    }

    fn sync_dir(&self) -> Result<(), StoreError> {
        File::open(&self.dir)
            .and_then(|d| d.sync_all())
            .map_err(|e| io_err("fsync directory", e))?;
        self.stats.dir_syncs.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// Makes the WAL durable by `fdatasync`, applying rules 1 and 2.
    fn sync_files(&self, g: &mut Inner) -> Result<(), StoreError> {
        let path_ident = match std::fs::metadata(&self.wal) {
            Ok(m) => Some(ident(&m)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(io_err("stat -wal", e)),
        };
        let Some(path_ident) = path_ident else {
            // No WAL: every commit was checkpointed into the database file (the last connection
            // closed, or an external tool removed the file). Sync the database and the directory.
            g.file = None;
            g.ident = None;
            File::open(&self.db)
                .and_then(|f| f.sync_data())
                .map_err(|e| io_err("fsync database", e))?;
            self.stats.syncs.fetch_add(1, Ordering::Relaxed);
            return self.sync_dir();
        };
        // Rule 2: the descriptor must be the path's inode.
        let stale = match (&g.file, g.ident) {
            (Some(f), Some(id)) => id != path_ident || f.metadata().ok().map(|m| ident(&m)) != Some(path_ident),
            _ => true,
        };
        if stale {
            // Never `O_CREAT`: the file exists, SQLite made it.
            let f = File::open(&self.wal).map_err(|e| io_err("open -wal", e))?;
            let opened = f.metadata().map(|m| ident(&m)).map_err(|e| io_err("fstat -wal", e))?;
            if g.file.is_some() {
                self.stats.reopens.fetch_add(1, Ordering::Relaxed);
            }
            g.file = Some(f);
            g.ident = Some(opened);
        }
        let now_ident = g.ident.unwrap_or(path_ident);
        // Rule 1: a WAL inode the directory was not synced for.
        if g.dir_synced != Some(now_ident) {
            self.sync_dir()?;
            g.dir_synced = Some(now_ident);
        }
        if let Some(f) = &g.file {
            // std's `sync_data` is `fdatasync` on Linux and `F_FULLFSYNC` on macOS.
            f.sync_data().map_err(|e| io_err("fdatasync -wal", e))?;
        }
        self.stats.syncs.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

impl WalSync for WalStage {
    fn wait_durable(&self, seq: u64) -> Result<(), StoreError> {
        if self.skip {
            return Ok(());
        }
        let mut g = self.st.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if g.synced >= seq {
                return Ok(());
            }
            if g.syncing {
                g = self.cv.wait(g).unwrap_or_else(|e| e.into_inner());
                continue;
            }
            // This thread syncs for everything committed so far: a sync that starts after a
            // batch's commit covers it and every earlier frame of the WAL.
            g.syncing = true;
            let target = g.committed;
            let covered = target - g.synced;
            self.stats.max_covered.fetch_max(covered, Ordering::Relaxed);
            let r = match &self.rounds {
                Some(rounds) => {
                    // Rule 1 still holds for a WAL that is new to this stage; `syncfs` flushes the
                    // directory entry too, so only the round is needed.
                    drop(g);
                    let r = rounds.wait_round();
                    if r.is_ok() {
                        self.stats.syncs.fetch_add(1, Ordering::Relaxed);
                    }
                    g = self.st.lock().unwrap_or_else(|e| e.into_inner());
                    r
                }
                None => {
                    // The descriptor state lives in `Inner`; syncing under the lock keeps one
                    // sync per store at a time (waiters wait on the condvar, new commits only
                    // take the lock for `commit_seq`).
                    let mut inner = Inner {
                        file: g.file.take(),
                        ident: g.ident,
                        dir_synced: g.dir_synced,
                        committed: 0,
                        synced: 0,
                        syncing: false,
                    };
                    drop(g);
                    let r = self.sync_files(&mut inner);
                    g = self.st.lock().unwrap_or_else(|e| e.into_inner());
                    g.file = inner.file;
                    g.ident = inner.ident;
                    g.dir_synced = inner.dir_synced;
                    r
                }
            };
            g.syncing = false;
            if r.is_ok() {
                g.synced = g.synced.max(target);
            }
            self.cv.notify_all();
            r?;
        }
    }
}
