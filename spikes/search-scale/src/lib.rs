//! Spike S-6: search at scale on real data. Shared helpers: data loading, the load gate, timing
//! statistics, code construction (binary, centred, 2-bit, int8), scans, and the lexical query
//! shapes of storage §10.3 (FTS5 contentless, porter unicode61, frequent terms windowed).

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use rusqlite::{Connection, params};
use serde_json::{Value, json};

pub const DIMS: usize = 384;
pub const WORDS: usize = DIMS / 64; // u64 words per 1-bit code (6 = 48 bytes)

// ---------------------------------------------------------------- data

/// Reads a row-major f32 file in 16 MiB pieces straight into the result (no second full-size
/// byte copy: at 1M x 384 that copy alone was 1.5 GB of peak memory).
pub fn load_f32(path: &str) -> Vec<f32> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let len = f.metadata().unwrap().len() as usize;
    assert_eq!(len % (DIMS * 4), 0, "{path}: not a multiple of {DIMS} f32");
    let mut out = Vec::with_capacity(len / 4);
    let mut buf = vec![0u8; 16 << 20];
    let mut left = len;
    while left > 0 {
        let n = left.min(buf.len());
        f.read_exact(&mut buf[..n]).unwrap();
        out.extend(buf[..n].chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])));
        left -= n;
    }
    out
}

pub fn row(m: &[f32], i: usize) -> &[f32] {
    &m[i * DIMS..(i + 1) * DIMS]
}

/// Dot product with 8 independent accumulators (auto-vectorizes on the baseline target).
#[inline]
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 8];
    for (x, y) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
        for k in 0..8 {
            acc[k] += x[k] * y[k];
        }
    }
    acc.iter().sum()
}

pub fn f32_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

pub fn blob_f32(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

pub fn read_jsonl(path: &str) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{path}: {e}"))
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// Exact top-k by dot product (unit vectors: cosine) for one query, brute force.
pub fn exact_topk(corpus: &[f32], q: &[f32], k: usize) -> Vec<u32> {
    let n = corpus.len() / DIMS;
    let mut s: Vec<(f32, u32)> = (0..n).map(|i| (dot(row(corpus, i), q), i as u32)).collect();
    let k = k.min(n);
    s.select_nth_unstable_by(k - 1, |a, b| b.0.total_cmp(&a.0));
    s.truncate(k);
    s.sort_by(|a, b| b.0.total_cmp(&a.0));
    // a fresh allocation: `into_iter().map().collect()` would collect in place and keep the whole
    // n-entry buffer alive per query (1,000 queries x 8 MB at 1M: the 10.6 GB OOM of the first run)
    s.iter().map(|x| x.1).collect()
}

// ---------------------------------------------------------------- machine, load gate, stats

pub fn loadavg() -> (f64, f64, f64) {
    let s = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let v: Vec<f64> = s.split_whitespace().take(3).filter_map(|x| x.parse().ok()).collect();
    (v.first().copied().unwrap_or(0.0), v.get(1).copied().unwrap_or(0.0), v.get(2).copied().unwrap_or(0.0))
}

/// Waits until the 1-minute load average is below `max` (checked every 10 s) and returns it.
pub fn wait_for_quiet(max: f64, what: &str) -> f64 {
    if std::env::var("SPIKE_NO_LOAD_WAIT").is_ok() {
        return loadavg().0; // smoke tests only; results are not reported
    }
    let start = Instant::now();
    let max_wait: u64 = std::env::var("SPIKE_MAX_WAIT_S").ok().and_then(|x| x.parse().ok()).unwrap_or(3 * 3600);
    loop {
        let l1 = loadavg().0;
        if l1 < max {
            eprintln!("[load] {l1:.2} < {max}: measuring {what}");
            return l1;
        }
        if start.elapsed() > Duration::from_secs(max_wait) {
            // never measure under load: give up so the caller can retry later (timed_queue.sh)
            eprintln!("[load] still {l1:.2} after {max_wait} s before {what}; giving up (exit 3)");
            std::process::exit(3);
        }
        eprintln!("[load] 1-min load {l1:.2} >= {max}; waiting before {what}");
        std::thread::sleep(Duration::from_secs(10));
    }
}

pub fn machine() -> Value {
    let cpu = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let model = cpu.lines().find(|l| l.starts_with("model name")).and_then(|l| l.split(':').nth(1)).unwrap_or("").trim().to_string();
    let flags: HashSet<&str> = cpu.lines().find(|l| l.starts_with("flags")).map(|l| l.split_whitespace().collect()).unwrap_or_default();
    let isa: Vec<&str> = ["popcnt", "avx2", "fma", "avx512f", "avx512_vpopcntdq", "avx512_vnni", "amx_int8"]
        .into_iter().filter(|f| flags.contains(f)).collect();
    json!({"cpu": model, "vcpus": std::thread::available_parallelism().map(|x| x.get()).unwrap_or(0), "isa": isa,
           "popcnt_runtime": popcnt_available()})
}

#[derive(Default, Clone, Copy)]
pub struct Stats {
    pub n: usize,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub mean: f64,
    pub max: f64,
}

impl Stats {
    pub fn of(samples: &[Duration]) -> Stats {
        if samples.is_empty() {
            return Stats::default();
        }
        let mut s: Vec<f64> = samples.iter().map(|d| d.as_secs_f64() * 1e3).collect();
        s.sort_by(f64::total_cmp);
        let pct = |p: f64| s[((s.len() as f64 - 1.0) * p).round() as usize];
        Stats { n: s.len(), p50: pct(0.5), p95: pct(0.95), p99: pct(0.99), mean: s.iter().sum::<f64>() / s.len() as f64, max: s[s.len() - 1] }
    }
    pub fn json(&self) -> Value {
        json!({"n": self.n, "p50_ms": r3(self.p50), "p95_ms": r3(self.p95), "p99_ms": r3(self.p99), "mean_ms": r3(self.mean), "max_ms": r3(self.max)})
    }
    pub fn ms(&self) -> String {
        format!("{:.3} / {:.3} ms (p50 / p95, n={})", self.p50, self.p95, self.n)
    }
}

pub fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

pub fn rss_mib() -> f64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    s.lines().find(|l| l.starts_with("VmRSS:")).and_then(|l| l.split_whitespace().nth(1)).and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0) / 1024.0
}

