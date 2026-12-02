//! Same workload on Turso and on the baseline (rusqlite bundled + FTS5 + sqlite-vec).
//!
//! Usage: bench --engine turso|sqlite --n 100000 [--dir data/bench] [--out out]
//!              [--phases load,query,write,open] [--rebuild]
//!
//! Phases:
//!   load   create the schema and bulk-load n memories (+ vectors, mentions), n/5 or n/10 nodes,
//!          2n edges; batches of 1,000 memories per transaction, synchronous = FULL
//!   query  hot-query timings (FTS frequent/rare, vector exact top-50, binary + rerank, H1, H2,
//!          H5, H6, H7, H8, H11), with EXPLAIN QUERY PLAN for each shape
//!   write  single-row durable ack latency, group-commit throughput (64 ops per transaction with a
//!          savepoint per op), pipeline-op group commit; then FTS re-timed after the small commits
//!   open   open cost (open + pragmas + first query + close), open + first FTS query, RSS per store
//! Every timed section first waits for the 1-minute load average to drop below 1.5.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use turso_spike::*;

const NOW: i64 = T0 + 2_000_000_000;
const MAX_LOAD: f64 = 1.5;

struct Args {
    engine: String,
    n: i64,
    dir: String,
    out: String,
    phases: Vec<String>,
    rebuild: bool,
    stores: usize,
}

