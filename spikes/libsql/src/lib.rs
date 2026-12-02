//! Shared code for spike S-8 (libSQL vs SQLite): an engine shim over a rusqlite-compatible crate,
//! the S-3 deterministic generator, timing statistics and environment checks.
//!
//! The crate is compiled once per engine (cargo feature `sqlite` or `libsql`): `rusqlite` 0.43.0
//! (bundled SQLite 3.54.1) and `libsql-rusqlite` 0.10.0 (libsql-ffi 0.10.0, SQLite 3.47.0 + libSQL
//! 0.2.3) both export the C `sqlite3_*` symbols and cannot be linked into one binary. The harness code
//! is identical for both: `sq` is whichever crate the build selected. Everything is synchronous, like
//! the storage port (no tokio).

#[cfg(all(feature = "sqlite", feature = "libsql"))]
compile_error!("enable exactly one of the features `sqlite` and `libsql`");
#[cfg(not(any(feature = "sqlite", feature = "libsql")))]
compile_error!("enable one of the features `sqlite` or `libsql`");

#[cfg(feature = "sqlite")]
pub use rusqlite as sq;
#[cfg(feature = "libsql")]
pub use libsql_rusqlite as sq;

#[cfg(feature = "sqlite")]
pub const ENGINE: &str = "sqlite";
#[cfg(feature = "libsql")]
pub const ENGINE: &str = "libsql";

use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------------------------
// Values and the engine trait
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum V {
    Null,
    I(i64),
    F(f64),
    T(String),
    B(Vec<u8>),
}

impl V {
    pub fn i(&self) -> i64 {
        match self {
            V::I(i) => *i,
            V::F(f) => *f as i64,
            V::Null => 0,
            V::T(t) => t.parse().unwrap_or(0),
            V::B(_) => 0,
        }
    }
    pub fn f(&self) -> f64 {
        match self {
            V::I(i) => *i as f64,
            V::F(f) => *f,
            _ => 0.0,
        }
    }
    pub fn t(&self) -> String {
        match self {
            V::T(t) => t.clone(),
            V::I(i) => i.to_string(),
            V::F(f) => f.to_string(),
            V::Null => "NULL".into(),
            V::B(b) => format!("<blob {}>", b.len()),
        }
    }
}

impl From<i64> for V {
    fn from(v: i64) -> Self {
        V::I(v)
    }
}
impl From<i32> for V {
    fn from(v: i32) -> Self {
        V::I(v as i64)
    }
}
impl From<f64> for V {
    fn from(v: f64) -> Self {
        V::F(v)
    }
}
impl From<&str> for V {
    fn from(v: &str) -> Self {
        V::T(v.to_string())
    }
}
impl From<String> for V {
    fn from(v: String) -> Self {
        V::T(v)
    }
}
impl From<Vec<u8>> for V {
    fn from(v: Vec<u8>) -> Self {
        V::B(v)
    }
}
impl<T: Into<V>> From<Option<T>> for V {
    fn from(v: Option<T>) -> Self {
        match v {
            Some(x) => x.into(),
            None => V::Null,
        }
    }
}

pub type Rows = Vec<Vec<V>>;
pub type R<T> = Result<T, String>;

pub trait Engine {
    fn name(&self) -> &'static str;
    /// Runs several statements without parameters.
    fn batch(&self, sql: &str) -> R<()>;
    /// Runs one statement (prepared and cached) and returns the change count.
    fn exec(&self, sql: &str, p: &[V]) -> R<u64>;
    /// Runs one query (prepared and cached) and returns all rows.
    fn query(&self, sql: &str, p: &[V]) -> R<Rows>;

    fn one(&self, sql: &str, p: &[V]) -> R<V> {
        let rows = self.query(sql, p)?;
        rows.into_iter()
            .next()
            .and_then(|r| r.into_iter().next())
            .ok_or_else(|| format!("no row: {sql}"))
    }
}

fn te<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// One connection of the engine this binary was built with.
pub struct Db {
    pub conn: sq::Connection,
}