// ---------------------------------------------------------------- codes

/// Per-dimension statistics of a corpus, used by the centred and multi-bit codes.
pub struct Space {
    pub mean: Vec<f32>,
    /// E|x_i - mean_i|: reconstruction magnitude of a 1-bit centred code.
    pub mag1: Vec<f32>,
    /// 2-bit codes: thresholds (q25, q50, q75 of centred values) and the mean of each level.
    pub thr2: Vec<[f32; 3]>,
    pub lvl2: Vec<[f32; 4]>,
    /// int8: per-dimension scale (max |x_i| / 127).
    pub scale8: Vec<f32>,
}

impl Space {
    /// Statistics from a sample of up to `sample` rows (every n/sample-th row).
    pub fn fit(corpus: &[f32], sample: usize) -> Space {
        let n = corpus.len() / DIMS;
        let step = (n / sample.max(1)).max(1);
        let rows: Vec<usize> = (0..n).step_by(step).collect();
        let mut mean = vec![0f64; DIMS];
        for &i in &rows {
            for (d, x) in row(corpus, i).iter().enumerate() {
                mean[d] += *x as f64;
            }
        }
        let mean: Vec<f32> = mean.iter().map(|x| (*x / rows.len() as f64) as f32).collect();
        let mut mag1 = vec![0f32; DIMS];
        let mut thr2 = vec![[0f32; 3]; DIMS];
        let mut lvl2 = vec![[0f32; 4]; DIMS];
        let mut scale8 = vec![0f32; DIMS];
        let mut col = Vec::with_capacity(rows.len());
        for d in 0..DIMS {
            col.clear();
            col.extend(rows.iter().map(|&i| corpus[i * DIMS + d] - mean[d]));
            mag1[d] = col.iter().map(|x| x.abs()).sum::<f32>() / col.len() as f32;
            col.sort_by(f32::total_cmp);
            let q = |p: f64| col[((col.len() - 1) as f64 * p) as usize];
            thr2[d] = [q(0.25), q(0.5), q(0.75)];
            let m = col.len() / 4;
            for l in 0..4 {
                let part = &col[l * m..if l == 3 { col.len() } else { (l + 1) * m }];
                lvl2[d][l] = part.iter().sum::<f32>() / part.len() as f32;
            }
            let all_abs = (0..n).map(|i| corpus[i * DIMS + d].abs()).fold(0f32, f32::max);
            scale8[d] = all_abs / 127.0;
        }
        Space { mean, mag1, thr2, lvl2, scale8 }
    }
}

/// 1-bit sign code of v (centred on `mean` when given). 6 u64 words.
pub fn code1(v: &[f32], mean: Option<&[f32]>) -> [u64; WORDS] {
    let mut c = [0u64; WORDS];
    for d in 0..DIMS {
        let x = v[d] - mean.map_or(0.0, |m| m[d]);
        if x > 0.0 {
            c[d / 64] |= 1 << (d % 64);
        }
    }
    c
}

pub fn codes1(corpus: &[f32], mean: Option<&[f32]>) -> Vec<u64> {
    let n = corpus.len() / DIMS;
    let mut out = Vec::with_capacity(n * WORDS);
    for i in 0..n {
        out.extend_from_slice(&code1(row(corpus, i), mean));
    }
    out
}

/// 2-bit codes: level 0..3 per dimension (quartiles of the centred values), 4 dims per byte.
pub fn codes2(corpus: &[f32], sp: &Space) -> Vec<u8> {
    let n = corpus.len() / DIMS;
    let mut out = vec![0u8; n * DIMS / 4];
    for i in 0..n {
        let v = row(corpus, i);
        for d in 0..DIMS {
            let x = v[d] - sp.mean[d];
            let t = &sp.thr2[d];
            let l = if x <= t[0] { 0 } else if x <= t[1] { 1 } else if x <= t[2] { 2 } else { 3 };
            out[i * DIMS / 4 + d / 4] |= (l as u8) << (2 * (d % 4));
        }
    }
    out
}

pub fn codes8(corpus: &[f32], sp: &Space) -> Vec<i8> {
    corpus.iter().enumerate().map(|(k, x)| (x / sp.scale8[k % DIMS]).round().clamp(-127.0, 127.0) as i8).collect()
}

/// Asymmetric (query in f32, document as 1-bit centred code) score tables: one 256-entry table
/// per code byte. score(doc) = sum_j lut[j][byte_j] ~ q . (doc - mean) (constant q . mean dropped).
pub fn lut1(q: &[f32], sp: &Space) -> Vec<f32> {
    let mut t = vec![0f32; (DIMS / 8) * 256];
    for j in 0..DIMS / 8 {
        for b in 0..256usize {
            let mut s = 0f32;
            for k in 0..8 {
                let d = j * 8 + k;
                let w = q[d] * sp.mag1[d];
                s += if b >> k & 1 == 1 { w } else { -w };
            }
            t[j * 256 + b] = s;
        }
    }
    t
}

/// Same for 2-bit codes: one 256-entry table per byte (4 dimensions).
pub fn lut2(q: &[f32], sp: &Space) -> Vec<f32> {
    let mut t = vec![0f32; (DIMS / 4) * 256];
    for j in 0..DIMS / 4 {
        for b in 0..256usize {
            let mut s = 0f32;
            for k in 0..4 {
                let d = j * 4 + k;
                s += q[d] * sp.lvl2[d][(b >> (2 * k)) & 3];
            }
            t[j * 256 + b] = s;
        }
    }
    t
}