fn args() -> Args {
    let mut a = Args { engine: "turso".into(), n: 100_000, dir: "data/bench".into(), out: "out".into(), phases: vec![], rebuild: false, stores: 256 };
    let v: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < v.len() {
        match v[i].as_str() {
            "--engine" => { a.engine = v[i + 1].clone(); i += 1; }
            "--n" => { a.n = v[i + 1].replace('_', "").parse().unwrap(); i += 1; }
            "--dir" => { a.dir = v[i + 1].clone(); i += 1; }
            "--out" => { a.out = v[i + 1].clone(); i += 1; }
            "--phases" => { a.phases = v[i + 1].split(',').map(|s| s.to_string()).collect(); i += 1; }
            "--rebuild" => a.rebuild = true,
            "--stores" => { a.stores = v[i + 1].parse().unwrap(); i += 1; }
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

fn is_turso(e: &str) -> bool {
    e == "turso"
}

fn open_engine(engine: &str, path: &str) -> Box<dyn Engine> {
    if is_turso(engine) {
        Box::new(TursoEngine::open(path, &TursoOpts::bench()).unwrap())
    } else {
        Box::new(SqliteEngine::open(path).unwrap())
    }
}

/// Store pragmas of design §7.1 / §7.2 as far as each engine supports them.
fn pragmas(e: &dyn Engine, turso: bool, cache_kib: i64) {
    let mut p = vec![
        "PRAGMA journal_mode = WAL".to_string(),
        "PRAGMA synchronous = FULL".to_string(),
        "PRAGMA foreign_keys = ON".to_string(),
        "PRAGMA temp_store = MEMORY".to_string(),
        format!("PRAGMA cache_size = -{cache_kib}"),
    ];
    if !turso {
        p.push("PRAGMA busy_timeout = 5000".into());
        p.push("PRAGMA trusted_schema = OFF".into());
        p.push("PRAGMA wal_autocheckpoint = 1000".into());
        p.push("PRAGMA journal_size_limit = 67108864".into());
        p.push("PRAGMA mmap_size = 67108864".into());
    }
    for s in p {
        // `PRAGMA journal_mode` returns a row; run through query().
        if let Err(err) = e.query(&s, &[]) {
            eprintln!("[pragma] {s}: {err}");
        }
    }
}

struct Report {
    engine: String,
    n: i64,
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
        let path = format!("{out}/bench_{}_{}.json", self.engine, self.n);
        // Merge with an earlier run's phases.
        let mut base: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        for (k, v) in &self.json {
            base.insert(k.clone(), v.clone());
        }
        std::fs::write(&path, serde_json::to_string_pretty(&base).unwrap()).unwrap();
        let mut txt = std::fs::OpenOptions::new().create(true).append(true).open(format!("{out}/bench_{}_{}.log", self.engine, self.n)).unwrap();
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
    let turso = is_turso(&a.engine);
    let path = format!("{}/{}_{}.db", a.dir, a.engine, a.n);
    let mut r = Report { engine: a.engine.clone(), n: a.n, json: Default::default(), lines: vec![] };
    r.put("engine", serde_json::json!(if turso { "turso 0.8.4".to_string() } else { format!("rusqlite 0.43.0, SQLite {}, sqlite-vec 0.1.9", rusqlite::version()) }));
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
    if a.phases.iter().any(|p| p == "diag") {
        diag(&a, &path, &terms);
    }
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

/// One INSERT statement for `k` memories (24 parameters each).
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

/// One INSERT statement for `k` events.
fn ins_events_multi(k: usize) -> String {
    let mut sql = String::from("INSERT INTO memory_events (at, kind, subject, data) VALUES ");
    for i in 0..k {
        if i > 0 {
            sql.push(',');
        }
        sql.push_str(&format!("(?{}, 1, ?{}, '{{}}')", 2 * i + 1, 2 * i + 2));
    }
    sql
}

fn insert_memories_multi(e: &dyn Engine, ms: &[Memory]) -> R<()> {
    let params: Vec<V> = ms.iter().flat_map(memory_params).collect();
    e.exec(&ins_memories_multi(ms.len()), &params)?;
    Ok(())
}

fn ins_hot(turso: bool) -> &'static str {
    if turso { "INSERT INTO vec_hot (rid, embedding) VALUES (?1, ?2)" } else { "INSERT INTO vec_hot (rowid, embedding) VALUES (?1, ?2)" }
}
fn ins_bits(turso: bool) -> &'static str {
    if turso { "INSERT INTO vec_bits (rid, code) VALUES (?1, vector1bit(?2))" } else { "INSERT INTO vec_bits (rowid, embedding) VALUES (?1, vec_quantize_binary(?2))" }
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

/// The canonical "remember" acknowledgement write: the memory row (lexical index maintained in the
/// same transaction) plus its outbox event.
fn insert_ack(e: &dyn Engine, m: &Memory) -> R<()> {
    e.exec(INS_MEMORY, &memory_params(m))?;
    e.exec(INS_EVENT, &[V::I(m.recorded_at), V::T(format!("m:{}", m.id))])?;
    Ok(())
}

/// The encode/link pipeline write for one memory: vectors (canonical, hot, bit code) and mentions.
fn insert_pipeline(e: &dyn Engine, turso: bool, g: &Gen, m: &Memory) -> R<()> {
    let v = g.vector(m.rid);
    let blob = f32_blob(&v);
    e.exec(INS_VECTOR, &[V::I(m.rid), V::B(blob.clone()), V::B(bit_code(&v))])?;
    e.exec(ins_hot(turso), &[V::I(m.rid), V::B(blob.clone())])?;
    e.exec(ins_bits(turso), &[V::I(m.rid), V::B(blob)])?;
    let current = if (2..=4).contains(&m.status) { 1 } else { 0 };
    for (node, role) in &m.mentions {
        e.exec(INS_MENTION, &[V::I(*node), V::I(m.rid), V::I(*role), V::I(m.valid_from), V::F(m.salience), V::I(class_of(m)), V::I(current)])?;
    }
    Ok(())
}

fn load(a: &Args, path: &str, g: &Gen, r: &mut Report) {
    let turso = is_turso(&a.engine);
    quiet(r, "load");
    let t_all = Instant::now();
    let e = open_engine(&a.engine, path);
    pragmas(e.as_ref(), turso, 32 * 1024);
    let schema = if turso { include_str!("../../sql/bench_turso.sql") } else { include_str!("../../sql/bench_sqlite.sql") };
    e.batch(schema).unwrap();
    e.batch("PRAGMA application_id = 1095583053; PRAGMA user_version = 1;").unwrap();
    e.batch("INSERT INTO store_meta VALUES ('schema_version','1'),('store_id','0193-spike'),('agent_id','local:bench'),('active_space','1');\
             INSERT INTO embedding_spaces (id, name, model, weights_hash, dims, pooling, max_tokens, hot_format, state, created_at) VALUES (1, 'granite/384', 'granite', 'x', 384, 'cls', 512, 'f32', 'active', 0);").unwrap();

    // Nodes and aliases: 100 nodes per INSERT statement (Turso's ngram FTS index on nodes publishes a
    // segment per statement, ~5 ms each).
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
        if !turso {
            for (k, names) in names_rows {
                e.exec("INSERT INTO node_names (rowid, names) VALUES (?1, ?2)", &[V::I(k), V::T(names)]).unwrap();
            }
        }
        rid = end + 1;
        if rid % 10_000 == 1 {
            e.batch("COMMIT; BEGIN").unwrap();
        }
    }
    e.batch("COMMIT").unwrap();
    // Aliases (one row per statement; no FTS index on node_aliases).
    e.batch("BEGIN").unwrap();
    for k in 1..=nn {
        for (key, al) in &node(k).aliases {
            e.exec("INSERT OR IGNORE INTO node_aliases (alias_key, node_rid, alias) VALUES (?1, ?2, ?3)", &[V::T(key.clone()), V::I(k), V::T(al.clone())]).unwrap();
        }
    }
    e.batch("COMMIT").unwrap();
    let nodes_s = t.elapsed().as_secs_f64();
    r.line(format!("[load] {nn} nodes + aliases (+ name index) in {nodes_s:.1} s"));

    // Memories with their lexical index, vectors and mentions: 1,000 per transaction.
    let t = Instant::now();
    let mut t_mem = Duration::ZERO;
    let mut t_pipe = Duration::ZERO;
    let batch = 1000;
    let mut rid = 1;
    while rid <= a.n {
        let end = (rid + batch - 1).min(a.n);
        let ms: Vec<Memory> = (rid..=end).map(|k| g.memory(k)).collect();
        e.batch("BEGIN").unwrap();
        // 100 memories per INSERT statement on both engines: with one row per statement Turso
        // publishes an FTS segment per statement (~200 rows/s, see probe ftsload), which makes a
        // 100k load take hours. The per-row path is measured in the write phase.
        let t1 = Instant::now();
        for chunk in ms.chunks(100) {
            insert_memories_multi(e.as_ref(), chunk).unwrap();
        }
        t_mem += t1.elapsed();
        let t2 = Instant::now();
        for m in &ms {
            insert_pipeline(e.as_ref(), turso, g, m).unwrap();
        }
        t_pipe += t2.elapsed();
        e.batch("COMMIT").unwrap();
        rid = end + 1;
        if (end % 100_000) == 0 || end == a.n {
            println!("[load] {end} memories, {:.0} s elapsed (memories+lexical {:.0} s, vectors+mentions {:.0} s)", t.elapsed().as_secs_f64(), t_mem.as_secs_f64(), t_pipe.as_secs_f64());
        }
    }
    let mem_s = t.elapsed().as_secs_f64();
    r.line(format!("[load] {} memories in {mem_s:.1} s ({:.0} memories/s incl. FTS, 3 vector rows, mentions; memories 100 rows per INSERT); memory rows+lexical {:.1} s, vectors+mentions {:.1} s",
        a.n, a.n as f64 / mem_s, t_mem.as_secs_f64(), t_pipe.as_secs_f64()));

    // Edges.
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
// Terms for lexical queries (document frequency over text + search_extra)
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
// Queries
// -------------------------------------------------------------------------------------------------

fn fts_design_sql(turso: bool) -> &'static str {
    if turso {
        // Design H16 shape: top 4×limit by score inside the FTS subquery, then join and filter.
        "SELECT m.rid FROM (SELECT rid, fts_score(text, search_extra, ?1) AS s FROM memories WHERE fts_match(text, search_extra, ?1) ORDER BY s DESC LIMIT 200) f \
         JOIN memories m ON m.rid = f.rid WHERE m.status IN (2,3,4) AND (m.valid_to IS NULL OR m.valid_to > ?2) ORDER BY f.s DESC LIMIT 50"
    } else {
        "SELECT m.rid FROM (SELECT rowid, rank FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rank LIMIT 200) f \
         JOIN memories m ON m.rid = f.rowid WHERE m.status IN (2,3,4) AND (m.valid_to IS NULL OR m.valid_to > ?2) ORDER BY f.rank LIMIT 50"
    }
}

/// Two round trips: FTS top-200 rids, then fetch + filter by rid list (works around Turso's plan for
/// the subquery-join shape). Returns the final rids.
fn fts_two_step(e: &dyn Engine, turso: bool, term: &str) -> Vec<i64> {
    let top = if turso {
        "SELECT rid FROM memories WHERE fts_match(text, search_extra, ?1) ORDER BY fts_score(text, search_extra, ?1) DESC LIMIT 200"
    } else {
        "SELECT rowid FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rank LIMIT 200"
    };
    let rids: Vec<i64> = e.query(top, &[V::T(term.to_string())]).unwrap().iter().map(|r| r[0].i()).collect();
    if rids.is_empty() {
        return rids;
    }
    let list = rids.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
    let rows = e.query(&format!("SELECT rid FROM memories WHERE rid IN ({list}) AND status IN (2,3,4) AND (valid_to IS NULL OR valid_to > ?1)"), &[V::I(NOW)]).unwrap();
    let ok: HashSet<i64> = rows.iter().map(|r| r[0].i()).collect();
    rids.into_iter().filter(|r| ok.contains(r)).take(50).collect()
}

/// The FTS shape each engine serves well: design shape on SQLite, single statement on Turso.
fn fts_main_sql(turso: bool) -> &'static str {
    if turso { fts_single_sql(true) } else { fts_design_sql(false) }
}

fn fts_single_sql(turso: bool) -> &'static str {
    if turso {
        "SELECT rid, fts_score(text, search_extra, ?1) AS s FROM memories WHERE fts_match(text, search_extra, ?1) AND status IN (2,3,4) AND (valid_to IS NULL OR valid_to > ?2) ORDER BY s DESC LIMIT 50"
    } else {
        "SELECT m.rid FROM memory_fts f JOIN memories m ON m.rid = f.rowid WHERE memory_fts MATCH ?1 AND m.status IN (2,3,4) AND (m.valid_to IS NULL OR m.valid_to > ?2) ORDER BY f.rank LIMIT 50"
    }
}

