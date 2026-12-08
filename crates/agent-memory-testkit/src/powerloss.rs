//! The LazyFS power-loss harness (evaluation §5; ported from spike S-7's `powerloss` binary and
//! pointed at the real storage port, the writer lanes and the durable-commit designs).
//!
//! LazyFS is a FUSE file system that keeps every write in its own cache until the application
//! syncs; `lazyfs::clear-cache` drops whatever was not synced, which is what a power cut does to
//! the OS page cache. Each fault: a writer child process runs the lanes over a data root on the
//! mount, the parent lets it run for a random time, `SIGKILL`s it (the process dies as the machine
//! would), clears LazyFS's cache, reopens the store and verifies:
//!
//! - **no acknowledged write lost**: every id the child printed as acknowledged is present;
//! - **no partial operation**: the two memories each operation writes are both present or both absent;
//! - `integrity_check` and `foreign_key_check` are clean.
//!
//! **Mandatory negative controls** must lose acknowledged writes, or the harness is blind: design A
//! committing with `NORMAL` (`NormalControl`) and design B acknowledging without its sync
//! (`BNoSyncControl`). LazyFS models lost data, not lost metadata or torn sectors (the block-level
//! `dm-log-writes` test of evaluation §5 covers those on the reference runner).

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use agent_memory_core::model::enums::Kind;
use agent_memory_core::ports::SeqIds;
use agent_memory_core::runtime::commit_pool::CommitPool;
use agent_memory_core::runtime::lanes::{Lanes, Priority};
use agent_memory_core::storage::*;
use agent_memory_store_sqlite::{Design, SqliteBackend, SqliteConfig, SqliteStore, SyncMode, SyncfsHook};

use crate::conformance::mem;

/// The durable-commit design under test, or a negative control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// Design A: `FULL` commits on the commit pool.
    A,
    /// Design B, `files` mode: `NORMAL` commits and one `fdatasync` of each dirty `-wal`.
    BFiles,
    /// Design B, `syncfs` mode (needs the mount to be its own file system, as LazyFS's is).
    BSyncfs,
    /// Control: design A's path with `synchronous = NORMAL` and the acknowledgement released
    /// without a sync. Must lose acknowledged writes.
    NormalControl,
    /// Control: design B whose stage acknowledges without syncing. Must lose acknowledged writes.
    BNoSyncControl,
}

impl Variant {
    pub const ALL: [Variant; 5] = [
        Variant::A,
        Variant::BFiles,
        Variant::BSyncfs,
        Variant::NormalControl,
        Variant::BNoSyncControl,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Variant::A => "a",
            Variant::BFiles => "b-files",
            Variant::BSyncfs => "b-syncfs",
            Variant::NormalControl => "normal-control",
            Variant::BNoSyncControl => "b-nosync-control",
        }
    }

    pub fn parse(s: &str) -> Option<Variant> {
        Variant::ALL.into_iter().find(|v| v.name() == s)
    }

    /// A negative control: expected to lose acknowledged writes.
    pub fn is_control(self) -> bool {
        matches!(self, Variant::NormalControl | Variant::BNoSyncControl)
    }
}

/// What the writer does around the commits (the durability cases of evaluation §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    /// Plain group-commit load on an open store.
    Steady,
    /// WAL creation: a fresh store, killed soon after its first writes.
    WalCreation,
    /// The store is closed (checkpoint, handles dropped) and reopened under load.
    ReopenAfterEviction,
    /// `wal_checkpoint(TRUNCATE)` runs under load, writes follow it.
    CheckpointTruncate,
    /// `journal_size_limit` of 16 KiB with checkpoints: the WAL is truncated under load.
    JournalSizeLimit,
}

impl Case {
    pub const ALL: [Case; 5] = [
        Case::Steady,
        Case::WalCreation,
        Case::ReopenAfterEviction,
        Case::CheckpointTruncate,
        Case::JournalSizeLimit,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Case::Steady => "steady",
            Case::WalCreation => "wal-creation",
            Case::ReopenAfterEviction => "reopen-after-eviction",
            Case::CheckpointTruncate => "checkpoint-truncate",
            Case::JournalSizeLimit => "journal-size-limit",
        }
    }

    pub fn parse(s: &str) -> Option<Case> {
        Case::ALL.into_iter().find(|c| c.name() == s)
    }
}