pub fn popcnt_available() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::is_x86_feature_detected!("popcnt")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        true
    }
}

/// Hamming distances of all codes to `qc`, into `out` (u16 each). Runtime-dispatched to the POPCNT
/// instruction (x86-64-v2, every x86-64 CPU since 2008) when `fast`, else the baseline target's
/// software popcount (what S-3 measured: Rust's default x86-64 target has no POPCNT).
pub fn hamming_all(codes: &[u64], qc: &[u64; WORDS], out: &mut Vec<u16>, fast: bool) {
    out.clear();
    out.reserve(codes.len() / WORDS);
    #[cfg(target_arch = "x86_64")]
    if fast && popcnt_available() {
        unsafe { hamming_popcnt(codes, qc, out) };
        return;
    }
    hamming_generic(codes, qc, out);
}

#[inline(never)]
fn hamming_generic(codes: &[u64], qc: &[u64; WORDS], out: &mut Vec<u16>) {
    for c in codes.chunks_exact(WORDS) {
        let mut d = 0u32;
        for j in 0..WORDS {
            d += (c[j] ^ qc[j]).count_ones();
        }
        out.push(d as u16);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "popcnt")]
unsafe fn hamming_popcnt(codes: &[u64], qc: &[u64; WORDS], out: &mut Vec<u16>) {
    for c in codes.chunks_exact(WORDS) {
        let mut d = 0u32;
        for j in 0..WORDS {
            d += (c[j] ^ qc[j]).count_ones();
        }
        out.push(d as u16);
    }
}

/// Indices of the k smallest distances (Hamming distances are 0..=384: a counting selection,
/// O(n), ties at the cut broken by index order). `eligible` filters entries (tier/status byte).
pub fn select_k_u16(dist: &[u16], k: usize, eligible: Option<&[u8]>) -> Vec<u32> {
    let mut hist = [0u32; DIMS + 1];
    for (i, &d) in dist.iter().enumerate() {
        if eligible.is_none_or(|e| e[i] != 0) {
            hist[d as usize] += 1;
        }
    }
    let mut cut = 0usize;
    let mut below = 0u32;
    while cut <= DIMS && below + hist[cut] < k as u32 {
        below += hist[cut];
        cut += 1;
    }
    let mut out = Vec::with_capacity(k);
    let mut at_cut = k.saturating_sub(below as usize);
    for (i, &d) in dist.iter().enumerate() {
        if eligible.is_some_and(|e| e[i] == 0) {
            continue;
        }
        let d = d as usize;
        if d < cut {
            out.push(i as u32);
        } else if d == cut && at_cut > 0 {
            out.push(i as u32);
            at_cut -= 1;
        }
    }
    out
}

/// Indices of the k largest float scores (one reusable buffer; select_nth).
pub fn select_k_f32(scores: &[f32], k: usize, buf: &mut Vec<(f32, u32)>) -> Vec<u32> {
    buf.clear();
    buf.extend(scores.iter().enumerate().map(|(i, &s)| (s, i as u32)));
    let k = k.min(buf.len());
    buf.select_nth_unstable_by(k - 1, |a, b| b.0.total_cmp(&a.0));
    buf[..k].iter().map(|x| x.1).collect()
}

/// ADC scan with 1-bit codes (48 lookups per code).
pub fn adc1_all(codes: &[u64], lut: &[f32], out: &mut Vec<f32>) {
    out.clear();
    for c in codes.chunks_exact(WORDS) {
        let mut s = 0f32;
        for (j, w) in c.iter().enumerate() {
            let bytes = w.to_le_bytes();
            let base = j * 8 * 256;
            for (k, b) in bytes.iter().enumerate() {
                s += lut[base + k * 256 + *b as usize];
            }
        }
        out.push(s);
    }
}

pub fn adc1_one(c: &[u64], lut: &[f32]) -> f32 {
    let mut s = 0f32;
    for (j, w) in c.iter().enumerate() {
        for (k, b) in w.to_le_bytes().iter().enumerate() {
            s += lut[(j * 8 + k) * 256 + *b as usize];
        }
    }
    s
}

/// ADC scan with 2-bit codes (96 lookups per code).
pub fn adc2_all(codes: &[u8], lut: &[f32], out: &mut Vec<f32>) {
    out.clear();
    for c in codes.chunks_exact(DIMS / 4) {
        let mut s = 0f32;
        for (j, b) in c.iter().enumerate() {
            s += lut[j * 256 + *b as usize];
        }
        out.push(s);
    }
}

pub fn adc2_one(c: &[u8], lut: &[f32]) -> f32 {
    c.iter().enumerate().map(|(j, b)| lut[j * 256 + *b as usize]).sum()
}

/// Query pre-scaled for int8 documents: score = sum q_i * scale_i * x8_i.
pub fn q8(q: &[f32], sp: &Space) -> Vec<f32> {
    q.iter().zip(&sp.scale8).map(|(a, s)| a * s).collect()
}

#[inline]
pub fn dot8(qs: &[f32], x: &[i8]) -> f32 {
    let mut acc = [0f32; 8];
    for (a, b) in qs.chunks_exact(8).zip(x.chunks_exact(8)) {
        for k in 0..8 {
            acc[k] += a[k] * b[k] as f32;
        }
    }
    acc.iter().sum()
}

/// Exact rerank in memory: top `k` of `cands` by f32 dot.
pub fn rerank_mem(corpus: &[f32], q: &[f32], cands: &[u32], k: usize) -> Vec<u32> {
    let mut s: Vec<(f32, u32)> = cands.iter().map(|&i| (dot(row(corpus, i as usize), q), i)).collect();
    s.sort_by(|a, b| b.0.total_cmp(&a.0));
    s.truncate(k);
    s.iter().map(|x| x.1).collect()
}