fn fts_count_sql(turso: bool) -> &'static str {
    if turso { "SELECT count(*) FROM memories WHERE fts_match(text, search_extra, ?1)" } else { "SELECT count(*) FROM memory_fts WHERE memory_fts MATCH ?1" }
}

fn vec_exact_sql(turso: bool) -> &'static str {
    if turso {
        "SELECT rid, vector_distance_cos(embedding, ?1) AS d FROM vec_hot ORDER BY d LIMIT 50"
    } else {
        "SELECT rowid, distance FROM vec_hot WHERE embedding MATCH ?1 AND k = 50"
    }
}

fn vec_scan_canonical_sql(turso: bool) -> &'static str {
    if turso {
        "SELECT memory_rid, vector_distance_cos(vec, ?1) AS d FROM memory_vectors ORDER BY d LIMIT 50"
    } else {
        "SELECT memory_rid, vec_distance_cosine(vec, ?1) AS d FROM memory_vectors ORDER BY d LIMIT 50"
    }
}

fn vec_bits_sql(turso: bool) -> &'static str {
    if turso {
        // ?1 is the query's vector1bit blob, converted once per query (see bits_param).
        "SELECT rid FROM vec_bits ORDER BY vector_distance_cos(code, ?1) LIMIT 400"
    } else {
        "SELECT rowid FROM vec_bits WHERE embedding MATCH vec_quantize_binary(?1) AND k = 400"
    }
}

fn rerank_sql(turso: bool, rids: &[i64]) -> String {
    let list = rids.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
    let f = if turso { "vector_distance_cos" } else { "vec_distance_cosine" };
    // Rerank by the memory_vectors primary key (design H17); rid = memory rid in this dataset.
    format!("SELECT rid, {f}(vec, ?1) AS d FROM memory_vectors WHERE rid IN ({list}) ORDER BY d LIMIT 50")
}

