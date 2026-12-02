//! Shared code for spike S-7 (fleet, durability and Postgres): the design store schema and
//! pragmas, the `remember` write path, a seeded memory-like text generator, timing statistics,
//! the load gate and process probes (RSS, file descriptors).
//!
//! Everything is synchronous, like the storage port: one writer connection per store, owned by
//! its writer lane; readers are separate read-only connections.

use rusqlite::{Connection, OpenFlags, params};
use std::time::{Duration, Instant};

pub type R<T> = Result<T, String>;
pub fn e<E: std::fmt::Display>(x: E) -> String {
    x.to_string()
}

pub const STORE_DDL: &str = include_str!("../sql/store_v1.sql");
pub const STORE_FTS_TRIGGERS: &str = include_str!("../sql/store_v1_fts_triggers.sql");
/// Spike-only table for the power-loss test: one row per group-commit transaction.
pub const BATCH_DDL: &str = "CREATE TABLE IF NOT EXISTS spike_batches (batch INTEGER PRIMARY KEY, first_rid INTEGER NOT NULL, n INTEGER NOT NULL, failed INTEGER NOT NULL) STRICT;";

pub const APPLICATION_ID: i64 = 0x414d454d;

// ---------------------------------------------------------------------------------------------
// Pragmas and opening (storage §7.1, §7.2)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub enum Sync {
    Full,
    Normal,
    Off,
}

impl Sync {
    pub fn sql(self) -> &'static str {
        match self {
            Sync::Full => "FULL",
            Sync::Normal => "NORMAL",
            Sync::Off => "OFF",
        }
    }
    pub fn parse(s: &str) -> Sync {
        match s.to_ascii_lowercase().as_str() {
            "full" => Sync::Full,
            "normal" => Sync::Normal,
            "off" => Sync::Off,
            x => panic!("bad sync {x}"),
        }
    }
}

/// The per-file pragmas of storage §7.1 for the writer connection. `cache_kib` and `mmap` come
/// from the store manager (§7.2).
pub fn writer_pragmas(c: &Connection, sync: Sync, cache_kib: i64, mmap: i64) -> R<()> {
    c.execute_batch(&format!(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = {};
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA trusted_schema = OFF;
         PRAGMA temp_store = MEMORY;
         PRAGMA wal_autocheckpoint = 1000;
         PRAGMA journal_size_limit = 67108864;
         PRAGMA cache_size = -{cache_kib};
         PRAGMA mmap_size = {mmap};",
        sync.sql()
    ))
    .map_err(e)
}

pub fn reader_pragmas(c: &Connection, cache_kib: i64, mmap: i64) -> R<()> {
    c.execute_batch(&format!(
        "PRAGMA query_only = 1;
         PRAGMA busy_timeout = 5000;
         PRAGMA trusted_schema = OFF;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -{cache_kib};
         PRAGMA mmap_size = {mmap};"
    ))
    .map_err(e)
}

/// Opens the writer connection and runs the schema check of storage §7.2 / §13 (application id,
/// user_version, store_meta.agent_id).
pub fn open_writer(path: &str, sync: Sync, cache_kib: i64, mmap: i64, expect_agent: Option<&str>) -> R<Connection> {
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(e)?;
    c.set_prepared_statement_cache_capacity(64);
    writer_pragmas(&c, sync, cache_kib, mmap)?;
    schema_check(&c, expect_agent)?;
    Ok(c)
}

pub fn open_reader(path: &str, cache_kib: i64, mmap: i64) -> R<Connection> {
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(e)?;
    c.set_prepared_statement_cache_capacity(64);
    reader_pragmas(&c, cache_kib, mmap)?;
    Ok(c)
}

pub fn schema_check(c: &Connection, expect_agent: Option<&str>) -> R<i64> {
    let app: i64 = c.query_row("PRAGMA application_id", [], |r| r.get(0)).map_err(e)?;
    if app != APPLICATION_ID {
        return Err(format!("application_id {app:#x}"));
    }
    let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(e)?;
    if let Some(a) = expect_agent {
        let got: String = c.query_row("SELECT value FROM store_meta WHERE key = 'agent_id'", [], |r| r.get(0)).map_err(e)?;
        if got != a {
            return Err(format!("agent_id mismatch: {got} != {a}"));
        }
    }
    Ok(v)
}