/// Reorder candidates by a cheaper score and keep `k` (second stage before the exact rerank).
pub fn rerank_by<F: Fn(u32) -> f32>(cands: &[u32], k: usize, f: F) -> Vec<u32> {
    let mut s: Vec<(f32, u32)> = cands.iter().map(|&i| (f(i), i)).collect();
    let k = k.min(s.len());
    if k < s.len() {
        s.select_nth_unstable_by(k - 1, |a, b| b.0.total_cmp(&a.0));
        s.truncate(k);
    }
    s.iter().map(|x| x.1).collect()
}

pub fn recall_at(got: &[u32], truth: &[u32], k: usize) -> f64 {
    let t: HashSet<u32> = truth.iter().take(k).copied().collect();
    got.iter().take(k).filter(|x| t.contains(x)).count() as f64 / k.min(truth.len()).max(1) as f64
}

// ---------------------------------------------------------------- SQLite: vectors

pub fn open(path: &str, cache_kib: i64) -> Connection {
    let c = Connection::open(path).unwrap();
    c.execute_batch(&format!(
        "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;
         PRAGMA trusted_schema = OFF; PRAGMA temp_store = MEMORY; PRAGMA cache_size = -{cache_kib}; PRAGMA mmap_size = 67108864;"
    )).unwrap();
    c
}

/// `memory_vectors` and `embedding_spaces` exactly as storage §7.4 (no `memories` FK target here:
/// the FK is dropped because this table is loaded without a `memories` table).
pub const VEC_DDL: &str = "
CREATE TABLE IF NOT EXISTS embedding_spaces (
  id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE, model TEXT NOT NULL, weights_hash TEXT NOT NULL,
  dims INTEGER NOT NULL CHECK (dims BETWEEN 8 AND 4096), metric TEXT NOT NULL DEFAULT 'cosine',
  pooling TEXT NOT NULL, query_prefix TEXT NOT NULL DEFAULT '', doc_prefix TEXT NOT NULL DEFAULT '',
  truncate_dims INTEGER, max_tokens INTEGER NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('building','active','retiring')), created_at INTEGER NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS memory_vectors (
  rid        INTEGER PRIMARY KEY,
  space_id   INTEGER NOT NULL REFERENCES embedding_spaces(id),
  memory_rid INTEGER NOT NULL,
  vec        BLOB NOT NULL,
  code       BLOB NOT NULL,
  UNIQUE (space_id, memory_rid)
) STRICT;";

pub fn build_vectors(c: &mut Connection, corpus: &[f32]) -> Duration {
    let t = Instant::now();
    c.execute_batch(VEC_DDL).unwrap();
    c.execute("INSERT OR IGNORE INTO embedding_spaces VALUES (1, 'granite-embedding-97m-multilingual-r2@f3ea88b23049/384', 'granite-embedding-97m-multilingual-r2', 'c359dc278c86', 384, 'cosine', 'cls', '', '', NULL, 512, 'active', 0)", []).unwrap();
    let n = corpus.len() / DIMS;
    for start in (0..n).step_by(10_000) {
        let tx = c.transaction().unwrap();
        {
            let mut st = tx.prepare_cached("INSERT INTO memory_vectors (rid, space_id, memory_rid, vec, code) VALUES (?1, 1, ?1, ?2, ?3)").unwrap();
            for i in start..(start + 10_000).min(n) {
                let v = row(corpus, i);
                let code: Vec<u8> = code1(v, None).iter().flat_map(|w| w.to_le_bytes()).collect();
                st.execute(params![i as i64 + 1, f32_blob(v), code]).unwrap();
            }
        }
        tx.commit().unwrap();
    }
    c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
    t.elapsed()
}

/// The resident index as the design builds it on open: a sequential read of `memory_vectors.code`.
pub fn load_codes(c: &Connection) -> (Vec<u64>, Vec<i64>) {
    let mut st = c.prepare("SELECT rid, code FROM memory_vectors WHERE space_id = 1 ORDER BY rid").unwrap();
    let mut rows = st.query([]).unwrap();
    let mut codes = Vec::new();
    let mut rids = Vec::new();
    while let Some(r) = rows.next().unwrap() {
        rids.push(r.get::<_, i64>(0).unwrap());
        let b = r.get_ref(1).unwrap().as_blob().unwrap();
        for w in b.chunks_exact(8) {
            codes.push(u64::from_le_bytes(w.try_into().unwrap()));
        }
    }
    (codes, rids)
}

/// PK rerank in SQL (the design's H17 second step): fetch the candidates' f32 vectors by
/// `memory_vectors.rid`, score exactly in Rust, return the top `k` rids (1-based).
pub fn rerank_sql(c: &Connection, q: &[f32], rids: &[i64], k: usize) -> Vec<i64> {
    let list = rids.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
    let mut st = c.prepare_cached(&format!("SELECT rid, vec FROM memory_vectors WHERE rid IN ({list})")).unwrap();
    let mut rows = st.query([]).unwrap();
    let mut s: Vec<(f32, i64)> = Vec::with_capacity(rids.len());
    while let Some(r) = rows.next().unwrap() {
        let rid: i64 = r.get(0).unwrap();
        let b = r.get_ref(1).unwrap().as_blob().unwrap();
        let mut acc = [0f32; 8];
        for (x, y) in b.chunks_exact(32).zip(q.chunks_exact(8)) {
            for kk in 0..8 {
                acc[kk] += f32::from_le_bytes(x[kk * 4..kk * 4 + 4].try_into().unwrap()) * y[kk];
            }
        }
        s.push((acc.iter().sum(), rid));
    }
    s.sort_by(|a, b| b.0.total_cmp(&a.0));
    s.truncate(k);
    s.into_iter().map(|x| x.1).collect()
}

// ---------------------------------------------------------------- SQLite: lexical