/// The same rerank through the composite UNIQUE (space_id, memory_rid) index.
fn rerank_composite_sql(turso: bool, rids: &[i64]) -> String {
    let list = rids.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
    let f = if turso { "vector_distance_cos" } else { "vec_distance_cosine" };
    format!("SELECT memory_rid, {f}(vec, ?1) AS d FROM memory_vectors WHERE space_id = 1 AND memory_rid IN ({list}) ORDER BY d LIMIT 50")
}

const H1: &str = "SELECT rid FROM nodes WHERE name_key = ?1 AND disambig = '' AND merged_into IS NULL";
const H2: &str = "SELECT node_rid FROM node_aliases WHERE alias_key = ?1";
const H5: &str = "SELECT object_rid, trust, status FROM edges WHERE subject_rid = ?1 AND subject_rid IS NOT NULL AND predicate = ?2 AND status IN (2,3,4) AND (valid_to IS NULL OR valid_to > ?3) AND valid_from <= ?3 LIMIT 32";
const H5_IMPLICIT: &str = "SELECT object_rid, trust, status FROM edges WHERE subject_rid = ?1 AND predicate = ?2 AND status IN (2,3,4) AND (valid_to IS NULL OR valid_to > ?3) AND valid_from <= ?3 LIMIT 32";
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

/// Runs `f` `warm` times untimed, then `n` times timed.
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

/// The parameter of `vec_bits_sql`: Turso takes a ready vector1bit blob; sqlite-vec quantizes in SQL.
fn bits_param(e: &dyn Engine, turso: bool, v: V) -> V {
    if turso { e.one("SELECT vector1bit(?1)", &[v]).unwrap() } else { v }
}

fn vblob(g: &Gen, q: usize) -> V {
    V::B(f32_blob(&g.query_vector(q as i64)))
}