/// Creates a store file with the design DDL (storage §7.4), store_meta, the self node and the
/// built-in predicates.
pub fn create_store(path: &str, agent_id: &str, sync: Sync, extra_ddl: &[&str]) -> R<Connection> {
    let c = Connection::open(path).map_err(e)?;
    c.set_prepared_statement_cache_capacity(64);
    c.execute_batch(&format!("PRAGMA application_id = {APPLICATION_ID}; PRAGMA journal_mode = WAL;")).map_err(e)?;
    writer_pragmas(&c, sync, 8192, 0)?;
    c.execute_batch("BEGIN").map_err(e)?;
    c.execute_batch(STORE_DDL).map_err(e)?;
    c.execute_batch(STORE_FTS_TRIGGERS).map_err(e)?;
    for d in extra_ddl {
        c.execute_batch(d).map_err(e)?;
    }
    let now = 1_764_000_000_000i64;
    for (k, v) in [
        ("schema_version", "1".to_string()),
        ("store_id", uuid_like(fnv(agent_id.as_bytes()), 1)),
        ("agent_id", agent_id.to_string()),
        ("engine_version", "agent-memory/0.0.0-spike".to_string()),
        ("active_space", "1".to_string()),
        ("created_at", now.to_string()),
    ] {
        c.execute("INSERT INTO store_meta (key, value) VALUES (?1, ?2)", params![k, v]).map_err(e)?;
    }
    c.execute(
        "INSERT INTO nodes (rid, id, ref, name, name_key, kind, is_self, trust, created_at, updated_at) VALUES (1, ?1, 'n-self', ?2, ?3, 'agent', 1, 1, ?4, ?4)",
        params![uuid_like(fnv(agent_id.as_bytes()), 2), agent_id, agent_id.to_lowercase(), now],
    )
    .map_err(e)?;
    for p in PREDICATES {
        c.execute(
            "INSERT INTO predicates (name, family, cardinality, builtin, description) VALUES (?1, 'work', 'many', 1, 'built-in')",
            params![p],
        )
        .map_err(e)?;
    }
    c.execute(
        "INSERT INTO embedding_spaces (id, name, model, weights_hash, dims, pooling, max_tokens, state, created_at) VALUES (1, 'fake/384', 'fake', 'h', 384, 'cls', 512, 'active', ?1)",
        params![now],
    )
    .map_err(e)?;
    c.execute_batch("COMMIT; PRAGMA user_version = 1;").map_err(e)?;
    Ok(c)
}

pub const PREDICATES: &[&str] = &[
    "IS_A", "CONTAINS", "DEPENDS_ON", "REQUIRES_RUNTIME", "USES_PROTOCOL", "MERGED_INTO",
    "RENAMED_TO", "MEMBER_OF", "LEADS", "REPORTS_TO", "COLLABORATES_WITH", "WORKS_ON", "OWNS",
    "REVIEWS", "DECIDED", "DESCRIBES", "PREFERS", "HAS_ROLE", "STATUS", "VERSION",
    "USES_ALGORITHM", "LOCATED_IN", "SPLIT_INTO", "DEPENDED_ON_BY",
];

// ---------------------------------------------------------------------------------------------
// The `remember` write path (ingestion §3.1): one operation inside the lane's transaction
// ---------------------------------------------------------------------------------------------

pub struct RememberOp {
    pub rid: i64,
    pub text: String,
    pub detail: Option<String>,
    pub session: String,
    pub caller: String,
    pub idem: String,
    pub now: i64,
    /// Makes the operation fail on a CHECK constraint after some rows were written, to exercise
    /// the savepoint rollback of one operation inside a batch.
    pub poison: bool,
}