/// A mounted LazyFS and its control FIFOs.
#[derive(Debug, Clone)]
pub struct LazyFs {
    pub mnt: PathBuf,
    pub fifo: PathBuf,
    pub done: PathBuf,
}

impl LazyFs {
    /// The mount `tools/lazyfs.sh start` makes under `$LAZYFS_DIR` (default
    /// `/home/user/bench-data/lazyfs`), if it is mounted now.
    pub fn from_env() -> Option<LazyFs> {
        let dir = PathBuf::from(std::env::var("LAZYFS_DIR").unwrap_or_else(|_| "/home/user/bench-data/lazyfs".into()));
        let fs = LazyFs {
            mnt: dir.join("mnt"),
            fifo: dir.join("faults.fifo"),
            done: dir.join("done.fifo"),
        };
        let mounts = std::fs::read_to_string("/proc/mounts").ok()?;
        let mounted = mounts
            .lines()
            .any(|l| l.split(' ').nth(1) == Some(fs.mnt.to_string_lossy().as_ref()));
        (mounted && fs.fifo.exists()).then_some(fs)
    }

    /// The lock file of this mount, next to it (not inside: the mount is LazyFS's). Two runs on one
    /// mount corrupt each other (`DatabaseCorrupt` on the seed), so a run holds an exclusive `flock`
    /// on it for its whole length.
    pub fn lock_path(&self) -> PathBuf {
        let mut name = self.mnt.file_name().map(|n| n.to_os_string()).unwrap_or_default();
        name.push(".lock");
        self.mnt.with_file_name(name)
    }

    /// Drops everything not yet synced (`lazyfs::clear-cache`) and waits for LazyFS to say so.
    pub fn clear_cache(&self) -> Result<Duration, String> {
        use std::os::unix::fs::OpenOptionsExt;
        let t = Instant::now();
        // The completed FIFO must have a reader when LazyFS writes to it: open it first.
        let mut d = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(0o4000) // O_NONBLOCK on Linux
            .open(&self.done)
            .map_err(|e| format!("done fifo: {e}"))?;
        {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .open(&self.fifo)
                .map_err(|e| format!("faults fifo: {e}"))?;
            f.write_all(b"lazyfs::clear-cache\n").map_err(|e| e.to_string())?;
        }
        let mut s = String::new();
        let mut buf = [0u8; 256];
        while !s.contains("finished::clear-cache") {
            match d.read(&mut buf) {
                Ok(n) if n > 0 => s.push_str(&String::from_utf8_lossy(&buf[..n])),
                _ => std::thread::sleep(Duration::from_millis(2)),
            }
            if t.elapsed() > Duration::from_secs(120) {
                return Err("no clear-cache completion from LazyFS".into());
            }
        }
        Ok(t.elapsed())
    }
}

const AGENT: &str = "agt_powerloss";

fn config(root: &Path, variant: Variant, case: Case, syncfs: Option<SyncfsHook>) -> SqliteConfig {
    let mut cfg = SqliteConfig::new(root);
    match variant {
        Variant::A => {}
        Variant::NormalControl => cfg.durability = agent_memory_store_sqlite::Durability::Normal,
        Variant::BFiles => cfg.design = Design::B(SyncMode::Files),
        Variant::BSyncfs => {
            cfg.design = Design::B(SyncMode::Syncfs);
            cfg.syncfs = syncfs;
        }
        Variant::BNoSyncControl => {
            cfg.design = Design::B(SyncMode::Files);
            cfg.skip_wal_sync = true;
        }
    }
    if case == Case::JournalSizeLimit {
        cfg.journal_size_limit = 16 * 1024;
    }
    cfg
}

fn text(id: u64, half: char) -> String {
    format!("powerloss op {id}{half} the quick brown fox jumps over the lazy dog")
}

fn hash(id: u64, half: char) -> u64 {
    agent_memory_core::text::text_hash(&text(id, half))
}

/// The child's arguments (`powerloss-child` of the bench binary).
#[derive(Debug, Clone)]
pub struct ChildArgs {
    pub root: PathBuf,
    pub variant: Variant,
    pub case: Case,
    pub first_id: u64,
    pub threads: usize,
}

impl ChildArgs {
    pub fn to_args(&self) -> Vec<String> {
        vec![
            "powerloss-child".into(),
            self.root.display().to_string(),
            self.variant.name().into(),
            self.case.name().into(),
            self.first_id.to_string(),
            self.threads.to_string(),
        ]
    }