fn query(a: &Args, path: &str, g: &Gen, terms: &Terms, r: &mut Report, suffix: &str) {
    let turso = is_turso(&a.engine);
    let e = open_engine(&a.engine, path);
    pragmas(e.as_ref(), turso, 32 * 1024);
    let big = a.n >= 500_000;
    let (vw, vn) = if big { (3, 40) } else { (5, 100) };
    let mut plans = serde_json::Map::new();
    let mut res = serde_json::Map::new();
    let rss0 = rss_kib();

    // ---- Lexical ----
    let fts_design = fts_design_sql(turso);
    let fts_single = fts_single_sql(turso);
    plans.insert("fts_design".into(), eqp(e.as_ref(), fts_design, &[V::T(terms.rare[0].0.clone()), V::I(NOW)]).into());
    plans.insert("fts_single".into(), eqp(e.as_ref(), fts_single, &[V::T(terms.rare[0].0.clone()), V::I(NOW)]).into());
    let counts_f: Vec<i64> = terms.frequent.iter().take(3).map(|t| e.one(fts_count_sql(turso), &[V::T(t.0.clone())]).map(|v| v.i()).unwrap_or(-1)).collect();
    let counts_r: Vec<i64> = terms.rare.iter().take(3).map(|t| e.one(fts_count_sql(turso), &[V::T(t.0.clone())]).map(|v| v.i()).unwrap_or(-1)).collect();
    res.insert("fts_match_counts_frequent(engine vs generator df)".into(), serde_json::json!(terms.frequent.iter().take(3).zip(&counts_f).map(|(t, c)| format!("{}: {} vs {}", t.0, c, t.1)).collect::<Vec<_>>()));
    res.insert("fts_match_counts_rare(engine vs generator df)".into(), serde_json::json!(terms.rare.iter().take(3).zip(&counts_r).map(|(t, c)| format!("{}: {} vs {}", t.0, c, t.1)).collect::<Vec<_>>()));
    // The design's subquery-join shape: SQLite plans it FTS-first; Turso 0.8.4 scans memories as the
    // outer loop (see plans.fts_design), so on Turso it is timed once, not in a loop.
    if turso && suffix.is_empty() {
        for (kind, t) in [("rare", &terms.rare[0].0), ("frequent", &terms.frequent[0].0)] {
            let (_, d) = time(|| e.query(fts_design, &[V::T(t.clone()), V::I(NOW)]).unwrap());
            r.line(format!("[query] fts_design shape on turso, one run, {kind}: {:.1} ms", d.as_secs_f64() * 1e3));
            res.insert(format!("fts_design_one_shot_{kind}_ms"), serde_json::json!(d.as_secs_f64() * 1e3));
        }
    }
    for label in ["fts_design", "fts_single", "fts_two_step"] {
        if label == "fts_design" && turso {
            continue;
        }
        let sql = if label == "fts_design" { fts_design } else { fts_single };
        quiet(r, &format!("{label}{suffix}"));
        let mut n_hits = 0;
        let sf = bench_q(20, 300, |i| {
            let t = &terms.frequent[i % terms.frequent.len()].0;
            n_hits = if label == "fts_two_step" { fts_two_step(e.as_ref(), turso, t).len() } else { e.query(sql, &[V::T(t.clone()), V::I(NOW)]).unwrap().len() };
        });
        let sr = bench_q(20, 300, |i| {
            let t = &terms.rare[i % terms.rare.len()].0;
            if label == "fts_two_step" { fts_two_step(e.as_ref(), turso, t); } else { e.query(sql, &[V::T(t.clone()), V::I(NOW)]).unwrap(); }
        });
        r.line(format!("[query{suffix}] {label} frequent: {} (hits {n_hits}) | rare: {}", sf.ms(), sr.ms()));
        res.insert(format!("{label}_frequent"), sf.json());
        res.insert(format!("{label}_rare"), sr.json());
    }
    res.insert("rss_kib_after_fts".into(), serde_json::json!(rss_kib()));
    if !suffix.is_empty() {
        r.put(&format!("query{suffix}"), serde_json::Value::Object(res));
        return;
    }

    // ---- Vectors ----
    plans.insert("vec_exact".into(), eqp(e.as_ref(), vec_exact_sql(turso), &[vblob(g, 0)]).into());
    plans.insert("vec_scan_canonical".into(), eqp(e.as_ref(), vec_scan_canonical_sql(turso), &[vblob(g, 0)]).into());
    plans.insert("vec_bits".into(), eqp(e.as_ref(), vec_bits_sql(turso), &[bits_param(e.as_ref(), turso, vblob(g, 0))]).into());
    quiet(r, "vec_exact");
    let mut exact_sets: Vec<Vec<i64>> = vec![];
    let s = bench_q(vw, vn, |i| {
        let rows = e.query(vec_exact_sql(turso), &[vblob(g, i)]).unwrap();
        if i >= vw && exact_sets.len() < 20 {
            exact_sets.push(rows.iter().map(|r| r[0].i()).collect());
        }
    });
    r.line(format!("[query] vector exact top-50 (hot index: {}): {}", if turso { "table scan, vector_distance_cos" } else { "vec0 float[384] cosine" }, s.ms()));
    res.insert("vec_exact_top50".into(), s.json());
    quiet(r, "vec_scan_canonical");
    let s = bench_q(vw.min(2), vn / 2, |i| {
        e.query(vec_scan_canonical_sql(turso), &[vblob(g, i)]).unwrap();
    });
    r.line(format!("[query] vector exact top-50 by scanning memory_vectors (same SQL shape both engines): {}", s.ms()));
    res.insert("vec_scan_canonical_top50".into(), s.json());
    quiet(r, "vec_bits");
    let mut recall = vec![];
    let s = bench_q(vw, vn, |i| {
        let cands: Vec<i64> = e.query(vec_bits_sql(turso), &[bits_param(e.as_ref(), turso, vblob(g, i))]).unwrap().iter().map(|r| r[0].i()).collect();
        let top: Vec<i64> = e.query(&rerank_sql(turso, &cands), &[vblob(g, i)]).unwrap().iter().map(|r| r[0].i()).collect();
        if i >= vw && recall.len() < exact_sets.len() {
            let ex: HashSet<i64> = exact_sets[recall.len()].iter().copied().collect();
            recall.push(top.iter().filter(|x| ex.contains(x)).count() as f64 / ex.len().max(1) as f64);
        }
    });
    let rc = recall.iter().sum::<f64>() / recall.len().max(1) as f64;
    r.line(format!("[query] binary scan top-400 + f32 rerank top-50: {} (recall@50 vs exact {:.3})", s.ms(), rc));
    res.insert("vec_bits400_rerank50".into(), s.json());
    res.insert("vec_bits_recall_at_50".into(), serde_json::json!(rc));
    // Backend-neutral alternative: binary codes resident in the core (48 B per memory), scanned
    // with popcount in Rust, then the same SQL f32 rerank. Loading the codes is a one-off per open.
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
    let mut recall_core = vec![];
    let mut scan_only = vec![];
    let s = bench_q(vw, vn, |i| {
        let qv = g.query_vector(i as i64);
        let qc: Vec<u64> = bit_code(&qv).chunks(8).map(|c| { let mut w = [0u8; 8]; w[..c.len()].copy_from_slice(c); u64::from_le_bytes(w) }).collect();
        let t = Instant::now();
        let mut d: Vec<(u32, i64)> = rids.iter().enumerate().map(|(k, &rid)| {
            let c = &codes[k * 6..k * 6 + 6];
            ((0..6).map(|j| (c[j] ^ qc[j]).count_ones()).sum::<u32>(), rid)
        }).collect();
        let kk = 400.min(d.len());
        if kk > 0 && kk < d.len() {
            d.select_nth_unstable(kk - 1);
        }
        d.truncate(kk);
        scan_only.push(t.elapsed());
        let cands: Vec<i64> = d.iter().map(|x| x.1).collect();
        let top: Vec<i64> = e.query(&rerank_sql(turso, &cands), &[V::B(f32_blob(&qv))]).unwrap().iter().map(|r| r[0].i()).collect();
        if i >= vw && recall_core.len() < exact_sets.len() {
            let ex: HashSet<i64> = exact_sets[recall_core.len()].iter().copied().collect();
            recall_core.push(top.iter().filter(|x| ex.contains(x)).count() as f64 / ex.len().max(1) as f64);
        }
    });
    let so = stats(&mut scan_only[vw.min(scan_only.len())..].to_vec());
    let rc2 = recall_core.iter().sum::<f64>() / recall_core.len().max(1) as f64;
    r.line(format!("[query] core-resident binary codes (popcount scan in Rust) top-400 + SQL rerank top-50: {} (scan alone {}; loading {} codes {:.0} ms, {:.1} MB; recall@50 {:.3})",
        s.ms(), so.ms(), rids.len(), load_t.as_secs_f64() * 1e3, (codes.len() * 8) as f64 / 1e6, rc2));
    res.insert("vec_core_bits400_rerank50".into(), s.json());
    res.insert("vec_core_bits_scan_only".into(), so.json());
    res.insert("vec_core_bits_load_ms".into(), serde_json::json!(load_t.as_secs_f64() * 1e3));
    res.insert("vec_core_bits_recall_at_50".into(), serde_json::json!(rc2));
    drop(codes);
    drop(rids);
    // Planner check: `space_id = 1 AND memory_rid IN (400 values)` on the composite unique index.
    {
        let cands: Vec<i64> = (0..400).map(|k| 1 + (k * 2_477) % a.n).collect();
        let q = vblob(g, 0);
        plans.insert("rerank_pk".into(), eqp(e.as_ref(), &rerank_sql(turso, &cands), &[q.clone()]).into());
        plans.insert("rerank_composite".into(), eqp(e.as_ref(), &rerank_composite_sql(turso, &cands), &[q.clone()]).into());
        let s1 = bench_q(2, 10, |_| { e.query(&rerank_sql(turso, &cands), &[q.clone()]).unwrap(); });
        let s2 = bench_q(1, 5, |_| { e.query(&rerank_composite_sql(turso, &cands), &[q.clone()]).unwrap(); });
        r.line(format!("[query] rerank 400 rows by PK: {} | by (space_id = 1 AND memory_rid IN list): {}", s1.ms(), s2.ms()));
        res.insert("rerank400_pk".into(), s1.json());
        res.insert("rerank400_composite_in".into(), s2.json());
    }
    res.insert("rss_kib_after_vectors".into(), serde_json::json!(rss_kib()));

    // ---- Entities ----
    let nn = n_nodes(a.n);
    let mut rng = Rng::new(7);
    let keys: Vec<(String, String)> = (0..400).map(|_| {
        let nd = node(1 + rng.below(nn as u64) as i64);
        (nd.name_key.clone(), nd.aliases[0].0.clone())
    }).collect();
    plans.insert("H1".into(), eqp(e.as_ref(), H1, &[V::T(keys[0].0.clone())]).into());
    plans.insert("H2".into(), eqp(e.as_ref(), H2, &[V::T(keys[0].1.clone())]).into());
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
    plans.insert("H5".into(), eqp(e.as_ref(), H5, &[V::I(1), V::T("OWNS".into()), V::I(NOW)]).into());
    plans.insert("H5_implicit_not_null".into(), eqp(e.as_ref(), H5_IMPLICIT, &[V::I(1), V::T("OWNS".into()), V::I(NOW)]).into());
    plans.insert("H6".into(), eqp(e.as_ref(), H6, &[V::I(1), V::T("OWNS".into()), V::I(NOW)]).into());
    plans.insert("H8".into(), eqp(e.as_ref(), H8, &[V::I(1)]).into());
    plans.insert("H11".into(), eqp(e.as_ref(), H11, &[]).into());
    quiet(r, "graph");
    let s5 = bench_q(50, 2000, |i| { let p = &probes[i % 400]; assert!(!e.query(H5, &[V::I(p.subject_rid), V::T(p.predicate.into()), V::I(NOW)]).unwrap().is_empty()); });
    let s6 = bench_q(50, 2000, |i| { let p = &probes[i % 400]; assert!(!e.query(H6, &[V::I(p.object_rid), V::T(p.predicate.into()), V::I(NOW)]).unwrap().is_empty()); });
    let s5h = bench_q(20, 500, |i| { e.query(H5, &[V::I(1 + (i % 10) as i64), V::T(PREDICATES[i % PREDICATES.len()].into()), V::I(NOW)]).unwrap(); });
    let s5i = bench_q(2, 30, |i| { let p = &probes[i % 400]; e.query(H5_IMPLICIT, &[V::I(p.subject_rid), V::T(p.predicate.into()), V::I(NOW)]).unwrap(); });
    r.line(format!("[query] H5 out-edges+predicate: {} | hub nodes: {} | H6 in-edges+predicate: {}", s5.ms(), s5h.ms(), s6.ms()));
    r.line(format!("[query] H5 written without the explicit `subject_rid IS NOT NULL`: {}", s5i.ms()));
    res.insert("H5_out_pred".into(), s5.json());
    res.insert("H5_out_pred_hubs".into(), s5h.json());
    res.insert("H6_in_pred".into(), s6.json());
    res.insert("H5_without_explicit_not_null".into(), s5i.json());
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
    plans.insert("H7_hop2_out".into(), eqp(e.as_ref(), &h7_hop2("1,2,3").0, &[V::I(NOW)]).into());
    r.line(format!("[query] H7 depth-2 (out+in, ≤64 nodes, IN lists): {} (last visits {visits})", s7.ms()));
    res.insert("H7_depth2".into(), s7.json());
    let s8 = bench_q(50, 2000, |i| { e.query(H8, &[V::I(1 + (i % 2000) as i64)]).unwrap(); });
    let s11 = bench_q(50, 1000, |_| { assert_eq!(e.query(H11, &[]).unwrap().len(), 50); });
    r.line(format!("[query] H8 entity recent mentions: {} | H11 recent memories: {}", s8.ms(), s11.ms()));
    res.insert("H8_mentions_recent".into(), s8.json());
    res.insert("H11_recent".into(), s11.json());
    // Fetch 50 memory rows by rid (the step after every candidate generator).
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
    let turso = is_turso(&a.engine);
    let e = open_engine(&a.engine, path);
    pragmas(e.as_ref(), turso, 32 * 1024);
    let mut res = serde_json::Map::new();
    let max_rid = e.one("SELECT max(rid) FROM memories", &[]).unwrap().i();
    let mut next = max_rid + 1;

    quiet(r, "fsync");
    let fs = fsync_baseline(&a.dir);
    r.line(format!("[write] raw 4 KiB write + fsync on this disk: {}", fs.ms()));
    res.insert("raw_fsync_4k".into(), fs.json());

    // Single-row durable acknowledgement: one memory + its event per transaction, synchronous = FULL.
    quiet(r, "ack");
    let s = bench_q(20, 300, |_| {
        let m = g.memory(next);
        next += 1;
        e.batch("BEGIN IMMEDIATE").unwrap();
        insert_ack(e.as_ref(), &m).unwrap();
        e.batch("COMMIT").unwrap();
    });
    r.line(format!("[write] single-row durable ack (memory + lexical + event, 1 txn, FULL): {}", s.ms()));
    res.insert("ack_single_row_full".into(), s.json());

    // Same with synchronous = NORMAL (background class in the design).
    e.query("PRAGMA synchronous = NORMAL", &[]).unwrap();
    let s = bench_q(20, 300, |_| {
        let m = g.memory(next);
        next += 1;
        e.batch("BEGIN IMMEDIATE").unwrap();
        insert_ack(e.as_ref(), &m).unwrap();
        e.batch("COMMIT").unwrap();
    });
    e.query("PRAGMA synchronous = FULL", &[]).unwrap();
    r.line(format!("[write] single-row ack with synchronous = NORMAL: {}", s.ms()));
    res.insert("ack_single_row_normal".into(), s.json());

    // Group commit: 64 acknowledgements per transaction, a savepoint per operation.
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
            insert_ack(e.as_ref(), &m).unwrap();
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

    // Turso-adapted group commit: the 64 acknowledgements as ONE multi-row INSERT (no per-op savepoint).
    let t = Instant::now();
    let mut per_batch = vec![];
    for _ in 0..batches {
        let tb = Instant::now();
        let ms: Vec<Memory> = (0..64).map(|k| g.memory(next + k)).collect();
        next += 64;
        e.batch("BEGIN IMMEDIATE").unwrap();
        insert_memories_multi(e.as_ref(), &ms).unwrap();
        let ev: Vec<V> = ms.iter().flat_map(|m| [V::I(m.recorded_at), V::T(format!("m:{}", m.id))]).collect();
        e.exec(&ins_events_multi(ms.len()), &ev).unwrap();
        e.batch("COMMIT").unwrap();
        per_batch.push(tb.elapsed());
    }
    let gm = (batches * 64) as f64 / t.elapsed().as_secs_f64();
    let sb = stats(&mut per_batch);
    r.line(format!("[write] group commit, 64 acks as one multi-row INSERT (no savepoints): {gm:.0} acks/s; batch {}", sb.ms()));
    res.insert("group_commit_multirow_acks_per_s".into(), serde_json::json!(gm));
    res.insert("group_commit_multirow_batch64".into(), sb.json());

    // Pipeline group commit: vectors + mentions + stage update for those memories, 64 per txn.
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
            insert_pipeline(e.as_ref(), turso, g, &m).unwrap();
            e.exec("UPDATE memories SET stage = 1, row_version = row_version + 1 WHERE rid = ?1", &[V::I(rid)]).unwrap();
            e.batch("RELEASE op").unwrap();
            rid += 1;
            done += 1;
        }
        e.batch("COMMIT").unwrap();
    }
    let pc = done as f64 / t.elapsed().as_secs_f64();
    r.line(format!("[write] pipeline group commit (3 vector rows + mentions + UPDATE, 64/txn): {pc:.0} ops/s"));
    res.insert("pipeline_ops_per_s".into(), serde_json::json!(pc));
    res.insert("small_commits_since_load".into(), serde_json::json!(20 + 300 + 20 + 300 + 2 * batches + (done + 63) / 64));

    // Read-after-write: the last acknowledged memory is lexically searchable right away.
    let m = g.memory(next);
    e.batch("BEGIN IMMEDIATE").unwrap();
    let mut m2 = m;
    m2.text = format!("{} zzuniquetoken{}", m2.text, next);
    insert_ack(e.as_ref(), &m2).unwrap();
    e.batch("COMMIT").unwrap();
    let found = e.query(fts_count_sql(turso), &[V::T(format!("zzuniquetoken{next}"))]).unwrap();
    r.line(format!("[write] read-after-write: fresh ack found by FTS = {}", found[0][0].i()));
    res.insert("read_after_write_fts_hits".into(), serde_json::json!(found[0][0].i()));
    let (_, ck) = time(|| e.query("PRAGMA wal_checkpoint(TRUNCATE)", &[]));
    res.insert("checkpoint_truncate_ms".into(), serde_json::json!(ck.as_secs_f64() * 1e3));
    res.insert("db_bytes_after_writes".into(), serde_json::json!(file_size(path)));
    drop(e);
    r.put("write", serde_json::Value::Object(res));
    // FTS again after ~1,000 small commits (each Turso statement end publishes an FTS segment).
    query(a, path, g, terms, r, "_after_small_commits");
}

