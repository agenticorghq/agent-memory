//! S-3's workload, run on the engine this binary was built with (`--features sqlite` or `libsql`).
//! The schema (`sql/bench.sql`) and every statement are identical on both engines.
//!
//! Usage: bench --n 100000 [--dir data/bench] [--out out] [--phases load,query,write,open]
//!              [--rebuild] [--stores 256] [--tag r1]
//!
//! Phases (as S-3, minus the sqlite-vec vec0 queries, which the design dropped):
//!   load   schema + bulk load of n memories (+ canonical vector and bit code, mentions), nodes,
//!          2n edges; 1,000 memories per transaction, 100 rows per INSERT, synchronous = FULL
//!   query  FTS5 frequent/rare top-50 (design H16 shape, single statement, two round trips),
//!          core-resident binary codes + PK rerank, H1, H2, H5, H6, H7, H8, H11, fetch-50
//!   write  raw fsync, single-row durable ack (FULL and NORMAL), group commit (64 acks per
//!          transaction, a savepoint per op), pipeline commit; FTS re-timed afterwards
//!   open   open + pragmas + schema check + close, open + first FTS query, RSS per open store
//!   fleet  `--stores` copies of the store kept open at once: RSS and fds per open store
//! Every timed section first waits for the 1-minute load average to drop below 1.5 (capped, see
//! lib.rs) and records it.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use libsql_spike::*;

const NOW: i64 = T0 + 2_000_000_000;
const MAX_LOAD: f64 = 1.5;

struct Args {
    n: i64,
    dir: String,
    out: String,
    phases: Vec<String>,
    rebuild: bool,
    stores: usize,
    tag: String,
    db: Option<String>,
}

fn args() -> Args {
    let mut a = Args { n: 100_000, dir: "data/bench".into(), out: "out".into(), phases: vec![], rebuild: false, stores: 256, tag: String::new(), db: None };
    let v: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < v.len() {
        match v[i].as_str() {
            "--n" => { a.n = v[i + 1].replace('_', "").parse().unwrap(); i += 1; }
            "--dir" => { a.dir = v[i + 1].clone(); i += 1; }
            "--out" => { a.out = v[i + 1].clone(); i += 1; }
            "--phases" => { a.phases = v[i + 1].split(',').map(|s| s.to_string()).collect(); i += 1; }
            "--rebuild" => a.rebuild = true,
            "--stores" => { a.stores = v[i + 1].parse().unwrap(); i += 1; }
            "--tag" => { a.tag = v[i + 1].clone(); i += 1; }
            "--db" => { a.db = Some(v[i + 1].clone()); i += 1; }
            x => panic!("unknown arg {x}"),
        }
        i += 1;
    }
    if a.phases.is_empty() {
        a.phases = vec!["load".into(), "query".into(), "write".into(), "open".into()];
    }
    a
}

fn n_nodes(n: i64) -> i64 {
    if n < 20_000 { (n / 2).max(100) } else { (n / 5).clamp(20_000, 100_000) }
}

fn n_edges(n: i64) -> i64 {
    2 * n
}

fn open_engine(path: &str) -> Db {
    Db::open(path).unwrap()
}

/// Store pragmas of design §7.1 / §7.2 (identical on both engines).
fn pragmas(e: &dyn Engine, cache_kib: i64) {
    let p = vec![
        "PRAGMA journal_mode = WAL".to_string(),
        "PRAGMA synchronous = FULL".to_string(),
        "PRAGMA foreign_keys = ON".to_string(),
        "PRAGMA temp_store = MEMORY".to_string(),
        format!("PRAGMA cache_size = -{cache_kib}"),
        "PRAGMA busy_timeout = 5000".into(),
        "PRAGMA trusted_schema = OFF".into(),
        "PRAGMA wal_autocheckpoint = 1000".into(),
        "PRAGMA journal_size_limit = 67108864".into(),
        format!("PRAGMA mmap_size = {}", std::env::var("SPIKE_MMAP").unwrap_or_else(|_| "67108864".into())),
    ];
    for s in p {
        if let Err(err) = e.query(&s, &[]) {
            eprintln!("[pragma] {s}: {err}");
        }
    }
}

struct Report {
    n: i64,
    tag: String,
    json: serde_json::Map<String, serde_json::Value>,
    lines: Vec<String>,
}

impl Report {
    fn put(&mut self, key: &str, v: serde_json::Value) {
        println!("{key}: {v}");
        self.json.insert(key.to_string(), v);
    }
    fn line(&mut self, s: String) {
        println!("{s}");
        self.lines.push(s);
    }
    fn save(&self, out: &str) {
        std::fs::create_dir_all(out).unwrap();
        let suffix = if self.tag.is_empty() { String::new() } else { format!("_{}", self.tag) };
        let path = format!("{out}/bench_{}_{}{suffix}.json", ENGINE, self.n);
        let mut base: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        for (k, v) in &self.json {
            base.insert(k.clone(), v.clone());
        }
        std::fs::write(&path, serde_json::to_string_pretty(&base).unwrap()).unwrap();
        let mut txt = std::fs::OpenOptions::new().create(true).append(true).open(format!("{out}/bench_{}_{}{suffix}.log", ENGINE, self.n)).unwrap();
        use std::io::Write;
        for l in &self.lines {
            writeln!(txt, "{l}").unwrap();
        }
    }
}

fn quiet(r: &mut Report, what: &str) {
    let l = wait_for_quiet(MAX_LOAD, what);
    r.json.insert(format!("load1_before_{what}"), serde_json::json!(l));
}