/// A slim `memories` (the columns H16's join and filter read) plus `memory_fts` exactly as in
/// storage §7.4 (contentless, contentless_delete, porter unicode61 remove_diacritics 2, its insert
/// trigger) and the fts5vocab table of §10.3.
pub const LEX_DDL: &str = "
CREATE TABLE IF NOT EXISTS memories (
  rid          INTEGER PRIMARY KEY,
  status       INTEGER NOT NULL CHECK (status BETWEEN 0 AND 5),
  recorded_at  INTEGER NOT NULL,
  text         TEXT NOT NULL,
  search_extra TEXT NOT NULL DEFAULT ''
) STRICT;
CREATE VIRTUAL TABLE IF NOT EXISTS memory_fts USING fts5(text, search_extra, content = '', contentless_delete = 1,
                                           tokenize = 'porter unicode61 remove_diacritics 2');
CREATE TRIGGER IF NOT EXISTS memory_fts_ai AFTER INSERT ON memories WHEN new.status <> 5 BEGIN
  INSERT INTO memory_fts(rowid, text, search_extra) VALUES (new.rid, new.text, new.search_extra);
END;
CREATE VIRTUAL TABLE IF NOT EXISTS memory_fts_vocab USING fts5vocab(memory_fts, row);";

/// Loads memories in rid order, 1,000 per transaction (as S-3). Status mix: 1 in 50 staged
/// (status 1, filtered out by H16), 1 in 20 status 3, the rest 2.
pub fn build_lexical(c: &mut Connection, rows: &[(i64, String, String)]) -> Duration {
    let t = Instant::now();
    c.execute_batch(LEX_DDL).unwrap();
    c.execute("INSERT INTO memory_fts(memory_fts, rank) VALUES ('rank', 'bm25(1.0, 0.6)')", []).unwrap();
    for chunk in rows.chunks(1000) {
        let tx = c.transaction().unwrap();
        {
            let mut st = tx.prepare_cached("INSERT INTO memories (rid, status, recorded_at, text, search_extra) VALUES (?1, ?2, ?1, ?3, ?4)").unwrap();
            for (rid, text, extra) in chunk {
                let status = if rid % 50 == 0 { 1 } else if rid % 20 == 0 { 3 } else { 2 };
                st.execute(params![rid, status, text, extra]).unwrap();
            }
        }
        tx.commit().unwrap();
    }
    c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
    t.elapsed()
}

/// Per-store term statistics (§10.3 step 1): the set of frequent terms (doc count > frac of rows),
/// read from fts5vocab, plus a stemmer that maps a query token to its FTS5 term.
pub struct Lex {
    pub rows: i64,
    pub threshold: i64,
    pub frequent: HashMap<String, i64>,
    pub stems: HashMap<String, String>,
    pub window: i64,
    /// Document count per stemmed query term (fts5vocab lookups; the per-store cache of §10.3).
    pub df: HashMap<String, i64>,
    /// Frequent-only queries ranked in the core (`search_window_core`) instead of FTS5 bm25().
    pub core_rank: bool,
    /// Average tokens per row (FTS5's avgdl), from the vocabulary's total instance count.
    pub avgdl: f64,
}

pub const H16_SQL: &str = "SELECT m.rid, f.rank FROM (SELECT rowid AS rid, rank FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rank LIMIT ?2) AS f \
     JOIN memories AS m ON m.rid = f.rid WHERE m.status IN (2,3,4) ORDER BY f.rank LIMIT ?3";
/// Frequent-only shape: newest `window` matches by rowid, BM25 for those rows only, top 4 x limit,
/// then the same join and filter.
pub const H16_WINDOW_SQL: &str = "SELECT m.rid, f.rank FROM (SELECT rid, rank FROM (SELECT rowid AS rid, rank FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rowid DESC LIMIT ?4) ORDER BY rank LIMIT ?2) AS f \
     JOIN memories AS m ON m.rid = f.rid WHERE m.status IN (2,3,4) ORDER BY f.rank LIMIT ?3";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum QClass {
    RareOnly,
    Mixed,
    FrequentOnly,
    Empty,
}

impl QClass {
    pub fn name(&self) -> &'static str {
        match self {
            QClass::RareOnly => "rare_only",
            QClass::Mixed => "mixed",
            QClass::FrequentOnly => "frequent_only",
            QClass::Empty => "empty",
        }
    }
}

/// Query tokens as the core builds them: lower-cased, split on non-alphanumerics, deduplicated,
/// at most 24.
pub fn tokens(q: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in q.split(|ch: char| !ch.is_alphanumeric()) {
        if t.is_empty() {
            continue;
        }
        let t = t.to_lowercase();
        if !out.contains(&t) {
            out.push(t);
        }
        if out.len() == 24 {
            break;
        }
    }
    out
}

pub fn match_expr(toks: &[String]) -> String {
    toks.iter().map(|t| format!("\"{t}\"")).collect::<Vec<_>>().join(" OR ")
}

impl Lex {
    pub fn new(c: &Connection, frac: f64, window: i64) -> (Lex, Duration) {
        let t = Instant::now();
        let rows: i64 = c.query_row("SELECT count(*) FROM memories WHERE status <> 5", [], |r| r.get(0)).unwrap();
        let threshold = (rows as f64 * frac).floor() as i64;
        let mut st = c.prepare("SELECT term, doc FROM memory_fts_vocab WHERE doc > ?1").unwrap();
        let frequent: HashMap<String, i64> = st.query_map([threshold], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|x| x.unwrap()).collect();
        let el = t.elapsed();
        let total: i64 = c.query_row("SELECT sum(cnt) FROM memory_fts_vocab", [], |r| r.get(0)).unwrap();
        (Lex { rows, threshold, frequent, stems: HashMap::new(), window, df: HashMap::new(), core_rank: false, avgdl: total as f64 / rows as f64 }, el)
    }