// -------------------------------------------------------------------------------------------------
// Open cost
// -------------------------------------------------------------------------------------------------

fn open_cost(a: &Args, path: &str, terms: &Terms, r: &mut Report) {
    let turso = is_turso(&a.engine);
    let mut res = serde_json::Map::new();
    quiet(r, "open");
    let s = bench_q(5, 100, |_| {
        let e = open_engine(&a.engine, path);
        pragmas(e.as_ref(), turso, 2048);
        assert_eq!(e.one("SELECT value FROM store_meta WHERE key = 'schema_version'", &[]).unwrap().t(), "1");
        drop(e);
    });
    r.line(format!("[open] open + pragmas + schema check + close: {}", s.ms()));
    res.insert("open_pragmas_query_close".into(), s.json());
    let s = bench_q(2, 30, |i| {
        let e = open_engine(&a.engine, path);
        pragmas(e.as_ref(), turso, 2048);
        e.query(fts_main_sql(turso), &[V::T(terms.rare[i % terms.rare.len()].0.clone()), V::I(NOW)]).unwrap();
        drop(e);
    });
    r.line(format!("[open] open + pragmas + first FTS query (rare term) + close: {}", s.ms()));
    res.insert("open_first_fts_close".into(), s.json());
    let s = bench_q(2, 30, |i| {
        let e = open_engine(&a.engine, path);
        pragmas(e.as_ref(), turso, 2048);
        e.query(fts_main_sql(turso), &[V::T(terms.frequent[i % terms.frequent.len()].0.clone()), V::I(NOW)]).unwrap();
        drop(e);
    });
    r.line(format!("[open] open + pragmas + first FTS query (frequent term) + close: {}", s.ms()));
    res.insert("open_first_fts_frequent_close".into(), s.json());
    // RSS of one open store: after open, after one FTS query.
    let rss0 = rss_kib();
    let e = open_engine(&a.engine, path);
    pragmas(e.as_ref(), turso, 2048);
    e.one("SELECT value FROM store_meta WHERE key = 'schema_version'", &[]).unwrap();
    let rss1 = rss_kib();
    e.query(fts_main_sql(turso), &[V::T(terms.frequent[0].0.clone()), V::I(NOW)]).unwrap();
    let rss2 = rss_kib();
    r.line(format!("[open] RSS: +{} KiB after open, +{} KiB after one frequent-term FTS query (cache_size 2 MiB)", rss1 as i64 - rss0 as i64, rss2 as i64 - rss0 as i64));
    res.insert("rss_kib_delta_open".into(), serde_json::json!(rss1 as i64 - rss0 as i64));
    res.insert("rss_kib_delta_after_fts".into(), serde_json::json!(rss2 as i64 - rss0 as i64));
    drop(e);
    r.put("open", serde_json::Value::Object(res));
}