/// Runs one acknowledgement's statements: memories (+ memory_fts by trigger), memory_details
/// (+ detail_fts), a request signal, the session upsert, the encode job, the received event and
/// the ops_log row. The caller wraps it in a SAVEPOINT.
pub fn remember(c: &Connection, op: &RememberOp) -> R<()> {
    let sess_rid: i64 = c
        .prepare_cached("INSERT INTO sessions (id, started_at, last_seen_at) VALUES (?1, ?2, ?2) ON CONFLICT(id) DO UPDATE SET last_seen_at = excluded.last_seen_at RETURNING rid")
        .map_err(e)?
        .query_row(params![op.session, op.now], |r| r.get(0))
        .map_err(e)?;
    let id = uuid_like(op.rid as u64, op.now as u64);
    let refs = format!("m-{}", &id[id.len() - 10..]);
    c.prepare_cached(
        "INSERT INTO memories (rid, id, ref, authority, kind, origin, trust, status, stage, tier, text, text_hash, search_extra, valid_from, recorded_at, session_rid, created_by, salience)
         VALUES (?1, ?2, ?3, 3, 2, 1, 3, 2, 0, 0, ?4, ?5, ?6, ?7, ?7, ?8, ?9, 0.4)",
    )
    .map_err(e)?
    .execute(params![op.rid, id, refs, op.text, fnv(op.text.as_bytes()) as i64 >> 1, "", op.now, sess_rid, op.caller])
    .map_err(e)?;
    if let Some(d) = &op.detail {
        c.prepare_cached("INSERT INTO memory_details (memory_rid, detail) VALUES (?1, ?2)").map_err(e)?.execute(params![op.rid, d]).map_err(e)?;
    }
    c.prepare_cached("INSERT INTO signals (memory_rid, channel, value, source_kind, source_trust, at) VALUES (?1, 5, 0.5, 'agent', 3, ?2)")
        .map_err(e)?
        .execute(params![op.rid, op.now])
        .map_err(e)?;
    c.prepare_cached(
        "INSERT INTO pipeline_jobs (kind, target, priority, state, next_attempt_at, created_at) VALUES (1, ?1, 100, 0, ?2, ?2)
         ON CONFLICT (kind, target) WHERE state = 0 DO UPDATE SET priority = max(priority, excluded.priority)",
    )
    .map_err(e)?
    .execute(params![format!("m:{}", op.rid), op.now])
    .map_err(e)?;
    c.prepare_cached("INSERT INTO memory_events (at, kind, subject, session_id, data) VALUES (?1, 1, ?2, ?3, '{\"stage\":\"received\"}')")
        .map_err(e)?
        .execute(params![op.now, format!("m:{id}"), op.session])
        .map_err(e)?;
    c.prepare_cached("INSERT INTO ops_log (at, op, caller, session_id, affected, idempotency_key, result, response) VALUES (?1, 'remember', ?2, ?3, ?4, ?5, 'ok', ?6)")
        .map_err(e)?
        .execute(params![op.now, op.caller, op.session, format!("[\"{id}\"]"), op.idem, format!("{{\"ref\":\"{refs}\",\"stage\":\"received\"}}")])
        .map_err(e)?;
    if op.poison {
        // Violates CHECK (salience BETWEEN 0 AND 1): the operation must roll back alone.
        c.prepare_cached("UPDATE memories SET salience = 2.0 WHERE rid = ?1").map_err(e)?.execute(params![op.rid]).map_err(e)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Synthetic memory-like text (evaluation §5: gist median about 90 bytes)
// ---------------------------------------------------------------------------------------------

pub const VOCAB: usize = 30_000;

const CONS: &[u8] = b"bdfgklmnprtvz";
const VOWS: &[u8] = b"aeiou";

/// Deterministic pronounceable pseudo-word for vocabulary rank `i` (rank 0 is the most frequent).
pub fn word(i: usize) -> String {
    let mut s = Vec::new();
    let mut rest = i;
    let syl = CONS.len() * VOWS.len();
    loop {
        let x = rest % syl;
        s.push(CONS[x / VOWS.len()]);
        s.push(VOWS[x % VOWS.len()]);
        rest /= syl;
        if rest == 0 {
            break;
        }
    }
    s.push(CONS[i % CONS.len()]);
    String::from_utf8(s).unwrap()
}

/// English glue words keep the texts' rhythm close to real gists ("CI failed on PR 41: ...").
const GLUE: &[&str] = &["the", "a", "to", "of", "and", "in", "on", "for", "is", "was", "with", "after", "before", "not", "it", "we"];

pub struct TextGen {
    zipf: Zipf,
}

impl Default for TextGen {
    fn default() -> Self {
        Self::new()
    }
}

impl TextGen {
    pub fn new() -> Self {
        TextGen { zipf: Zipf::new(VOCAB, 1.07) }
    }
    pub fn term(&self, r: &mut Rng) -> String {
        word(self.zipf.sample(r))
    }
    /// A gist: lognormal word count (median 19 words, about 90 bytes), Zipf vocabulary.
    pub fn gist(&self, r: &mut Rng) -> String {
        let n = ((19.0f64.ln() + 0.45 * r.gauss() as f64).exp().round() as usize).clamp(3, 250);
        let mut s = String::with_capacity(n * 7);
        for i in 0..n {
            if i > 0 {
                s.push(' ');
            }
            if r.chance(0.3) {
                s.push_str(GLUE[r.below(GLUE.len() as u64) as usize]);
            } else {
                s.push_str(&word(self.zipf.sample(r)));
            }
        }
        s
    }
    pub fn detail(&self, r: &mut Rng) -> String {
        let mut s = String::new();
        for _ in 0..(3 + r.below(8)) {
            s.push_str(&self.gist(r));
            s.push_str(". ");
        }
        s
    }
}

// ---------------------------------------------------------------------------------------------
// Ids
// ---------------------------------------------------------------------------------------------

pub fn fnv(b: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for x in b {
        h ^= *x as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub fn uuid_like(a: u64, b: u64) -> String {
    let mut r = Rng::new(a ^ b.rotate_left(17));
    let x = r.next_u64();
    let y = r.next_u64();
    format!("{:08x}-{:04x}-7{:03x}-{:04x}-{:012x}", (x >> 32) as u32, (x >> 16) as u16, (x & 0xfff) as u16, (y >> 48) as u16, y & 0xffff_ffff_ffff)
}

pub fn agent_id(i: usize) -> String {
    format!("agt_{:026}", i)
}

pub fn agent_dir(i: usize) -> String {
    let id = agent_id(i);
    format!("agent{i:04}--{:012x}", fnv(id.as_bytes()) & 0xffff_ffff_ffff)
}

// ---------------------------------------------------------------------------------------------
// Random numbers, Zipf
// ---------------------------------------------------------------------------------------------

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n.max(1)
    }
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
    pub fn gauss(&mut self) -> f32 {
        let u1 = self.unit().max(1e-12);
        let u2 = self.unit();
        ((-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()) as f32
    }
    /// Exponential inter-arrival time with the given rate per second.
    pub fn exp_secs(&mut self, rate: f64) -> f64 {
        -(1.0 - self.unit()).max(1e-12).ln() / rate
    }
}

pub struct Zipf {
    cdf: Vec<f64>,
}

impl Zipf {
    pub fn new(n: usize, s: f64) -> Self {
        let mut cdf = Vec::with_capacity(n);
        let mut acc = 0.0;
        for k in 1..=n {
            acc += 1.0 / (k as f64).powf(s);
            cdf.push(acc);
        }
        for c in cdf.iter_mut() {
            *c /= acc;
        }
        Zipf { cdf }
    }
    pub fn sample(&self, r: &mut Rng) -> usize {
        let u = r.unit();
        self.cdf.partition_point(|&c| c < u).min(self.cdf.len() - 1)
    }
}

// ---------------------------------------------------------------------------------------------
// Statistics, load gate, process probes
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub n: usize,
    pub p50_us: f64,
    pub p95_us: f64,
    pub p99_us: f64,
    pub mean_us: f64,
    pub max_us: f64,
}

pub fn stats(samples: &mut [Duration]) -> Stats {
    if samples.is_empty() {
        return Stats::default();
    }
    samples.sort();
    let us = |d: Duration| d.as_secs_f64() * 1e6;
    let pct = |p: f64| {
        let idx = ((samples.len() as f64 - 1.0) * p).round() as usize;
        us(samples[idx])
    };
    let mean = samples.iter().map(|d| us(*d)).sum::<f64>() / samples.len() as f64;
    Stats { n: samples.len(), p50_us: pct(0.50), p95_us: pct(0.95), p99_us: pct(0.99), mean_us: mean, max_us: us(*samples.last().unwrap()) }
}

impl Stats {
    pub fn ms(&self) -> String {
        format!("p50 {:.3} ms, p95 {:.3} ms, p99 {:.3} ms, max {:.3} ms (n={})", self.p50_us / 1e3, self.p95_us / 1e3, self.p99_us / 1e3, self.max_us / 1e3, self.n)
    }
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({"n": self.n, "p50_ms": self.p50_us / 1e3, "p95_ms": self.p95_us / 1e3,
            "p99_ms": self.p99_us / 1e3, "mean_ms": self.mean_us / 1e3, "max_ms": self.max_us / 1e3})
    }
}

pub fn loadavg() -> (f64, f64, f64) {
    let s = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let mut it = s.split_whitespace().map(|x| x.parse::<f64>().unwrap_or(99.0));
    (it.next().unwrap_or(99.0), it.next().unwrap_or(99.0), it.next().unwrap_or(99.0))
}

/// Waits until the 1-minute load average is below `max` (checked every 10 s) and returns it.
pub fn wait_for_quiet(max: f64, what: &str) -> f64 {
    let start = Instant::now();
    if std::env::var("SPIKE_NO_LOAD_WAIT").is_ok() {
        return loadavg().0;
    }
    loop {
        let (l1, _, _) = loadavg();
        if l1 < max {
            eprintln!("[load] 1-min load {l1:.2} < {max}: measuring {what}");
            return l1;
        }
        // SPIKE_DEADLINE (unix seconds): past it, measure at once; the recorded load flags it.
        let deadline: u64 = std::env::var("SPIKE_DEADLINE").ok().and_then(|v| v.parse().ok()).unwrap_or(u64::MAX);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        if start.elapsed() > Duration::from_secs(3600) || now > deadline {
            eprintln!("[load] still {l1:.2}; time box reached, measuring {what} anyway (flagged by the recorded load)");
            return l1;
        }
        eprintln!("[load] 1-min load {l1:.2} >= {max}; waiting before {what}");
        std::thread::sleep(Duration::from_secs(10));
    }
}

fn status_kib(key: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with(key))
        .and_then(|l| l.split_whitespace().nth(1).map(|x| x.parse().unwrap_or(0)))
        .unwrap_or(0)
}