fn main() {
    let a = args();
    std::fs::create_dir_all(&a.dir).unwrap();
    // --db: run on a given file (the 1M runs use one file written by SQLite for both engines).
    let path = a.db.clone().unwrap_or_else(|| format!("{}/{}_{}.db", a.dir, ENGINE, a.n));
    let mut r = Report { n: a.n, tag: a.tag.clone(), json: Default::default(), lines: vec![] };
    r.put("engine", serde_json::json!(engine_version()));
    r.put("cpu", serde_json::json!(cpu_model()));
    r.put("cores", serde_json::json!(std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0)));
    let g = Gen::new(n_nodes(a.n));

    if a.phases.iter().any(|p| p == "load") {
        if a.rebuild || !std::path::Path::new(&path).exists() {
            remove_db(&path);
            load(&a, &path, &g, &mut r);
        } else {
            println!("[load] {path} exists; skipping (use --rebuild)");
        }
    }
    let terms = terms(&a, &g);
    if a.phases.iter().any(|p| p == "query") {
        query(&a, &path, &g, &terms, &mut r, "");
    }
    if a.phases.iter().any(|p| p == "write") {
        write(&a, &path, &g, &terms, &mut r);
    }
    if a.phases.iter().any(|p| p == "open") {
        open_cost(&a, &path, &terms, &mut r);
    }
    if a.phases.iter().any(|p| p == "fleet") {
        fleet(&a, &path, &g, &terms, &mut r);
    }
    r.save(&a.out);
}

// -------------------------------------------------------------------------------------------------
// Load
// -------------------------------------------------------------------------------------------------

const INS_MEMORY: &str = "INSERT INTO memories (rid, id, ref, authority, kind, origin, trust, status, retired_reason, stage, tier, text, text_hash, search_extra, subject_rid, predicate, object_rid, trajectory_id, valid_from, valid_to, recorded_at, retired_at, salience, valence, created_by) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,'agentic-org:office')";
const INS_MENTION: &str = "INSERT INTO mentions (node_rid, memory_rid, role, at, salience, class, current, sensitive) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)";
const INS_VECTOR: &str = "INSERT INTO memory_vectors (rid, space_id, memory_rid, vec, code) VALUES (?1, 1, ?1, ?2, ?3)";
const INS_EVENT: &str = "INSERT INTO memory_events (at, kind, subject, data) VALUES (?1, 1, ?2, '{}')";

const MEM_COLS: &str = "rid, id, ref, authority, kind, origin, trust, status, retired_reason, stage, tier, text, text_hash, search_extra, subject_rid, predicate, object_rid, trajectory_id, valid_from, valid_to, recorded_at, retired_at, salience, valence, created_by";

fn ins_memories_multi(k: usize) -> String {
    let mut sql = format!("INSERT INTO memories ({MEM_COLS}) VALUES ");
    for i in 0..k {
        if i > 0 {
            sql.push(',');
        }
        sql.push('(');
        for j in 0..24 {
            sql.push_str(&format!("?{},", i * 24 + j + 1));
        }
        sql.push_str("'agentic-org:office')");
    }
    sql
}

fn insert_memories_multi(e: &dyn Engine, ms: &[Memory]) -> R<()> {
    let params: Vec<V> = ms.iter().flat_map(memory_params).collect();
    e.exec(&ins_memories_multi(ms.len()), &params)?;
    Ok(())
}

fn class_of(m: &Memory) -> i64 {
    if m.authority == 4 { 4 } else if m.authority == 1 { 3 } else if m.kind == 2 || m.kind == 4 { 1 } else { 2 }
}

fn memory_params(m: &Memory) -> Vec<V> {
    vec![
        V::I(m.rid), V::T(m.id.clone()), V::T(m.refs.clone()), V::I(m.authority), V::I(m.kind), V::I(m.origin), V::I(m.trust),
        V::I(m.status), m.retired_reason.map(|s| s.to_string()).into(), V::I(m.stage), V::I(m.tier), V::T(m.text.clone()),
        V::I(m.text_hash), V::T(m.search_extra.clone()), m.subject_rid.into(), m.predicate.map(|s| s.to_string()).into(),
        m.object_rid.into(), m.trajectory_id.clone().into(), V::I(m.valid_from), m.valid_to.into(), V::I(m.recorded_at),
        m.retired_at.into(), V::F(m.salience), V::F(m.valence),
    ]
}

/// The canonical "remember" acknowledgement write: the memory row (FTS5 maintained by trigger in the
/// same transaction) plus its outbox event.
fn insert_ack(e: &dyn Engine, m: &Memory) -> R<()> {
    e.exec(INS_MEMORY, &memory_params(m))?;
    e.exec(INS_EVENT, &[V::I(m.recorded_at), V::T(format!("m:{}", m.id))])?;
    Ok(())
}

/// The encode/link pipeline write for one memory: canonical vector + bit code, and mentions.
fn insert_pipeline(e: &dyn Engine, g: &Gen, m: &Memory) -> R<()> {
    let v = g.vector(m.rid);
    e.exec(INS_VECTOR, &[V::I(m.rid), V::B(f32_blob(&v)), V::B(bit_code(&v))])?;
    let current = if (2..=4).contains(&m.status) { 1 } else { 0 };
    for (node, role) in &m.mentions {
        e.exec(INS_MENTION, &[V::I(*node), V::I(m.rid), V::I(*role), V::I(m.valid_from), V::F(m.salience), V::I(class_of(m)), V::I(current)])?;
    }
    Ok(())
}