/// One-shot timings and plans of the FTS shapes (debugging aid).
fn diag(a: &Args, path: &str, terms: &Terms) {
    let turso = is_turso(&a.engine);
    let e = open_engine(&a.engine, path);
    pragmas(e.as_ref(), turso, 32 * 1024);
    for (label, sql) in [("design", fts_main_sql(turso)), ("single", fts_single_sql(turso)), ("count", fts_count_sql(turso))] {
        println!("{label} plan: {}", eqp(e.as_ref(), sql, &[V::T(terms.frequent[0].0.clone()), V::I(NOW)]));
        for (kind, t) in [("rare", &terms.rare[0]), ("frequent", &terms.frequent[0])] {
            let p: Vec<V> = if label == "count" { vec![V::T(t.0.clone())] } else { vec![V::T(t.0.clone()), V::I(NOW)] };
            let (rows, d) = time(|| e.query(sql, &p));
            println!("  {kind} '{}' (df {}): {:.1} ms, {} rows", t.0, t.1, d.as_secs_f64() * 1e3, rows.map(|r| r.len()).unwrap_or(0));
        }
    }
    let extra = if turso {
        vec![
            ("top200 only", "SELECT rid, fts_score(text, search_extra, ?1) AS s FROM memories WHERE fts_match(text, search_extra, ?1) ORDER BY s DESC LIMIT 200"),
            ("match only limit 200", "SELECT rid FROM memories WHERE fts_match(text, search_extra, ?1) LIMIT 200"),
        ]
    } else {
        vec![("top200 only", "SELECT rowid, rank FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rank LIMIT 200")]
    };
    for (label, sql) in extra {
        println!("{label} plan: {}", eqp(e.as_ref(), sql, &[V::T(terms.frequent[0].0.clone())]));
        for (kind, t) in [("rare", &terms.rare[0]), ("frequent", &terms.frequent[0])] {
            let (rows, d) = time(|| e.query(sql, &[V::T(t.0.clone())]));
            println!("  {kind}: {:.1} ms, {} rows", d.as_secs_f64() * 1e3, rows.map(|r| r.len()).unwrap_or(0));
        }
    }
}