pub fn rss_kib() -> u64 {
    status_kib("VmRSS:")
}
pub fn rss_anon_kib() -> u64 {
    status_kib("RssAnon:")
}
pub fn rss_file_kib() -> u64 {
    status_kib("RssFile:")
}
pub fn rss_shmem_kib() -> u64 {
    status_kib("RssShmem:")
}

pub fn open_fds() -> usize {
    std::fs::read_dir("/proc/self/fd").map(|d| d.count()).unwrap_or(0)
}

pub fn file_size(path: &str) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

pub fn remove_db(path: &str) {
    for suf in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(format!("{path}{suf}"));
    }
}

/// Drops a file's clean pages from the OS page cache (POSIX_FADV_DONTNEED): a "cold" open
/// without needing root to drop all caches.
pub fn evict_file(path: &str) {
    use std::os::fd::AsRawFd;
    if let Ok(f) = std::fs::File::open(path) {
        unsafe {
            libc::fdatasync(f.as_raw_fd());
            libc::posix_fadvise(f.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED);
        }
    }
}

pub fn evict_db(path: &str) {
    for suf in ["", "-wal", "-shm"] {
        evict_file(&format!("{path}{suf}"));
    }
}

/// Fraction of a file's pages resident in the page cache (mincore).
pub fn resident_fraction(path: &str) -> f64 {
    use std::os::fd::AsRawFd;
    let Ok(f) = std::fs::File::open(path) else { return 0.0 };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0) as usize;
    if len == 0 {
        return 0.0;
    }
    unsafe {
        let p = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, f.as_raw_fd(), 0);
        if p == libc::MAP_FAILED {
            return -1.0;
        }
        let pages = len.div_ceil(4096);
        let mut v = vec![0u8; pages];
        let rc = libc::mincore(p, len, v.as_mut_ptr());
        libc::munmap(p, len);
        if rc != 0 {
            return -1.0;
        }
        v.iter().filter(|x| **x & 1 == 1).count() as f64 / pages as f64
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64
}

pub fn env_info() -> serde_json::Value {
    let cpu = std::fs::read_to_string("/proc/cpuinfo")
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with("model name"))
        .map(|l| l.split(':').nth(1).unwrap_or("").trim().to_string())
        .unwrap_or_default();
    let sqlite = rusqlite::version();
    serde_json::json!({"cpu": cpu, "nproc": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
        "sqlite": sqlite, "rusqlite": "0.43.0", "loadavg": format!("{:?}", loadavg())})
}

pub fn arg<T: std::str::FromStr>(args: &[String], name: &str, default: T) -> T {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(default)
}

pub fn flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}