    pub fn parse(a: &[String]) -> Option<ChildArgs> {
        Some(ChildArgs {
            root: PathBuf::from(a.first()?),
            variant: Variant::parse(a.get(1)?)?,
            case: Case::parse(a.get(2)?)?,
            first_id: a.get(3)?.parse().ok()?,
            threads: a.get(4)?.parse().ok()?,
        })
    }
}

fn open_store(backend: &SqliteBackend, cfg: &Arc<SqliteConfig>, root: &Path) -> Result<Arc<SqliteStore>, String> {
    let rec = backend
        .registry()
        .store_by_agent(&AGENT.to_string())
        .map_err(|e| e.to_string())?
        .ok_or("no store")?;
    let dir = std::fs::read_dir(root.join("agents"))
        .map_err(|e| e.to_string())?
        .flatten()
        .next()
        .ok_or("no store directory")?
        .path();
    SqliteStore::open(cfg.clone(), dir.join("memory.db"), rec.id, AGENT.into(), 0)
        .map(Arc::new)
        .map_err(|e| e.to_string())
}

/// The writer child: group-commit load through the lanes; prints `ready`, then `ack <id>` after
/// each operation's batch is durable (as the design defines it). Runs until killed.
pub fn child_main(args: &ChildArgs, syncfs: Option<SyncfsHook>) -> Result<(), String> {
    let cfg = config(&args.root, args.variant, args.case, syncfs);
    let backend = Arc::new(SqliteBackend::open(cfg.clone()).map_err(|e| e.to_string())?);
    if backend
        .registry()
        .store_by_agent(&AGENT.to_string())
        .map_err(|e| e.to_string())?
        .is_none()
    {
        backend
            .create(&NewStore {
                store_id: "st-powerloss".into(),
                agent: AGENT.into(),
                display_name: "powerloss".into(),
                settings: vec![],
                created_at: 0,
            })
            .map_err(|e| e.to_string())?;
    }
    let cfg = Arc::new(cfg);
    let store: Arc<RwLock<Arc<SqliteStore>>> = Arc::new(RwLock::new(open_store(&backend, &cfg, &args.root)?));
    let lanes = Arc::new(Lanes::new(4096, 64, Arc::new(CommitPool::new(16))));
    let next = Arc::new(AtomicU64::new(args.first_id));
    let out = Arc::new(std::sync::Mutex::new(std::io::stdout()));
    {
        let mut o = out.lock().map_err(|_| "stdout lock")?;
        writeln!(o, "ready").map_err(|e| e.to_string())?;
        o.flush().map_err(|e| e.to_string())?;
    }
    let mut handles = Vec::new();
    for t in 0..args.threads.max(1) {
        let (store, lanes, next, out) = (store.clone(), lanes.clone(), next.clone(), out.clone());
        handles.push(std::thread::spawn(move || {
            let ids = SeqIds::new(args_seed(t));
            loop {
                let id = next.fetch_add(1, Ordering::SeqCst);
                // The read guard is held across the submit: the eviction below waits for in-flight
                // writes, as the store manager never evicts a store with a batch in flight.
                let guard = store.read().unwrap_or_else(|e| e.into_inner());
                let s: Arc<dyn Store> = guard.clone();
                let (ta, tb) = (text(id, 'a'), text(id, 'b'));
                let (ma, mb) = (mem(&ids, &ta, Kind::Fact, 0), mem(&ids, &tb, Kind::Fact, 0));
                let r = lanes.submit(&AGENT.to_string(), s, Priority::Ack, move |txn| {
                    txn.insert_memories(&[ma, mb])?;
                    Ok(())
                });
                drop(guard);
                match r {
                    Ok(_) => {
                        if let Ok(mut o) = out.lock() {
                            let _ = writeln!(o, "ack {id}");
                            let _ = o.flush();
                        }
                    }
                    Err(e) => {
                        let _ = writeln!(std::io::stderr(), "write failed: {e}");
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            }
        }));
    }
    // Side actions of the cases.
    let tick = Duration::from_millis(80);
    loop {
        std::thread::sleep(tick);
        match args.case {
            Case::CheckpointTruncate | Case::JournalSizeLimit => {
                let s = store.read().unwrap_or_else(|e| e.into_inner()).clone();
                let _ = s.close(); // wal_checkpoint(TRUNCATE) between batches
            }
            Case::ReopenAfterEviction => {
                // Wait for in-flight writes, close (checkpoint) and drop every handle, reopen.
                let mut g = store.write().unwrap_or_else(|e| e.into_inner());
                let _ = g.close();
                *g = open_store(&backend, &cfg, &args.root)?;
            }
            _ => {}
        }
        if handles.iter().any(|h| h.is_finished()) {
            return Err("a writer thread ended".into());
        }
    }
}

fn args_seed(t: usize) -> u64 {
    // Distinct memory uuids per thread and per process.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    nanos ^ ((t as u64 + 1) << 56) ^ u64::from(std::process::id())
}

/// What a run found.
#[derive(Debug, Default, Clone)]
pub struct Report {
    pub variant: String,
    pub case: String,
    pub faults: u32,
    pub acked: u64,
    /// Acknowledged operations that are not in the reopened store.
    pub lost: u64,
    /// Faults that lost at least one acknowledged operation.
    pub faults_with_loss: u32,
    /// Operations with one of their two memories (a torn operation).
    pub partial: u64,
    pub integrity_failures: u32,
    pub failures: Vec<String>,
}

impl Report {
    pub fn line(&self) -> String {
        format!(
            "variant={} case={} faults={} acked={} lost={} faults_with_loss={} partial={} integrity_failures={}",
            self.variant, self.case, self.faults, self.acked, self.lost, self.faults_with_loss, self.partial, self.integrity_failures
        )
    }

    /// The design passes: nothing lost, nothing torn, every integrity check clean.
    pub fn clean(&self) -> bool {
        self.lost == 0 && self.partial == 0 && self.integrity_failures == 0 && self.failures.is_empty()
    }
}

/// Options of a run.
#[derive(Debug, Clone)]
pub struct Run {
    /// The bench binary (or another executable that calls [`child_main`] for `powerloss-child`).
    pub exe: PathBuf,
    pub variant: Variant,
    pub case: Case,
    pub faults: u32,
    pub threads: usize,
    /// The shortest and longest time a child runs before the fault, in milliseconds.
    pub run_ms: (u64, u64),
    pub seed: u64,
}

fn next_rand(s: &mut u64) -> u64 {
    // xorshift64*
    *s ^= *s >> 12;
    *s ^= *s << 25;
    *s ^= *s >> 27;
    s.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

/// Runs `faults` power losses of one variant and case on `fs` and verifies after each.
pub fn run(fs: &LazyFs, r: &Run, syncfs: Option<SyncfsHook>) -> Result<Report, String> {
    let tag = format!("{}-{}-{}", r.variant.name(), r.case.name(), std::process::id());
    // `syncfs` mode needs the data root to be the root of its own file system: the mount itself.
    let own_fs = r.variant == Variant::BSyncfs;
    let base = if own_fs { fs.mnt.clone() } else { fs.mnt.join(format!("pl-{tag}")) };
    clean_dir(&base, own_fs);
    let mut rep = Report {
        variant: r.variant.name().into(),
        case: r.case.name().into(),
        ..Default::default()
    };
    let mut rng = r.seed | 1;
    // Acknowledged ids per store root: the whole history, so an old write lost later is caught.
    let mut acked: Vec<u64> = Vec::new();
    let mut first_id = 1u64;
    let mut root = if own_fs { base.clone() } else { base.join("r0") };
    for i in 0..r.faults {
        if r.case == Case::WalCreation {
            // A fresh store each time: the first write after open creates the WAL.
            if own_fs {
                clean_dir(&base, true);
            } else {
                root = base.join(format!("r{i}"));
            }
            acked.clear();
            first_id = 1;
        }
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let child_args = ChildArgs {
            root: root.clone(),
            variant: r.variant,
            case: r.case,
            first_id,
            threads: r.threads,
        };
        let mut child = Command::new(&r.exe)
            .args(child_args.to_args())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("spawn {}: {e}", r.exe.display()))?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        // Wait for ready, then run for a random time.
        let started = Instant::now();
        loop {
            match rx.recv_timeout(Duration::from_secs(60)) {
                Ok(l) if l == "ready" => break,
                Ok(_) => {}
                Err(_) => {
                    let _ = child.kill();
                    return Err(format!("the writer child did not start (fault {i}, {:?})", started.elapsed()));
                }
            }
        }
        let span = r.run_ms.1.saturating_sub(r.run_ms.0).max(1);
        let run_for = Duration::from_millis(r.run_ms.0 + next_rand(&mut rng) % span);
        let t0 = Instant::now();
        let mut this_iter: Vec<u64> = Vec::new();
        while t0.elapsed() < run_for {
            if let Ok(l) = rx.recv_timeout(Duration::from_millis(5)) {
                if let Some(id) = l.strip_prefix("ack ").and_then(|v| v.parse::<u64>().ok()) {
                    this_iter.push(id);
                }
            }
        }
        // The power cut: the process dies, then the cache of unsynced data goes.
        let _ = child.kill();
        let _ = child.wait();
        let _ = reader.join();
        while let Ok(l) = rx.try_recv() {
            if let Some(id) = l.strip_prefix("ack ").and_then(|v| v.parse::<u64>().ok()) {
                this_iter.push(id);
            }
        }
        fs.clear_cache()?;
        rep.faults += 1;
        rep.acked += this_iter.len() as u64;
        let top = this_iter.iter().copied().max().unwrap_or(first_id);
        acked.extend(this_iter);
        // Verify in this process on the same files.
        let before = rep.lost;
        verify(&root, r, &acked, top, first_id, &mut rep, syncfs.clone())?;
        if rep.lost > before {
            rep.faults_with_loss += 1;
        }
        first_id = top + 1_000;
    }
    clean_dir(&base, own_fs);
    Ok(rep)
}

/// Removes a run's files; with `contents_only` the directory itself (a mount point) stays.
fn clean_dir(dir: &Path, contents_only: bool) {
    if contents_only {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                let _ = if p.is_dir() {
                    std::fs::remove_dir_all(&p)
                } else {
                    std::fs::remove_file(&p)
                };
            }
        }
    } else {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Reopens the data root and checks the acknowledged ids, atomicity and integrity (the LazyFS
/// suite's verifier, which the block-level test runs on every replayed disk).
pub fn verify(
    root: &Path,
    r: &Run,
    acked: &[u64],
    top: u64,
    first_id: u64,
    rep: &mut Report,
    syncfs: Option<SyncfsHook>,
) -> Result<(), String> {
    let cfg = Arc::new(config(root, Variant::A, Case::Steady, syncfs));
    let backend = match SqliteBackend::open((*cfg).clone()) {
        Ok(b) => b,
        Err(e) => {
            rep.integrity_failures += 1;
            rep.failures.push(format!("reopen of the data root failed: {e}"));
            return Ok(());
        }
    };
    let Some(_rec) = backend.registry().store_by_agent(&AGENT.to_string()).map_err(|e| e.to_string())? else {
        // The store's registration itself was lost with the cache: nothing acknowledged could
        // have depended on it only if nothing was acknowledged.
        if !acked.is_empty() {
            rep.lost += acked.len() as u64;
            rep.failures.push("the store registration is gone".into());
        }
        return Ok(());
    };
    let store = match open_store(&backend, &cfg, root) {
        Ok(s) => s,
        Err(e) => {
            rep.integrity_failures += 1;
            rep.failures.push(format!("reopen of the store failed: {e}"));
            return Ok(());
        }
    };
    let problems = store.integrity().map_err(|e| e.to_string())?;
    if !problems.is_empty() {
        rep.integrity_failures += 1;
        rep.failures
            .push(format!("{} {}: {}", r.variant.name(), r.case.name(), problems.join("; ")));
    }
    let txn = store.read().map_err(|e| e.to_string())?;
    let present = |id: u64, half: char| -> Result<bool, String> {
        txn.by_text_hash(hash(id, half)).map(|v| !v.is_empty()).map_err(|e| e.to_string())
    };
    for id in acked {
        if !(present(*id, 'a')? && present(*id, 'b')?) {
            rep.lost += 1;
        }
    }
    // Atomicity of the operations that were in flight: both memories or neither.
    for id in first_id..=top + 200 {
        if present(id, 'a')? != present(id, 'b')? {
            rep.partial += 1;
        }
    }
    Ok(())
}

/// A control must lose acknowledged writes: a run where it loses nothing means the harness is blind.
pub fn control_lost_data(rep: &Report) -> bool {
    rep.lost > 0
}