// -------------------------------------------------------------------------------------------------
// Fleet: many small stores open at once (memory and fds per open store)
// -------------------------------------------------------------------------------------------------

fn fleet(a: &Args, template: &str, g: &Gen, terms: &Terms, r: &mut Report) {
    let turso = is_turso(&a.engine);
    let fdir = format!("{}/fleet_{}_{}", a.dir, a.engine, a.n);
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
        let e = open_engine(&a.engine, &format!("{fdir}/s{i}.db"));
        pragmas(e.as_ref(), turso, 2048);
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
        e.query(fts_main_sql(turso), &[V::T(terms.frequent[i % terms.frequent.len()].0.clone()), V::I(NOW)]).unwrap();
        e.query(vec_exact_sql(turso), &[vblob(g, i)]).unwrap();
        q_t.push(t.elapsed());
    }
    let rss2 = rss_kib();
    let k = a.stores as f64;
    let os = stats(&mut open_t);
    let qs = stats(&mut q_t);
    r.line(format!("[fleet] {} stores of {} memories ({} B each): open {}; first H1+FTS+vector per store {}", a.stores, a.n, file_size(template), os.ms(), qs.ms()));
    r.line(format!("[fleet] RSS per open store: {:.0} KiB after open, {:.0} KiB after one H1 + FTS + vector query; fds per store {:.1}",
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