fn load(a: &Args, path: &str, g: &Gen, r: &mut Report) {
    quiet(r, "load");
    let t_all = Instant::now();
    let e = open_engine(path);
    pragmas(&e, 32 * 1024);
    e.batch(include_str!("../../sql/bench.sql")).unwrap();
    e.batch("PRAGMA application_id = 1095583053; PRAGMA user_version = 1;").unwrap();
    e.batch("INSERT INTO store_meta VALUES ('schema_version','1'),('store_id','0193-spike'),('agent_id','local:bench'),('active_space','1');\
             INSERT INTO embedding_spaces (id, name, model, weights_hash, dims, pooling, max_tokens, hot_format, state, created_at) VALUES (1, 'granite/384', 'granite', 'x', 384, 'cls', 512, 'f32', 'active', 0);").unwrap();

    let nn = n_nodes(a.n);
    let t = Instant::now();
    e.batch("BEGIN").unwrap();
    let mut rid = 1;
    while rid <= nn {
        let end = (rid + 99).min(nn);
        let mut sql = String::from("INSERT INTO nodes (rid, id, ref, name, name_key, disambig, kind, is_self, trust, created_at, updated_at) VALUES ");
        let mut p = vec![];
        let mut names_rows = vec![];
        for (j, k) in (rid..=end).enumerate() {
            let nd = node(k);
            let id = format!("0194{:028x}", k);
            if j > 0 {
                sql.push(',');
            }
            let b = j * 6;
            sql.push_str(&format!("(?{}, ?{}, ?{}, ?{}, ?{}, '', ?{}, 0, 2, {T0}, {T0})", b + 1, b + 2, b + 3, b + 4, b + 5, b + 6));
            p.extend([V::I(k), V::T(id.clone()), V::T(format!("n-{}", &id[id.len() - 10..])), V::T(nd.name.clone()), V::T(nd.name_key.clone()), V::T(nd.kind.into())]);
            let mut names = vec![nd.name.clone()];
            for (_, al) in &nd.aliases {
                names.push(al.clone());
            }
            names_rows.push((k, names.join(" ")));
        }
        e.exec(&sql, &p).unwrap();
        for (k, names) in names_rows {
            e.exec("INSERT INTO node_names (rowid, names) VALUES (?1, ?2)", &[V::I(k), V::T(names)]).unwrap();
        }
        rid = end + 1;
        if rid % 10_000 == 1 {
            e.batch("COMMIT; BEGIN").unwrap();
        }
    }
    e.batch("COMMIT").unwrap();
    e.batch("BEGIN").unwrap();
    for k in 1..=nn {
        for (key, al) in &node(k).aliases {
            e.exec("INSERT OR IGNORE INTO node_aliases (alias_key, node_rid, alias) VALUES (?1, ?2, ?3)", &[V::T(key.clone()), V::I(k), V::T(al.clone())]).unwrap();
        }
    }
    e.batch("COMMIT").unwrap();
    let nodes_s = t.elapsed().as_secs_f64();
    r.line(format!("[load] {nn} nodes + aliases (+ trigram name index) in {nodes_s:.1} s"));

    let t = Instant::now();
    let mut t_mem = Duration::ZERO;
    let mut t_pipe = Duration::ZERO;
    let batch = 1000;
    let mut rid = 1;
    while rid <= a.n {
        let end = (rid + batch - 1).min(a.n);
        let ms: Vec<Memory> = (rid..=end).map(|k| g.memory(k)).collect();
        e.batch("BEGIN").unwrap();
        let t1 = Instant::now();
        for chunk in ms.chunks(100) {
            insert_memories_multi(&e, chunk).unwrap();
        }
        t_mem += t1.elapsed();
        let t2 = Instant::now();
        for m in &ms {
            insert_pipeline(&e, g, m).unwrap();
        }
        t_pipe += t2.elapsed();
        e.batch("COMMIT").unwrap();
        rid = end + 1;
        if (end % 100_000) == 0 || end == a.n {
            println!("[load] {end} memories, {:.0} s elapsed (memories+FTS5 {:.0} s, vectors+mentions {:.0} s)", t.elapsed().as_secs_f64(), t_mem.as_secs_f64(), t_pipe.as_secs_f64());
        }
    }
    let mem_s = t.elapsed().as_secs_f64();
    r.line(format!("[load] {} memories in {mem_s:.1} s ({:.0} memories/s incl. FTS5, vector + code row, mentions; 100 memories per INSERT); memory rows+FTS5 {:.1} s, vectors+mentions {:.1} s",
        a.n, a.n as f64 / mem_s, t_mem.as_secs_f64(), t_pipe.as_secs_f64()));

    let ne = n_edges(a.n);
    let t = Instant::now();
    e.batch("BEGIN").unwrap();
    for rid in 1..=ne {
        let ed = g.edge(rid, a.n);
        e.exec("INSERT INTO edges (rid, memory_rid, subject_rid, predicate, object_rid, valid_from, valid_to, trust, status) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            &[V::I(ed.rid), V::I(ed.memory_rid), V::I(ed.subject_rid), V::T(ed.predicate.into()), V::I(ed.object_rid), V::I(ed.valid_from), ed.valid_to.into(), V::I(ed.trust), V::I(ed.status)]).unwrap();
        if rid % 10_000 == 0 {
            e.batch("COMMIT; BEGIN").unwrap();
        }
    }
    e.batch("COMMIT").unwrap();
    let edges_s = t.elapsed().as_secs_f64();
    r.line(format!("[load] {ne} edges in {edges_s:.1} s ({:.0}/s)", ne as f64 / edges_s));

    let wal_before = file_size(&format!("{path}-wal"));
    let (_, ck) = time(|| e.query("PRAGMA wal_checkpoint(TRUNCATE)", &[]));
    let counts = e.query("SELECT (SELECT count(*) FROM memories), (SELECT count(*) FROM mentions), (SELECT count(*) FROM edges), (SELECT count(*) FROM nodes), (SELECT count(*) FROM node_aliases), (SELECT count(*) FROM memory_vectors)", &[]).unwrap();
    let page_size = e.one("PRAGMA page_size", &[]).map(|v| v.i()).unwrap_or(0);
    drop(e);
    r.put("load", serde_json::json!({
        "nodes": nn, "edges": ne, "memories": a.n,
        "nodes_s": nodes_s, "memories_s": mem_s, "memories_per_s": a.n as f64 / mem_s,
        "memory_rows_lexical_s": t_mem.as_secs_f64(), "vectors_mentions_s": t_pipe.as_secs_f64(),
        "edges_s": edges_s, "total_s": t_all.elapsed().as_secs_f64(),
        "wal_bytes_before_checkpoint": wal_before, "checkpoint_truncate_ms": ck.as_secs_f64() * 1e3,
        "db_bytes": file_size(path), "wal_bytes_after": file_size(&format!("{path}-wal")),
        "page_size": page_size,
        "counts(memories,mentions,edges,nodes,aliases,vectors)": counts.first().map(|row| row.iter().map(|v| v.i()).collect::<Vec<_>>()),
    }));
}

// -------------------------------------------------------------------------------------------------
// Terms for lexical queries (document frequency over text + search_extra), shared by both engines
// -------------------------------------------------------------------------------------------------

struct Terms {
    frequent: Vec<(String, u32)>,
    rare: Vec<(String, u32)>,
}

fn terms(a: &Args, g: &Gen) -> Terms {
    let path = format!("{}/terms_{}.json", a.out, a.n);
    if let Ok(s) = std::fs::read_to_string(&path) {
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        let read = |k: &str| v[k].as_array().unwrap().iter().map(|x| (x[0].as_str().unwrap().to_string(), x[1].as_u64().unwrap() as u32)).collect();
        return Terms { frequent: read("frequent"), rare: read("rare") };
    }
    let vocab: HashMap<String, usize> = (0..VOCAB).map(|i| (word(i), i)).collect();
    let mut df = vec![0u32; VOCAB];
    let mut seen = HashSet::new();
    for rid in 1..=a.n {
        let m = g.memory(rid);
        seen.clear();
        for tok in m.text.split(' ').chain(m.search_extra.split(' ')) {
            if let Some(&i) = vocab.get(tok) {
                if seen.insert(i) {
                    df[i] += 1;
                }
            }
        }
    }
    let target_f = (a.n as f64 * 0.10) as i64;
    let mut idx: Vec<usize> = (0..VOCAB).collect();
    idx.sort_by_key(|&i| (df[i] as i64 - target_f).abs());
    let frequent: Vec<(String, u32)> = idx.iter().take(20).map(|&i| (word(i), df[i])).collect();
    idx.sort_by_key(|&i| if df[i] == 0 { i64::MAX } else { (df[i] as i64 - 10).abs() });
    let rare: Vec<(String, u32)> = idx.iter().take(20).map(|&i| (word(i), df[i])).collect();
    std::fs::create_dir_all(&a.out).unwrap();
    std::fs::write(&path, serde_json::to_string_pretty(&serde_json::json!({"frequent": frequent, "rare": rare})).unwrap()).unwrap();
    Terms { frequent, rare }
}

// -------------------------------------------------------------------------------------------------
// Queries (identical SQL on both engines)
// -------------------------------------------------------------------------------------------------

/// Design H16 shape: top 4×limit by BM25 inside the FTS subquery, then join and filter.
const FTS_DESIGN: &str = "SELECT m.rid FROM (SELECT rowid, rank FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rank LIMIT 200) f \
     JOIN memories m ON m.rid = f.rowid WHERE m.status IN (2,3,4) AND (m.valid_to IS NULL OR m.valid_to > ?2) ORDER BY f.rank LIMIT 50";
const FTS_SINGLE: &str = "SELECT m.rid FROM memory_fts f JOIN memories m ON m.rid = f.rowid WHERE memory_fts MATCH ?1 AND m.status IN (2,3,4) AND (m.valid_to IS NULL OR m.valid_to > ?2) ORDER BY f.rank LIMIT 50";
const FTS_COUNT: &str = "SELECT count(*) FROM memory_fts WHERE memory_fts MATCH ?1";
/// AM-ADR-47 frequent-only shape: the newest 2,000 matches in rowid order, then BM25 for those only.
const FTS_WINDOW: &str = "SELECT rowid, bm25(memory_fts) FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rowid DESC LIMIT 2000";

fn fts_two_step(e: &dyn Engine, term: &str) -> Vec<i64> {
    let rids: Vec<i64> = e.query("SELECT rowid FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rank LIMIT 200", &[V::T(term.to_string())]).unwrap().iter().map(|r| r[0].i()).collect();
    if rids.is_empty() {
        return rids;
    }
    let list = rids.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
    let rows = e.query(&format!("SELECT rid FROM memories WHERE rid IN ({list}) AND status IN (2,3,4) AND (valid_to IS NULL OR valid_to > ?1)"), &[V::I(NOW)]).unwrap();
    let ok: HashSet<i64> = rows.iter().map(|r| r[0].i()).collect();
    rids.into_iter().filter(|r| ok.contains(r)).take(50).collect()
}

const H1: &str = "SELECT rid FROM nodes WHERE name_key = ?1 AND disambig = '' AND merged_into IS NULL";
const H2: &str = "SELECT node_rid FROM node_aliases WHERE alias_key = ?1";
const H5: &str = "SELECT object_rid, trust, status FROM edges WHERE subject_rid = ?1 AND subject_rid IS NOT NULL AND predicate = ?2 AND status IN (2,3,4) AND (valid_to IS NULL OR valid_to > ?3) AND valid_from <= ?3 LIMIT 32";
const H6: &str = "SELECT subject_rid, trust, status FROM edges WHERE object_rid = ?1 AND object_rid IS NOT NULL AND predicate = ?2 AND status IN (2,3,4) AND (valid_to IS NULL OR valid_to > ?3) AND valid_from <= ?3 LIMIT 32";
const H7_OUT1: &str = "SELECT object_rid FROM edges WHERE subject_rid = ?1 AND subject_rid IS NOT NULL AND status IN (2,3,4) AND (valid_to IS NULL OR valid_to > ?2) AND valid_from <= ?2 LIMIT 32";
const H7_IN1: &str = "SELECT subject_rid FROM edges WHERE object_rid = ?1 AND object_rid IS NOT NULL AND status IN (2,3,4) AND (valid_to IS NULL OR valid_to > ?2) AND valid_from <= ?2 LIMIT 32";
const H8: &str = "SELECT memory_rid, at FROM mentions WHERE node_rid = ?1 AND current = 1 ORDER BY at DESC LIMIT 20";
const H11: &str = "SELECT rid FROM memories WHERE status IN (1,2,3,4) ORDER BY recorded_at DESC LIMIT 50";

fn h7_hop2(list: &str) -> (String, String) {
    (
        format!("SELECT subject_rid, object_rid FROM edges WHERE subject_rid IN ({list}) AND subject_rid IS NOT NULL AND status IN (2,3,4) AND (valid_to IS NULL OR valid_to > ?1) AND valid_from <= ?1 LIMIT 2000"),
        format!("SELECT subject_rid, object_rid FROM edges WHERE object_rid IN ({list}) AND object_rid IS NOT NULL AND status IN (2,3,4) AND (valid_to IS NULL OR valid_to > ?1) AND valid_from <= ?1 LIMIT 2000"),
    )
}

fn eqp(e: &dyn Engine, sql: &str, p: &[V]) -> String {
    match e.query(&format!("EXPLAIN QUERY PLAN {sql}"), p) {
        Ok(rows) => rows.iter().map(|r| r.last().map(|v| v.t()).unwrap_or_default()).collect::<Vec<_>>().join(" / "),
        Err(err) => format!("EQP error: {err}"),
    }
}

fn bench_q(warm: usize, n: usize, mut f: impl FnMut(usize)) -> Stats {
    for i in 0..warm {
        f(i);
    }
    let mut s = Vec::with_capacity(n);
    for i in 0..n {
        let t = Instant::now();
        f(warm + i);
        s.push(t.elapsed());
    }
    stats(&mut s)
}

/// Exact rerank of candidate rids by the memory_vectors primary key, cosine computed in the core
/// (no SQL vector functions: sqlite-vec is gone from the design).
fn rerank_pk(e: &dyn Engine, rids: &[i64], q: &[f32], k: usize) -> Vec<i64> {
    let list = rids.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
    let rows = e.query(&format!("SELECT rid, vec FROM memory_vectors WHERE rid IN ({list})"), &[]).unwrap();
    let mut d: Vec<(f32, i64)> = rows.iter().map(|r| match &r[1] { V::B(b) => (-dot(&blob_f32(b), q), r[0].i()), _ => (0.0, r[0].i()) }).collect();
    d.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    d.into_iter().take(k).map(|x| x.1).collect()
}

fn query(a: &Args, path: &str, g: &Gen, terms: &Terms, r: &mut Report, suffix: &str) {
    let e = open_engine(path);
    pragmas(&e, 32 * 1024);
    let big = a.n >= 500_000;
    let mut plans = serde_json::Map::new();
    let mut res = serde_json::Map::new();
    let rss0 = rss_kib();

    // ---- Lexical (FTS5) ----
    plans.insert("fts_design".into(), eqp(&e, FTS_DESIGN, &[V::T(terms.rare[0].0.clone()), V::I(NOW)]).into());
    plans.insert("fts_single".into(), eqp(&e, FTS_SINGLE, &[V::T(terms.rare[0].0.clone()), V::I(NOW)]).into());
    let counts_f: Vec<i64> = terms.frequent.iter().take(3).map(|t| e.one(FTS_COUNT, &[V::T(t.0.clone())]).map(|v| v.i()).unwrap_or(-1)).collect();
    let counts_r: Vec<i64> = terms.rare.iter().take(3).map(|t| e.one(FTS_COUNT, &[V::T(t.0.clone())]).map(|v| v.i()).unwrap_or(-1)).collect();
    res.insert("fts_match_counts_frequent(engine vs generator df)".into(), serde_json::json!(terms.frequent.iter().take(3).zip(&counts_f).map(|(t, c)| format!("{}: {} vs {}", t.0, c, t.1)).collect::<Vec<_>>()));
    res.insert("fts_match_counts_rare(engine vs generator df)".into(), serde_json::json!(terms.rare.iter().take(3).zip(&counts_r).map(|(t, c)| format!("{}: {} vs {}", t.0, c, t.1)).collect::<Vec<_>>()));
    for label in ["fts_design", "fts_single", "fts_two_step"] {
        let sql = if label == "fts_design" { FTS_DESIGN } else { FTS_SINGLE };
        quiet(r, &format!("{label}{suffix}"));
        let mut n_hits = 0;
        let sf = bench_q(20, 300, |i| {
            let t = &terms.frequent[i % terms.frequent.len()].0;
            n_hits = if label == "fts_two_step" { fts_two_step(&e, t).len() } else { e.query(sql, &[V::T(t.clone()), V::I(NOW)]).unwrap().len() };
        });
        let sr = bench_q(20, 300, |i| {
            let t = &terms.rare[i % terms.rare.len()].0;
            if label == "fts_two_step" { fts_two_step(&e, t); } else { e.query(sql, &[V::T(t.clone()), V::I(NOW)]).unwrap(); }
        });
        r.line(format!("[query{suffix}] {label} frequent: {} (hits {n_hits}) | rare: {}", sf.ms(), sr.ms()));
        res.insert(format!("{label}_frequent"), sf.json());
        res.insert(format!("{label}_rare"), sr.json());
    }
    {
        let sw = bench_q(10, 200, |i| {
            let t = &terms.frequent[i % terms.frequent.len()].0;
            e.query(FTS_WINDOW, &[V::T(t.clone())]).unwrap();
        });
        r.line(format!("[query{suffix}] fts_window (AM-ADR-47 frequent-only: newest 2,000 matches + bm25) frequent: {}", sw.ms()));
        res.insert("fts_window_frequent".into(), sw.json());
    }
    res.insert("rss_kib_after_fts".into(), serde_json::json!(rss_kib()));
    if !suffix.is_empty() {
        r.put(&format!("query{suffix}"), serde_json::Value::Object(res));
        return;
    }

    // ---- Vectors: core-resident binary codes + PK rerank (AM-ADR-48) ----
    let ((rids, codes), load_t) = time(|| {
        let rows = e.query("SELECT memory_rid, code FROM memory_vectors", &[]).unwrap();
        let mut rids = Vec::with_capacity(rows.len());
        let mut codes: Vec<u64> = Vec::with_capacity(rows.len() * 6);
        for r in rows {
            rids.push(r[0].i());
            if let V::B(b) = &r[1] {
                for c in b.chunks(8) {
                    let mut w = [0u8; 8];
                    w[..c.len()].copy_from_slice(c);
                    codes.push(u64::from_le_bytes(w));
                }
            }
        }
        (rids, codes)
    });
    quiet(r, "vec_core");
    let (vw, vn) = if big { (3, 60) } else { (5, 200) };
    let mut scan_only = vec![];
    let s = bench_q(vw, vn, |i| {
        let qv = g.query_vector(i as i64);
        let t = Instant::now();
        let top = hamming_topk(&codes, 6, &code_words(&qv), 400);
        scan_only.push(t.elapsed());
        let cands: Vec<i64> = top.iter().map(|&k| rids[k as usize]).collect();
        rerank_pk(&e, &cands, &qv, 50);
    });
    let so = stats(&mut scan_only[vw.min(scan_only.len())..].to_vec());
    r.line(format!("[query] core-resident binary codes top-400 + PK rerank top-50 (cosine in the core): {} (scan alone {}; loading {} codes {:.0} ms)", s.ms(), so.ms(), rids.len(), load_t.as_secs_f64() * 1e3));
    res.insert("vec_core_bits400_rerank50".into(), s.json());
    res.insert("vec_core_bits_scan_only".into(), so.json());
    res.insert("vec_core_bits_load_ms".into(), serde_json::json!(load_t.as_secs_f64() * 1e3));
    {
        let cands: Vec<i64> = (0..400).map(|k| 1 + (k * 2_477) % a.n).collect();
        let q = g.query_vector(0);
        let s1 = bench_q(5, 100, |_| { rerank_pk(&e, &cands, &q, 50); });
        r.line(format!("[query] rerank 400 rows by PK (fetch blobs + cosine in the core): {}", s1.ms()));
        res.insert("rerank400_pk".into(), s1.json());
    }
    drop(codes);
    drop(rids);
    res.insert("rss_kib_after_vectors".into(), serde_json::json!(rss_kib()));

    // ---- Entities ----
    let nn = n_nodes(a.n);
    let mut rng = Rng::new(7);
    let keys: Vec<(String, String)> = (0..400).map(|_| {
        let nd = node(1 + rng.below(nn as u64) as i64);
        (nd.name_key.clone(), nd.aliases[0].0.clone())
    }).collect();
    plans.insert("H1".into(), eqp(&e, H1, &[V::T(keys[0].0.clone())]).into());
    plans.insert("H2".into(), eqp(&e, H2, &[V::T(keys[0].1.clone())]).into());
    quiet(r, "entities");
    let s1 = bench_q(50, 2000, |i| { assert_eq!(e.query(H1, &[V::T(keys[i % 400].0.clone())]).unwrap().len(), 1); });
    let s2 = bench_q(50, 2000, |i| { assert!(!e.query(H2, &[V::T(keys[i % 400].1.clone())]).unwrap().is_empty()); });
    r.line(format!("[query] H1 name_key: {} | H2 alias: {}", s1.ms(), s2.ms()));
    res.insert("H1_name_key".into(), s1.json());
    res.insert("H2_alias".into(), s2.json());

    // ---- Graph ----
    let ne = n_edges(a.n);
    let mut probes = vec![];
    let mut rng = Rng::new(11);
    while probes.len() < 400 {
        let ed = g.edge(1 + rng.below(ne as u64) as i64, a.n);
        if (2..=4).contains(&ed.status) && ed.valid_to.is_none() {
            probes.push(ed);
        }
    }
    plans.insert("H5".into(), eqp(&e, H5, &[V::I(1), V::T("OWNS".into()), V::I(NOW)]).into());
    plans.insert("H6".into(), eqp(&e, H6, &[V::I(1), V::T("OWNS".into()), V::I(NOW)]).into());
    plans.insert("H8".into(), eqp(&e, H8, &[V::I(1)]).into());
    plans.insert("H11".into(), eqp(&e, H11, &[]).into());
    quiet(r, "graph");
    let s5 = bench_q(50, 2000, |i| { let p = &probes[i % 400]; assert!(!e.query(H5, &[V::I(p.subject_rid), V::T(p.predicate.into()), V::I(NOW)]).unwrap().is_empty()); });
    let s6 = bench_q(50, 2000, |i| { let p = &probes[i % 400]; assert!(!e.query(H6, &[V::I(p.object_rid), V::T(p.predicate.into()), V::I(NOW)]).unwrap().is_empty()); });
    let s5h = bench_q(20, 500, |i| { e.query(H5, &[V::I(1 + (i % 10) as i64), V::T(PREDICATES[i % PREDICATES.len()].into()), V::I(NOW)]).unwrap(); });
    r.line(format!("[query] H5 out-edges+predicate: {} | hub nodes: {} | H6 in-edges+predicate: {}", s5.ms(), s5h.ms(), s6.ms()));
    res.insert("H5_out_pred".into(), s5.json());
    res.insert("H5_out_pred_hubs".into(), s5h.json());
    res.insert("H6_in_pred".into(), s6.json());
    let mut visits = 0usize;
    let s7 = bench_q(20, 500, |i| {
        let seed = if i % 2 == 0 { 1 + (i % 50) as i64 } else { probes[i % 400].subject_rid };
        let mut nb: Vec<i64> = e.query(H7_OUT1, &[V::I(seed), V::I(NOW)]).unwrap().iter().map(|r| r[0].i()).collect();
        nb.extend(e.query(H7_IN1, &[V::I(seed), V::I(NOW)]).unwrap().iter().map(|r| r[0].i()));
        nb.sort();
        nb.dedup();
        nb.truncate(64);
        if nb.is_empty() {
            return;
        }
        let list = nb.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
        let (o, inn) = h7_hop2(&list);
        visits = nb.len() + e.query(&o, &[V::I(NOW)]).unwrap().len() + e.query(&inn, &[V::I(NOW)]).unwrap().len();
    });
    plans.insert("H7_hop2_out".into(), eqp(&e, &h7_hop2("1,2,3").0, &[V::I(NOW)]).into());
    r.line(format!("[query] H7 depth-2 (out+in, ≤64 nodes, IN lists): {} (last visits {visits})", s7.ms()));
    res.insert("H7_depth2".into(), s7.json());
    let s8 = bench_q(50, 2000, |i| { e.query(H8, &[V::I(1 + (i % 2000) as i64)]).unwrap(); });
    let s11 = bench_q(50, 1000, |_| { assert_eq!(e.query(H11, &[]).unwrap().len(), 50); });
    r.line(format!("[query] H8 entity recent mentions: {} | H11 recent memories: {}", s8.ms(), s11.ms()));
    res.insert("H8_mentions_recent".into(), s8.json());
    res.insert("H11_recent".into(), s11.json());
    let s = bench_q(20, 500, |i| {
        let list = (0..50).map(|k| (1 + ((i * 7919 + k * 104_729) as i64 % a.n)).to_string()).collect::<Vec<_>>().join(",");
        e.query(&format!("SELECT rid, text, status, salience, valid_from FROM memories WHERE rid IN ({list})"), &[]).unwrap();
    });
    r.line(format!("[query] fetch 50 memories by rid: {}", s.ms()));
    res.insert("fetch50_by_rid".into(), s.json());
    res.insert("rss_kib_start".into(), serde_json::json!(rss0));
    res.insert("rss_kib_end".into(), serde_json::json!(rss_kib()));
    r.put("query", serde_json::Value::Object(res));
    r.put("plans", serde_json::Value::Object(plans));
}

// -------------------------------------------------------------------------------------------------
// Writes: ack latency and group commit
// -------------------------------------------------------------------------------------------------

fn fsync_baseline(dir: &str) -> Stats {
    use std::io::Write;
    let p = format!("{dir}/fsync_probe.bin");
    let mut f = std::fs::OpenOptions::new().create(true).write(true).truncate(true).open(&p).unwrap();
    let buf = vec![7u8; 4096];
    let mut s = vec![];
    for _ in 0..200 {
        let t = Instant::now();
        f.write_all(&buf).unwrap();
        f.sync_all().unwrap();
        s.push(t.elapsed());
    }
    let _ = std::fs::remove_file(&p);
    stats(&mut s)
}

fn write(a: &Args, path: &str, g: &Gen, terms: &Terms, r: &mut Report) {
    let e = open_engine(path);
    pragmas(&e, 32 * 1024);
    let mut res = serde_json::Map::new();
    let max_rid = e.one("SELECT max(rid) FROM memories", &[]).unwrap().i();
    let mut next = max_rid + 1;

    quiet(r, "fsync");
    let fs = fsync_baseline(&a.dir);
    r.line(format!("[write] raw 4 KiB write + fsync on this disk: {}", fs.ms()));
    res.insert("raw_fsync_4k".into(), fs.json());

    quiet(r, "ack");
    let s = bench_q(20, 300, |_| {
        let m = g.memory(next);
        next += 1;
        e.batch("BEGIN IMMEDIATE").unwrap();
        insert_ack(&e, &m).unwrap();
        e.batch("COMMIT").unwrap();
    });
    r.line(format!("[write] single-row durable ack (memory + FTS5 + event, 1 txn, FULL): {}", s.ms()));
    res.insert("ack_single_row_full".into(), s.json());

    e.query("PRAGMA synchronous = NORMAL", &[]).unwrap();
    let s = bench_q(20, 300, |_| {
        let m = g.memory(next);
        next += 1;
        e.batch("BEGIN IMMEDIATE").unwrap();
        insert_ack(&e, &m).unwrap();
        e.batch("COMMIT").unwrap();
    });
    e.query("PRAGMA synchronous = FULL", &[]).unwrap();
    r.line(format!("[write] single-row ack with synchronous = NORMAL: {}", s.ms()));
    res.insert("ack_single_row_normal".into(), s.json());

    quiet(r, "group_commit");
    let batches = 50;
    let t = Instant::now();
    let mut per_batch = vec![];
    for _ in 0..batches {
        let tb = Instant::now();
        e.batch("BEGIN IMMEDIATE").unwrap();
        for _ in 0..64 {
            let m = g.memory(next);
            next += 1;
            e.batch("SAVEPOINT op").unwrap();
            insert_ack(&e, &m).unwrap();
            e.batch("RELEASE op").unwrap();
        }
        e.batch("COMMIT").unwrap();
        per_batch.push(tb.elapsed());
    }
    let el = t.elapsed();
    let gc = (batches * 64) as f64 / el.as_secs_f64();
    let sb = stats(&mut per_batch);
    r.line(format!("[write] group commit, 64 acks/txn with savepoints: {gc:.0} acks/s; batch {}", sb.ms()));
    res.insert("group_commit_acks_per_s".into(), serde_json::json!(gc));
    res.insert("group_commit_batch64".into(), sb.json());

    quiet(r, "pipeline_commit");
    let first_new = max_rid + 1;
    let t = Instant::now();
    let mut done = 0;
    let mut rid = first_new;
    while rid < next && done < 3200 {
        e.batch("BEGIN IMMEDIATE").unwrap();
        for _ in 0..64 {
            if rid >= next { break; }
            let m = g.memory(rid);
            e.batch("SAVEPOINT op").unwrap();
            insert_pipeline(&e, g, &m).unwrap();
            e.exec("UPDATE memories SET stage = 1, row_version = row_version + 1 WHERE rid = ?1", &[V::I(rid)]).unwrap();
            e.batch("RELEASE op").unwrap();
            rid += 1;
            done += 1;
        }
        e.batch("COMMIT").unwrap();
    }
    let pc = done as f64 / t.elapsed().as_secs_f64();
    r.line(format!("[write] pipeline group commit (vector + code row, mentions, UPDATE; 64/txn): {pc:.0} ops/s"));
    res.insert("pipeline_ops_per_s".into(), serde_json::json!(pc));

    let m = g.memory(next);
    e.batch("BEGIN IMMEDIATE").unwrap();
    let mut m2 = m;
    m2.text = format!("{} zzuniquetoken{}", m2.text, next);
    insert_ack(&e, &m2).unwrap();
    e.batch("COMMIT").unwrap();
    let found = e.query(FTS_COUNT, &[V::T(format!("zzuniquetoken{next}"))]).unwrap();
    r.line(format!("[write] read-after-write: fresh ack found by FTS5 = {}", found[0][0].i()));
    res.insert("read_after_write_fts_hits".into(), serde_json::json!(found[0][0].i()));
    let (_, ck) = time(|| e.query("PRAGMA wal_checkpoint(TRUNCATE)", &[]));
    res.insert("checkpoint_truncate_ms".into(), serde_json::json!(ck.as_secs_f64() * 1e3));
    res.insert("db_bytes_after_writes".into(), serde_json::json!(file_size(path)));
    drop(e);
    r.put("write", serde_json::Value::Object(res));
    // SPIKE_SKIP_AFTER: skip the FTS re-timing after the small commits (extra 1M write rounds).
    if std::env::var("SPIKE_SKIP_AFTER").is_err() {
        query(a, path, g, terms, r, "_after_small_commits");
    }
}

// -------------------------------------------------------------------------------------------------
// Open cost
// -------------------------------------------------------------------------------------------------

fn open_cost(_a: &Args, path: &str, terms: &Terms, r: &mut Report) {
    let mut res = serde_json::Map::new();
    quiet(r, "open");
    let s = bench_q(5, 100, |_| {
        let e = open_engine(path);
        pragmas(&e, 2048);
        assert_eq!(e.one("SELECT value FROM store_meta WHERE key = 'schema_version'", &[]).unwrap().t(), "1");
        drop(e);
    });
    r.line(format!("[open] open + pragmas + schema check + close: {}", s.ms()));
    res.insert("open_pragmas_query_close".into(), s.json());
    let s = bench_q(2, 30, |i| {
        let e = open_engine(path);
        pragmas(&e, 2048);
        e.query(FTS_DESIGN, &[V::T(terms.rare[i % terms.rare.len()].0.clone()), V::I(NOW)]).unwrap();
        drop(e);
    });
    r.line(format!("[open] open + pragmas + first FTS query (rare term) + close: {}", s.ms()));
    res.insert("open_first_fts_close".into(), s.json());
    let s = bench_q(2, 30, |i| {
        let e = open_engine(path);
        pragmas(&e, 2048);
        e.query(FTS_DESIGN, &[V::T(terms.frequent[i % terms.frequent.len()].0.clone()), V::I(NOW)]).unwrap();
        drop(e);
    });
    r.line(format!("[open] open + pragmas + first FTS query (frequent term) + close: {}", s.ms()));
    res.insert("open_first_fts_frequent_close".into(), s.json());
    let rss0 = rss_kib();
    let e = open_engine(path);
    pragmas(&e, 2048);
    e.one("SELECT value FROM store_meta WHERE key = 'schema_version'", &[]).unwrap();
    let rss1 = rss_kib();
    e.query(FTS_DESIGN, &[V::T(terms.frequent[0].0.clone()), V::I(NOW)]).unwrap();
    let rss2 = rss_kib();
    r.line(format!("[open] RSS: +{} KiB after open, +{} KiB after one frequent-term FTS query (cache_size 2 MiB)", rss1 as i64 - rss0 as i64, rss2 as i64 - rss0 as i64));
    res.insert("rss_kib_delta_open".into(), serde_json::json!(rss1 as i64 - rss0 as i64));
    res.insert("rss_kib_delta_after_fts".into(), serde_json::json!(rss2 as i64 - rss0 as i64));
    drop(e);
    r.put("open", serde_json::Value::Object(res));
}

// -------------------------------------------------------------------------------------------------
// Fleet: many small stores open at once (memory and fds per open store)
// -------------------------------------------------------------------------------------------------

fn fleet(a: &Args, template: &str, g: &Gen, terms: &Terms, r: &mut Report) {
    let fdir = format!("{}/fleet_{}_{}", a.dir, ENGINE, a.n);
    let _ = std::fs::remove_dir_all(&fdir);
    std::fs::create_dir_all(&fdir).unwrap();
    for i in 0..a.stores {
        std::fs::copy(template, format!("{fdir}/s{i}.db")).unwrap();
    }
    quiet(r, "fleet");
    let rss0 = rss_kib();
    let fds0 = open_fds();
    let mut stores = vec![];
    let mut open_t = vec![];
    for i in 0..a.stores {
        let t = Instant::now();
        let e = open_engine(&format!("{fdir}/s{i}.db"));
        pragmas(&e, 2048);
        e.one("SELECT value FROM store_meta WHERE key = 'schema_version'", &[]).unwrap();
        open_t.push(t.elapsed());
        stores.push(e);
    }
    let rss1 = rss_kib();
    let fds1 = open_fds();
    let mut q_t = vec![];
    for (i, e) in stores.iter().enumerate() {
        let t = Instant::now();
        e.query(H1, &[V::T(node(1 + (i as i64 % n_nodes(a.n))).name_key)]).unwrap();
        e.query(FTS_DESIGN, &[V::T(terms.frequent[i % terms.frequent.len()].0.clone()), V::I(NOW)]).unwrap();
        let qv = g.query_vector(i as i64);
        let cands: Vec<i64> = (0..64).map(|k| 1 + (k * 13 + i as i64) % a.n).collect();
        rerank_pk(e, &cands, &qv, 10);
        q_t.push(t.elapsed());
    }
    let rss2 = rss_kib();
    let k = a.stores as f64;
    let os = stats(&mut open_t);
    let qs = stats(&mut q_t);
    r.line(format!("[fleet] {} stores of {} memories ({} B each): open {}; first H1+FTS+vector fetch per store {}", a.stores, a.n, file_size(template), os.ms(), qs.ms()));
    r.line(format!("[fleet] RSS per open store: {:.0} KiB after open, {:.0} KiB after one H1 + FTS + vector fetch; fds per store {:.1}",
        (rss1 - rss0) as f64 / k, (rss2 - rss0) as f64 / k, (fds1 - fds0) as f64 / k));
    drop(stores);
    let rss3 = rss_kib();
    r.line(format!("[fleet] RSS after closing all: {} KiB (start {} KiB)", rss3, rss0));
    r.put("fleet", serde_json::json!({
        "stores": a.stores, "memories_per_store": a.n, "file_bytes": file_size(template),
        "open": os.json(), "first_queries": qs.json(),
        "rss_kib_per_store_open": (rss1 - rss0) as f64 / k, "rss_kib_per_store_after_queries": (rss2 - rss0) as f64 / k,
        "fds_per_store": (fds1 - fds0) as f64 / k, "rss_kib_start": rss0, "rss_kib_after_close": rss3,
    }));
    let _ = std::fs::remove_dir_all(&fdir);
}