impl Db {
    pub fn open(path: &str) -> R<Self> {
        let conn = sq::Connection::open(path).map_err(te)?;
        conn.set_prepared_statement_cache_capacity(256);
        let db = Db { conn };
        // Encryption at rest (libSQL built with `multiple-ciphers`, feature `libsql-mc`):
        // SPIKE_CIPHER=aes256cbc|chacha20|sqlcipher|... and SPIKE_KEY=<passphrase>.
        if let (Ok(c), Ok(k), false) = (std::env::var("SPIKE_CIPHER"), std::env::var("SPIKE_KEY"), path == ":memory:") {
            db.query(&format!("PRAGMA cipher = '{c}'"), &[])?;
            db.query(&format!("PRAGMA key = '{k}'"), &[])?;
        }
        Ok(db)
    }
    pub fn open_ro(path: &str) -> R<Self> {
        let conn = sq::Connection::open_with_flags(path, sq::OpenFlags::SQLITE_OPEN_READ_ONLY | sq::OpenFlags::SQLITE_OPEN_NO_MUTEX | sq::OpenFlags::SQLITE_OPEN_URI).map_err(te)?;
        conn.set_prepared_statement_cache_capacity(256);
        Ok(Db { conn })
    }
}

/// "SQLite 3.54.1" or "SQLite 3.47.0, libSQL 0.2.3", read from the linked library at run time
/// (proves which C library a binary actually links).
pub fn engine_version() -> String {
    let db = Db::open(":memory:").unwrap();
    let v = db.one("SELECT sqlite_version()", &[]).unwrap().t();
    libsql_suffix(&format!("SQLite {v}"))
}

#[cfg(feature = "libsql")]
fn libsql_suffix(s: &str) -> String {
    let l = unsafe { std::ffi::CStr::from_ptr(libsql_ffi::libsql_libversion()) }.to_string_lossy().into_owned();
    format!("{s}, libSQL {l}")
}
#[cfg(not(feature = "libsql"))]
fn libsql_suffix(s: &str) -> String {
    s.to_string()
}

fn to_sv(v: &V) -> sq::types::Value {
    use sq::types::Value as S;
    match v {
        V::Null => S::Null,
        V::I(i) => S::Integer(*i),
        V::F(f) => S::Real(*f),
        V::T(t) => S::Text(t.clone()),
        V::B(b) => S::Blob(b.clone()),
    }
}

fn from_sref(v: sq::types::ValueRef<'_>) -> V {
    use sq::types::ValueRef as S;
    match v {
        S::Null => V::Null,
        S::Integer(i) => V::I(i),
        S::Real(f) => V::F(f),
        S::Text(t) => V::T(String::from_utf8_lossy(t).into_owned()),
        S::Blob(b) => V::B(b.to_vec()),
    }
}