    /// Stems tokens with FTS5's own tokenizer through an in-memory temp FTS5 table (the core would
    /// use a Porter port; this is not on the timed path).
    pub fn learn_stems(&mut self, c: &Connection, toks: &[String]) {
        c.execute_batch("CREATE VIRTUAL TABLE IF NOT EXISTS temp.qtok USING fts5(x, tokenize = 'porter unicode61 remove_diacritics 2');
                         CREATE VIRTUAL TABLE IF NOT EXISTS temp.qtok_v USING fts5vocab(temp, qtok, instance);").unwrap();
        let new: Vec<&String> = toks.iter().filter(|t| !self.stems.contains_key(*t)).collect();
        for chunk in new.chunks(500) {
            c.execute("DELETE FROM temp.qtok", []).unwrap();
            for (i, t) in chunk.iter().enumerate() {
                c.execute("INSERT INTO temp.qtok(rowid, x) VALUES (?1, ?2)", params![i as i64 + 1, t]).unwrap();
            }
            let mut st = c.prepare("SELECT doc, term FROM temp.qtok_v").unwrap();
            let got: Vec<(i64, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|x| x.unwrap()).collect();
            for (doc, term) in got {
                self.stems.insert(chunk[(doc - 1) as usize].clone(), term);
            }
        }
    }

    /// Fills the document-count cache for the stems of `toks` (fts5vocab `term = ?` lookups).
    pub fn learn_df(&mut self, c: &Connection, toks: &[String]) -> Duration {
        let t = Instant::now();
        let mut st = c.prepare("SELECT doc FROM memory_fts_vocab WHERE term = ?1").unwrap();
        for tok in toks {
            if let Some(s) = self.stems.get(tok) {
                if !self.df.contains_key(s) {
                    let d: i64 = st.query_row([s], |r| r.get(0)).unwrap_or(0);
                    self.df.insert(s.clone(), d);
                }
            }
        }
        t.elapsed()
    }

    pub fn df_of(&self, tok: &str) -> i64 {
        self.stems.get(tok).and_then(|s| self.df.get(s)).copied().unwrap_or(0)
    }

    /// Fix candidate "posting budget": keep the query's terms from the rarest up while their
    /// summed document counts stay within `budget` (at least the rarest term), so BM25 work is
    /// bounded by `budget` matches; when even the rarest term exceeds it, rank the newest `window`
    /// matches in the core (`search_window_core`).
    pub fn search_budget(&self, c: &Connection, toks: &[String], limit: i64, budget: i64) -> (Vec<i64>, bool) {
        let mut ts: Vec<&String> = toks.iter().filter(|t| self.stems.contains_key(*t)).collect();
        if ts.is_empty() {
            return (vec![], false);
        }
        ts.sort_by_key(|t| self.df_of(t));
        let mut kept: Vec<String> = Vec::new();
        let mut sum = 0i64;
        for t in &ts {
            let d = self.df_of(t);
            if kept.is_empty() || sum + d <= budget {
                kept.push((*t).clone());
                sum += d;
            } else {
                break;
            }
        }
        if sum <= budget {
            (Self::search_unwindowed(c, &kept, limit), false)
        } else {
            (self.search_window_core(c, toks, limit), true)
        }
    }

    /// Fix candidate for frequent-only queries: the newest `window` matches by rowid (no BM25 in
    /// FTS5, whose bm25() counts every match of each phrase to get its IDF), then each term's
    /// matches inside that rowid range, scored in the core by the summed IDF of the terms present
    /// (cached document counts), ties to the newest; then the usual join and filter.
    pub fn search_window_core(&self, c: &Connection, toks: &[String], limit: i64) -> Vec<i64> {
        let toks: Vec<&String> = toks.iter().filter(|t| self.stems.contains_key(*t)).collect();
        if toks.is_empty() {
            return vec![];
        }
        let all: Vec<String> = toks.iter().map(|t| (*t).clone()).collect();
        let mut st = c.prepare_cached("SELECT rowid FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rowid DESC LIMIT ?2").unwrap();
        let win: Vec<i64> = st.query_map(params![match_expr(&all), self.window], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
        let Some(&lo) = win.last() else { return vec![] };
        let n = self.rows as f64;
        let mut score: HashMap<i64, f64> = HashMap::with_capacity(win.len());
        let mut st = c.prepare_cached("SELECT rowid FROM memory_fts WHERE memory_fts MATCH ?1 AND rowid >= ?2").unwrap();
        for t in &toks {
            let d = self.df_of(t) as f64;
            let idf = (((n - d + 0.5) / (d + 0.5)) + 1.0).ln();
            for r in st.query_map(params![format!("\"{t}\""), lo], |r| r.get::<_, i64>(0)).unwrap() {
                *score.entry(r.unwrap()).or_default() += idf;
            }
        }
        let mut v: Vec<(f64, i64)> = score.into_iter().map(|(r, s)| (s, r)).collect();
        v.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
        v.truncate((4 * limit) as usize);
        let list = v.iter().map(|x| x.1.to_string()).collect::<Vec<_>>().join(",");
        let ok: HashSet<i64> = c.prepare(&format!("SELECT rid FROM memories WHERE rid IN ({list}) AND status IN (2,3,4)")).unwrap()
            .query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
        v.into_iter().map(|x| x.1).filter(|r| ok.contains(r)).take(limit as usize).collect()
    }

    /// Fix candidate "rare candidates, full rescoring": candidates come from the cheap MATCH
    /// (rare terms only; for frequent-only queries the newest `window` matches by rowid, without
    /// bm25()), then every candidate is rescored in the core with FTS5's exact BM25 formula over
    /// ALL query terms (cached document counts and avgdl; per-row term frequencies from the
    /// candidates' text, tokenized here by a temp FTS5 table with the same tokenizer). Returns the
    /// top `limit` after the status filter.
    pub fn search_rescore(&self, c: &Connection, toks: &[String], limit: i64, cands: i64) -> (Vec<i64>, QClass) {
        let (class, rare, _) = self.classify(toks);
        let ids: Vec<i64> = match class {
            QClass::Empty => return (vec![], class),
            QClass::RareOnly | QClass::Mixed => {
                let mut st = c.prepare_cached("SELECT rowid FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rank LIMIT ?2").unwrap();
                st.query_map(params![match_expr(&rare), cands], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect()
            }
            QClass::FrequentOnly => {
                let mut st = c.prepare_cached("SELECT rowid FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rowid DESC LIMIT ?2").unwrap();
                st.query_map(params![match_expr(toks), self.window], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect()
            }
        };
        if ids.is_empty() {
            return (vec![], class);
        }
        let list = ids.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
        let rows: Vec<(i64, String, String)> = c.prepare(&format!("SELECT rid, text, search_extra FROM memories WHERE rid IN ({list}) AND status IN (2,3,4)")).unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(|x| x.unwrap()).collect();
        c.execute_batch("CREATE VIRTUAL TABLE IF NOT EXISTS temp.resc USING fts5(text, search_extra, tokenize = 'porter unicode61 remove_diacritics 2');
                         CREATE VIRTUAL TABLE IF NOT EXISTS temp.resc_v USING fts5vocab(temp, resc, instance);
                         DELETE FROM temp.resc;").unwrap();
        {
            let mut ins = c.prepare_cached("INSERT INTO temp.resc(rowid, text, search_extra) VALUES (?1, ?2, ?3)").unwrap();
            for (rid, t, e) in &rows {
                ins.execute(params![rid, t, e]).unwrap();
            }
        }
        let qterms: HashMap<&str, f64> = toks.iter().filter_map(|t| {
            let s = self.stems.get(t)?;
            let d = *self.df.get(s)? as f64;
            let idf = ((self.rows as f64 - d + 0.5) / (d + 0.5)).ln();
            Some((s.as_str(), if idf <= 0.0 { 1e-6 } else { idf }))
        }).collect();
        let mut len: HashMap<i64, f64> = HashMap::new();
        let mut tf: HashMap<(i64, &str), f64> = HashMap::new();
        let mut st = c.prepare_cached("SELECT doc, col, term FROM temp.resc_v").unwrap();
        let mut q = st.query([]).unwrap();
        while let Some(r) = q.next().unwrap() {
            let doc: i64 = r.get(0).unwrap();
            *len.entry(doc).or_default() += 1.0;
            let term = r.get_ref(2).unwrap().as_str().unwrap();
            if let Some((k, _)) = qterms.get_key_value(term) {
                let w = if r.get_ref(1).unwrap().as_str().unwrap() == "text" { 1.0 } else { 0.6 };
                *tf.entry((doc, *k)).or_default() += w;
            }
        }
        let (k1, b) = (1.2, 0.75);
        let mut scored: Vec<(f64, i64)> = rows.iter().map(|(rid, _, _)| {
            let dl = len.get(rid).copied().unwrap_or(0.0);
            let s: f64 = qterms.iter().map(|(t, idf)| {
                let f = tf.get(&(*rid, *t)).copied().unwrap_or(0.0);
                idf * (f * (k1 + 1.0)) / (f + k1 * (1.0 - b + b * dl / self.avgdl))
            }).sum();
            (s, *rid)
        }).collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
        (scored.into_iter().take(limit as usize).map(|x| x.1).collect(), class)
    }

    /// The same fix with the rescoring done the way the core would do it (no temp table): the
    /// candidates' BM25 over the cheap terms comes from FTS5 (`rank`, exact), and the dropped
    /// frequent terms' BM25 contributions are added in the core from the candidates' text (fetched
    /// by primary key), tokenized like unicode61 (alphanumeric runs, lower-cased) and matched to the
    /// query term by exact form or a common English inflection of its stem (an approximation of
    /// Porter), with FTS5's k1 = 1.2, b = 0.75, column weights 1.0 / 0.6, cached document counts
    /// and avgdl. Frequent-only queries: the newest `window` matches by rowid, all terms added.
    pub fn search_complete(&self, c: &Connection, toks: &[String], limit: i64, cands: i64) -> (Vec<i64>, QClass) {
        let (class, rare, freq) = self.classify(toks);
        let (base, add): (Vec<(i64, f64)>, Vec<String>) = match class {
            QClass::Empty => return (vec![], class),
            QClass::RareOnly | QClass::Mixed => {
                let mut st = c.prepare_cached("SELECT rowid, rank FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rank LIMIT ?2").unwrap();
                (st.query_map(params![match_expr(&rare), cands], |r| Ok((r.get(0)?, -r.get::<_, f64>(1)?))).unwrap().map(|x| x.unwrap()).collect(), freq)
            }
            QClass::FrequentOnly => {
                let mut st = c.prepare_cached("SELECT rowid FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rowid DESC LIMIT ?2").unwrap();
                (st.query_map(params![match_expr(toks), self.window], |r| Ok((r.get(0)?, 0.0))).unwrap().map(|x| x.unwrap()).collect(), freq)
            }
        };
        if base.is_empty() {
            return (vec![], class);
        }
        let list = base.iter().map(|x| x.0.to_string()).collect::<Vec<_>>().join(",");
        let mut st = c.prepare(&format!("SELECT rid, text, search_extra FROM memories WHERE rid IN ({list}) AND status IN (2,3,4)")).unwrap();
        let mut texts: HashMap<i64, (String, String)> = HashMap::with_capacity(base.len());
        let mut q = st.query([]).unwrap();
        while let Some(r) = q.next().unwrap() {
            texts.insert(r.get(0).unwrap(), (r.get(1).unwrap(), r.get(2).unwrap()));
        }
        let terms: Vec<(&str, &str, f64)> = add.iter().filter_map(|t| {
            let s = self.stems.get(t)?;
            let d = *self.df.get(s)? as f64;
            let idf = ((self.rows as f64 - d + 0.5) / (d + 0.5)).ln();
            Some((t.as_str(), s.as_str(), if idf <= 0.0 { 1e-6 } else { idf }))
        }).collect();
        let matches = |w: &str, t: &str, s: &str| -> bool {
            w == t || w == s || (w.starts_with(s) && matches!(&w[s.len()..], "s" | "es" | "ed" | "d" | "ing" | "e" | "er" | "ers" | "ly" | "y" | "ies" | "ied" | "ion" | "ions" | "al"))
        };
        let (k1, b) = (1.2, 0.75);
        let mut scored: Vec<(f64, i64)> = base.iter().filter_map(|(rid, bs)| {
            let (text, extra) = texts.get(rid)?;
            let mut f = vec![0f64; terms.len()];
            let mut dl = 0f64;
            for (col, w) in [(text.as_str(), 1.0), (extra.as_str(), 0.6)] {
                for tok in col.split(|ch: char| !ch.is_alphanumeric()).filter(|x| !x.is_empty()) {
                    dl += 1.0;
                    if terms.is_empty() {
                        continue;
                    }
                    let lw = tok.to_lowercase();
                    for (i, (t, s, _)) in terms.iter().enumerate() {
                        if matches(&lw, t, s) {
                            f[i] += w;
                        }
                    }
                }
            }
            let extra_score: f64 = terms.iter().zip(&f).map(|((_, _, idf), &fi)| idf * (fi * (k1 + 1.0)) / (fi + k1 * (1.0 - b + b * dl / self.avgdl))).sum();
            Some((bs + extra_score, *rid))
        }).collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
        (scored.into_iter().take(limit as usize).map(|x| x.1).collect(), class)
    }

    pub fn is_frequent(&self, tok: &str) -> bool {
        self.stems.get(tok).is_some_and(|s| self.frequent.contains_key(s))
    }

    /// (class, rare tokens, frequent tokens)
    pub fn classify(&self, toks: &[String]) -> (QClass, Vec<String>, Vec<String>) {
        let (f, r): (Vec<String>, Vec<String>) = toks.iter().filter(|t| self.stems.contains_key(*t)).cloned().partition(|t| self.is_frequent(t));
        let class = match (r.is_empty(), f.is_empty()) {
            (true, true) => QClass::Empty,
            (false, true) => QClass::RareOnly,
            (false, false) => QClass::Mixed,
            (true, false) => QClass::FrequentOnly,
        };
        (class, r, f)
    }

    /// H16 as designed before §10.3: all terms, top 4 x limit by BM25, join + filter, retries at
    /// 16x and 64x when fewer than `limit` survive.
    pub fn search_unwindowed(c: &Connection, toks: &[String], limit: i64) -> Vec<i64> {
        if toks.is_empty() {
            return vec![];
        }
        let m = match_expr(toks);
        let mut st = c.prepare_cached(H16_SQL).unwrap();
        for over in [4, 16, 64] {
            let got: Vec<i64> = st.query_map(params![m, over * limit, limit], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
            if got.len() as i64 >= limit || over == 64 {
                return got;
            }
            // fewer than `limit` survived the filter: retry only if the FTS subquery was full
            let n: i64 = c.query_row("SELECT count(*) FROM (SELECT rowid FROM memory_fts WHERE memory_fts MATCH ?1 LIMIT ?2)", params![m, over * limit], |r| r.get(0)).unwrap();
            if n < over * limit {
                return got;
            }
        }
        unreachable!()
    }

    /// H16 with §10.3: frequent terms dropped when a rarer one remains; frequent-only queries
    /// ranked over the newest `window` matches.
    pub fn search_windowed(&self, c: &Connection, toks: &[String], limit: i64) -> (Vec<i64>, QClass) {
        let (class, rare, _) = self.classify(toks);
        match class {
            QClass::Empty => (vec![], class),
            QClass::RareOnly | QClass::Mixed => (Self::search_unwindowed(c, &rare, limit), class),
            QClass::FrequentOnly if self.core_rank => (self.search_window_core(c, toks, limit), class),
            QClass::FrequentOnly => {
                let m = match_expr(toks);
                let mut st = c.prepare_cached(H16_WINDOW_SQL).unwrap();
                let got = st.query_map(params![m, 4 * limit, limit, self.window], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
                (got, class)
            }
        }
    }
}

// ---------------------------------------------------------------- quality metrics

/// NDCG@k with graded gains (2^g - 1) / log2(i + 1), IDCG over all judged-relevant documents.
pub fn ndcg(got: &[i64], rel: &HashMap<i64, i32>, k: usize) -> f64 {
    let dcg: f64 = got.iter().take(k).enumerate().map(|(i, d)| rel.get(d).map_or(0.0, |g| ((1 << g) - 1) as f64 / ((i + 2) as f64).log2())).sum();
    let mut gains: Vec<i32> = rel.values().copied().filter(|g| *g > 0).collect();
    gains.sort_by(|a, b| b.cmp(a));
    let idcg: f64 = gains.iter().take(k).enumerate().map(|(i, g)| ((1 << g) - 1) as f64 / ((i + 2) as f64).log2()).sum();
    if idcg == 0.0 { 0.0 } else { dcg / idcg }
}

pub fn recall_rel(got: &[i64], rel: &HashMap<i64, i32>, k: usize) -> f64 {
    let n = rel.values().filter(|g| **g > 0).count();
    got.iter().take(k).filter(|d| rel.get(d).is_some_and(|g| *g > 0)).count() as f64 / n.max(1) as f64
}

/// Weighted reciprocal rank fusion (recall §3.2: k = 60, ranks from 1).
pub fn rrf(lists: &[(&[i64], f64)], k: usize) -> Vec<i64> {
    let mut s: HashMap<i64, f64> = HashMap::new();
    for (l, w) in lists {
        for (i, d) in l.iter().enumerate() {
            *s.entry(*d).or_default() += w / (60.0 + (i + 1) as f64);
        }
    }
    let mut v: Vec<(f64, i64)> = s.into_iter().map(|(d, x)| (x, d)).collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    v.truncate(k);
    v.into_iter().map(|x| x.1).collect()
}

pub fn time<T>(f: impl FnOnce() -> T) -> (T, Duration) {
    let t = Instant::now();
    let r = f();
    (r, t.elapsed())
}