impl Engine for Db {
    fn name(&self) -> &'static str {
        ENGINE
    }
    fn batch(&self, sql: &str) -> R<()> {
        self.conn.execute_batch(sql).map_err(te)
    }
    fn exec(&self, sql: &str, p: &[V]) -> R<u64> {
        let mut st = self.conn.prepare_cached(sql).map_err(te)?;
        let params: Vec<sq::types::Value> = p.iter().map(to_sv).collect();
        // Step to completion even if the statement returns rows.
        let mut rows = st.query(sq::params_from_iter(params)).map_err(te)?;
        while rows.next().map_err(te)?.is_some() {}
        drop(rows);
        Ok(self.conn.changes() as u64)
    }
    fn query(&self, sql: &str, p: &[V]) -> R<Rows> {
        let mut st = self.conn.prepare_cached(sql).map_err(te)?;
        let n = st.column_count();
        let params: Vec<sq::types::Value> = p.iter().map(to_sv).collect();
        let mut rows = st.query(sq::params_from_iter(params)).map_err(te)?;
        let mut out = Vec::new();
        while let Some(r) = rows.next().map_err(te)? {
            let mut row = Vec::with_capacity(n);
            for i in 0..n {
                row.push(from_sref(r.get_ref(i).map_err(te)?));
            }
            out.push(row);
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------------------------------------
// SQL splitting (handles CREATE TRIGGER ... BEGIN ... END;)
// ---------------------------------------------------------------------------------------------

pub fn split_sql(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_trigger = false;
    for line in src.lines() {
        let code = match line.find("--") {
            Some(i) => &line[..i],
            None => line,
        };
        if code.trim().is_empty() {
            continue;
        }
        if cur.is_empty() && code.trim_start().to_uppercase().starts_with("CREATE TRIGGER") {
            in_trigger = true;
        }
        cur.push_str(code.trim_end());
        cur.push('\n');
        let t = code.trim_end();
        let done = if in_trigger { t.trim().eq_ignore_ascii_case("END;") } else { t.ends_with(';') };
        if done {
            out.push(cur.trim().to_string());
            cur.clear();
            in_trigger = false;
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Statistics and environment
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
    Stats {
        n: samples.len(),
        p50_us: pct(0.50),
        p95_us: pct(0.95),
        p99_us: pct(0.99),
        mean_us: mean,
        max_us: us(*samples.last().unwrap()),
    }
}

impl Stats {
    pub fn ms(&self) -> String {
        format!("p50 {:.3} ms, p95 {:.3} ms, p99 {:.3} ms (n={})", self.p50_us / 1e3, self.p95_us / 1e3, self.p99_us / 1e3, self.n)
    }
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({"n": self.n, "p50_ms": self.p50_us / 1e3, "p95_ms": self.p95_us / 1e3,
            "p99_ms": self.p99_us / 1e3, "mean_ms": self.mean_us / 1e3, "max_ms": self.max_us / 1e3})
    }
}

pub fn time<T>(f: impl FnOnce() -> T) -> (T, Duration) {
    let t = Instant::now();
    let r = f();
    (r, t.elapsed())
}

pub fn loadavg() -> (f64, f64, f64) {
    let s = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let mut it = s.split_whitespace().map(|x| x.parse::<f64>().unwrap_or(99.0));
    (it.next().unwrap_or(99.0), it.next().unwrap_or(99.0), it.next().unwrap_or(99.0))
}

/// Waits until the 1-minute load average is below `max` (checked every 10 s). The machine is shared
/// with other spikes; after `SPIKE_MAX_WAIT_S` seconds (default 600) the section is measured anyway
/// and the returned load says so. Every timed section records the value returned here.
pub fn wait_for_quiet(max: f64, what: &str) -> f64 {
    let start = Instant::now();
    if std::env::var("SPIKE_NO_LOAD_WAIT").is_ok() {
        return loadavg().0; // smoke tests only; results are not reported
    }
    let cap: u64 = std::env::var("SPIKE_MAX_WAIT_S").ok().and_then(|s| s.parse().ok()).unwrap_or(600);
    loop {
        let (l1, _, _) = loadavg();
        if l1 < max {
            return l1;
        }
        if start.elapsed() > Duration::from_secs(cap) {
            eprintln!("[load] still {l1:.2} after {cap} s; measuring {what} anyway (flagged)");
            return l1;
        }
        eprintln!("[load] 1-min load {l1:.2} >= {max}; waiting before {what}");
        std::thread::sleep(Duration::from_secs(10));
    }
}

pub fn cpu_model() -> String {
    std::fs::read_to_string("/proc/cpuinfo")
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with("model name"))
        .map(|l| l.split(':').nth(1).unwrap_or("").trim().to_string())
        .unwrap_or_default()
}

pub fn rss_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with("VmRSS:"))
        .and_then(|l| l.split_whitespace().nth(1).map(|x| x.parse().unwrap_or(0)))
        .unwrap_or(0)
}

pub fn open_fds() -> usize {
    std::fs::read_dir("/proc/self/fd").map(|d| d.count()).unwrap_or(0)
}

pub fn file_size(path: &str) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

pub fn remove_db(path: &str) {
    for suf in ["", "-wal", "-shm", "-log", ".tshm", "-journal"] {
        let _ = std::fs::remove_file(format!("{path}{suf}"));
    }
}

// ---------------------------------------------------------------------------------------------
// Deterministic synthetic data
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
}

pub const DIMS: usize = 384;
pub const VOCAB: usize = 30_000;
pub const CENTROIDS: usize = 512;

const CONS: &[u8] = b"bdfgklmnprtvz";
const VOWS: &[u8] = b"aiou";
const LAST_VOWS: &[u8] = b"ao";

/// Word `i` of the synthetic vocabulary: CV syllables, unique by construction; ends in -a/-o so
/// that the porter stemmer leaves it alone.
pub fn word(i: usize) -> String {
    let mut s = Vec::new();
    let last = i % (CONS.len() * LAST_VOWS.len());
    let mut rest = i / (CONS.len() * LAST_VOWS.len());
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
    s.push(CONS[last / LAST_VOWS.len()]);
    s.push(LAST_VOWS[last % LAST_VOWS.len()]);
    String::from_utf8(s).unwrap()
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

pub const PREDICATES: &[&str] = &[
    "IS_A", "CONTAINS", "DEPENDS_ON", "REQUIRES_RUNTIME", "USES_PROTOCOL", "MERGED_INTO",
    "RENAMED_TO", "MEMBER_OF", "LEADS", "REPORTS_TO", "COLLABORATES_WITH", "WORKS_ON", "OWNS",
    "REVIEWS", "DECIDED", "DESCRIBES", "PREFERS", "HAS_ROLE", "STATUS", "VERSION",
    "USES_ALGORITHM", "LOCATED_IN", "SPLIT_INTO", "DEPENDED_ON_BY",
];

pub const KINDS: &[&str] = &[
    "agent", "person", "team", "organization", "project", "repo", "file", "document", "service",
    "library", "tool", "runtime", "database", "protocol", "concept", "place",
];

pub struct Node {
    pub rid: i64,
    pub name: String,
    pub name_key: String,
    pub kind: &'static str,
    pub aliases: Vec<(String, String)>, // (alias_key, alias)
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

pub fn node(rid: i64) -> Node {
    let mut r = Rng::new(0xA11CE ^ (rid as u64).wrapping_mul(7919));
    let a = word(rid as usize * 2 + 7);
    let b = word(rid as usize * 2 + 8);
    let name = format!("{}_{}", cap(&a), cap(&b));
    let name_key = format!("{a} {b}");
    let mut aliases = vec![(format!("{a}{rid}"), format!("{}{}", cap(&a), rid))];
    if r.chance(0.5) {
        aliases.push((format!("{}{} x", &a[..1], &b[..1]) + &rid.to_string(), format!("{}{}X{}", &a[..1], &b[..1], rid)));
    }
    Node { rid, name, name_key, kind: KINDS[r.below(KINDS.len() as u64) as usize], aliases }
}

pub struct Memory {
    pub rid: i64,
    pub id: String,
    pub refs: String,
    pub authority: i64,
    pub kind: i64,
    pub origin: i64,
    pub trust: i64,
    pub status: i64,
    pub retired_reason: Option<&'static str>,
    pub stage: i64,
    pub tier: i64,
    pub text: String,
    pub text_hash: i64,
    pub search_extra: String,
    pub subject_rid: Option<i64>,
    pub predicate: Option<&'static str>,
    pub object_rid: Option<i64>,
    pub trajectory_id: Option<String>,
    pub valid_from: i64,
    pub valid_to: Option<i64>,
    pub recorded_at: i64,
    pub retired_at: Option<i64>,
    pub salience: f64,
    pub valence: f64,
    pub mentions: Vec<(i64, i64)>, // (node_rid, role)
}

pub const T0: i64 = 1_767_225_600_000; // 2026-01-01T00:00:00Z in ms

pub struct Gen {
    pub zipf_words: Zipf,
    pub zipf_nodes: Zipf,
    pub n_nodes: i64,
    pub centroids: Vec<Vec<f32>>,
}

impl Gen {
    pub fn new(n_nodes: i64) -> Self {
        let mut r = Rng::new(42);
        let centroids = (0..CENTROIDS)
            .map(|_| (0..DIMS).map(|_| r.gauss()).collect::<Vec<f32>>())
            .collect();
        Gen { zipf_words: Zipf::new(VOCAB, 1.07), zipf_nodes: Zipf::new(n_nodes as usize, 0.9), n_nodes, centroids }
    }

    pub fn memory(&self, rid: i64) -> Memory {
        let mut r = Rng::new(rid as u64);
        let n_words = 22 + r.below(17) as usize; // 22..38, mean 30
        let mut words: Vec<String> = (0..n_words).map(|_| word(self.zipf_words.sample(&mut r))).collect();
        let n_mentions = 1 + r.below(3) as usize; // 1..3, mean 2
        let mut mentions = Vec::new();
        let mut extra = Vec::new();
        for k in 0..n_mentions {
            let node_rid = 1 + self.zipf_nodes.sample(&mut r) as i64;
            if mentions.iter().any(|(n, _)| *n == node_rid) {
                continue;
            }
            let nd = node(node_rid);
            extra.push(nd.name_key.clone());
            if k == 0 && r.chance(0.6) {
                let pos = r.below(words.len() as u64) as usize;
                words.insert(pos, nd.name.clone());
            }
            mentions.push((node_rid, if k == 0 { 1 } else { 3 }));
        }
        let text = words.join(" ");
        let status = {
            let u = r.unit();
            if u < 0.85 { 2 } else if u < 0.90 { 3 } else if u < 0.93 { 4 } else if u < 0.98 { 1 } else { 5 }
        };
        let triple = r.chance(0.3);
        let (subject_rid, predicate, object_rid) = if triple {
            (
                Some(1 + self.zipf_nodes.sample(&mut r) as i64),
                Some(PREDICATES[r.below(PREDICATES.len() as u64) as usize]),
                Some(1 + r.below(self.n_nodes as u64) as i64),
            )
        } else {
            (None, None, None)
        };
        let valid_from = T0 + rid * 1_000;
        let valid_to = if r.chance(0.05) { Some(valid_from + 1 + r.below(10_000_000) as i64) } else { None };
        let recorded_at = valid_from + r.below(1_000) as i64;
        let id = format!("0193{:028x}", rid);
        Memory {
            rid,
            refs: format!("m-{}", &id[id.len() - 10..]),
            id,
            authority: 1 + r.below(3) as i64,
            kind: 1 + r.below(5) as i64,
            origin: 1 + r.below(3) as i64,
            trust: 1 + r.below(3) as i64,
            status,
            retired_reason: if status == 5 { Some("evicted") } else { None },
            stage: r.below(5) as i64,
            tier: r.below(3) as i64,
            text,
            text_hash: r.next_u64() as i64,
            search_extra: extra.join(" "),
            subject_rid,
            predicate,
            object_rid,
            trajectory_id: if status == 1 { Some(format!("t-{}", rid % 500)) } else { None },
            valid_from,
            valid_to,
            recorded_at,
            retired_at: if status == 5 { Some(recorded_at + 5) } else { None },
            salience: r.unit(),
            valence: r.unit() * 2.0 - 1.0,
            mentions,
        }
    }

    /// Unit-norm 384-dim vector near one of 512 centroids (clustered, like real embeddings).
    pub fn vector(&self, rid: i64) -> Vec<f32> {
        let mut r = Rng::new(0xBEEF ^ (rid as u64).wrapping_mul(0x2545F4914F6CDD1D));
        let c = &self.centroids[r.below(CENTROIDS as u64) as usize];
        let mut v: Vec<f32> = c.iter().map(|x| x + 0.8 * r.gauss()).collect();
        normalize(&mut v);
        v
    }

    pub fn query_vector(&self, q: i64) -> Vec<f32> {
        self.vector(10_000_000_000 + q)
    }
}

pub fn normalize(v: &mut [f32]) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    for x in v.iter_mut() {
        *x /= n;
    }
}

pub fn f32_blob(v: &[f32]) -> Vec<u8> {
    let mut b = Vec::with_capacity(v.len() * 4);
    for x in v {
        b.extend_from_slice(&x.to_le_bytes());
    }
    b
}

/// 1-bit code, sign of each dimension, packed LSB-first (sqlite-vec `vec_quantize_binary` order).
pub fn bit_code(v: &[f32]) -> Vec<u8> {
    let mut b = vec![0u8; v.len().div_ceil(8)];
    for (i, x) in v.iter().enumerate() {
        if *x > 0.0 {
            b[i / 8] |= 1 << (i % 8);
        }
    }
    b
}

pub struct Edge {
    pub rid: i64,
    pub memory_rid: i64,
    pub subject_rid: i64,
    pub predicate: &'static str,
    pub object_rid: i64,
    pub valid_from: i64,
    pub valid_to: Option<i64>,
    pub trust: i64,
    pub status: i64,
}

impl Gen {
    pub fn edge(&self, rid: i64, n_memories: i64) -> Edge {
        let mut r = Rng::new(0xED6E ^ (rid as u64).wrapping_mul(0x9E3779B97F4A7C15));
        let valid_from = T0 + r.below(100_000_000) as i64;
        Edge {
            rid,
            memory_rid: 1 + r.below(n_memories as u64) as i64,
            subject_rid: 1 + self.zipf_nodes.sample(&mut r) as i64,
            predicate: PREDICATES[r.below(PREDICATES.len() as u64) as usize],
            object_rid: 1 + self.zipf_nodes.sample(&mut r) as i64,
            valid_from,
            valid_to: if r.chance(0.1) { Some(valid_from + 1 + r.below(50_000_000) as i64) } else { None },
            trust: r.below(4) as i64,
            status: { let u = r.unit(); if u < 0.9 { 2 } else if u < 0.95 { 3 } else { 5 } },
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Vectors: files, exact ground truth, binary codes (engine-neutral, computed in Rust)
// ---------------------------------------------------------------------------------------------

/// Reads a row-major little-endian f32 file of `dims`-dimensional vectors (S-6 format), at most `max` rows.
pub fn read_f32_file(path: &str, dims: usize, max: usize) -> Vec<Vec<f32>> {
    let b = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let n = (b.len() / (4 * dims)).min(max);
    (0..n)
        .map(|i| (0..dims).map(|j| f32::from_le_bytes(b[(i * dims + j) * 4..(i * dims + j) * 4 + 4].try_into().unwrap())).collect())
        .collect()
}

pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 8];
    let n = a.len() / 8 * 8;
    let mut i = 0;
    while i < n {
        for k in 0..8 {
            s[k] += a[i + k] * b[i + k];
        }
        i += 8;
    }
    let mut t: f32 = s.iter().sum();
    for j in n..a.len() {
        t += a[j] * b[j];
    }
    t
}

/// Exact top-k by cosine (vectors are unit norm, so by dot product), as 0-based row indexes, best first.
pub fn exact_topk(corpus: &[Vec<f32>], q: &[f32], k: usize) -> Vec<u32> {
    let mut d: Vec<(f32, u32)> = corpus.iter().enumerate().map(|(i, v)| (-dot(v, q), i as u32)).collect();
    let kk = k.min(d.len());
    d.select_nth_unstable_by(kk - 1, |a, b| a.0.partial_cmp(&b.0).unwrap());
    d.truncate(kk);
    d.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    d.into_iter().map(|x| x.1).collect()
}

/// Exact top-k for many queries on all cores; cached in `cache` (u32 row indexes, k per query).
pub fn ground_truth(corpus: &[Vec<f32>], queries: &[Vec<f32>], k: usize, cache: &str) -> Vec<Vec<u32>> {
    if let Ok(b) = std::fs::read(cache) {
        if b.len() == queries.len() * k * 4 {
            return b.chunks(k * 4).map(|c| c.chunks(4).map(|x| u32::from_le_bytes(x.try_into().unwrap())).collect()).collect();
        }
    }
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let chunk = queries.len().div_ceil(threads);
    let out: Vec<Vec<u32>> = std::thread::scope(|s| {
        let hs: Vec<_> = queries.chunks(chunk).map(|qs| s.spawn(move || qs.iter().map(|q| exact_topk(corpus, q, k)).collect::<Vec<_>>())).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    let mut b = Vec::with_capacity(queries.len() * k * 4);
    for r in &out {
        for x in r {
            b.extend_from_slice(&x.to_le_bytes());
        }
    }
    let _ = std::fs::write(cache, b);
    out
}

/// 384-bit code as 6 u64 words (sign of each dimension), the core-resident representation of AM-ADR-48.
pub fn code_words(v: &[f32]) -> Vec<u64> {
    bit_code(v).chunks(8).map(|c| { let mut w = [0u8; 8]; w[..c.len()].copy_from_slice(c); u64::from_le_bytes(w) }).collect()
}

/// Popcount scan over resident codes (`words` u64 per entry): indexes of the `k` smallest Hamming distances.
pub fn hamming_topk(codes: &[u64], words: usize, q: &[u64], k: usize) -> Vec<u32> {
    let n = codes.len() / words;
    let mut d: Vec<(u32, u32)> = (0..n).map(|i| {
        let c = &codes[i * words..i * words + words];
        ((0..words).map(|j| (c[j] ^ q[j]).count_ones()).sum::<u32>(), i as u32)
    }).collect();
    let kk = k.min(n);
    if kk > 0 && kk < n {
        d.select_nth_unstable(kk - 1);
    }
    d.truncate(kk);
    d.into_iter().map(|x| x.1).collect()
}

pub fn recall(got: &[i64], truth: &[i64]) -> f64 {
    let t: std::collections::HashSet<i64> = truth.iter().copied().collect();
    got.iter().filter(|x| t.contains(x)).count() as f64 / t.len().max(1) as f64
}

pub fn blob_f32(b: &[u8]) -> Vec<f32> {
    b.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect()
}

pub fn dir_size(path: &str) -> u64 {
    std::fs::read_dir(path).map(|d| d.filter_map(|e| e.ok()).map(|e| e.metadata().map(|m| m.len()).unwrap_or(0)).sum()).unwrap_or(0)
}
