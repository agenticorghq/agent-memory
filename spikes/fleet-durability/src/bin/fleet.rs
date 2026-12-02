//! Part 2: a fleet of 2,000 SQLite agent stores of 10k memories each (storage §7.2, evaluation §5).
//!
//!   fleet gen     --out data/templates --templates 25 [--n 10000]      seeded template stores
//!   fleet clone   --templates-dir data/templates --root data/fleet --stores 2000
//!   fleet footprint --root data/fleet [--open 256]                      FDs and RSS (counts: no load gate)
//!   fleet opencost  --root data/fleet [--n 200]                         cold / warm open (load gate)
//!   fleet run     --root data/fleet [--zipf 1.0] [--requests 30000] [--warmup 5000] [--writes 0.1]
//!   fleet migrate --root data/fleet [--backup-sample 50]                lazy migration of every store
//!
//! A template store is generated once per seed, then copied (with its own agent_id, store_id and
//! self node) to make 2,000 distinct files: content repeats across templates, files do not.

use fleet_durability_spike::*;
use rusqlite::{Connection, params};
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

const CACHE_KIB: i64 = 2048; // §7.2: 256 MiB divided across open connections, min 2 MiB each

// ---------------------------------------------------------------------------------------------
// Generation
// ---------------------------------------------------------------------------------------------

fn gen_store(path: &str, seed: u64, n: i64, full: bool) -> R<()> {
    remove_db(path);
    let c = create_store(path, &format!("agt_template_{seed}"), Sync::Off, &[])?;
    let g = TextGen::new();
    let mut r = Rng::new(seed);
    let t0 = 1_700_000_000_000i64;
    let n_nodes = (n / 10).max(10);
    c.execute_batch("PRAGMA synchronous = OFF; BEGIN").map_err(e)?;
    {
        let mut ins_node = c.prepare("INSERT INTO nodes (rid, id, ref, name, name_key, kind, trust, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 2, ?7, ?7)").map_err(e)?;
        let mut ins_alias = c.prepare("INSERT OR IGNORE INTO node_aliases (alias_key, node_rid, alias) VALUES (?1, ?2, ?3)").map_err(e)?;
        let mut ins_names = c.prepare("INSERT INTO node_names (rowid, names) VALUES (?1, ?2)").map_err(e)?;
        let mut ins_stats = c.prepare("INSERT INTO entity_stats (node_rid, mentions, first_at, last_at) VALUES (?1, 0, ?2, ?2)").map_err(e)?;
        let kinds = ["person", "agent", "repo", "file", "service", "library", "concept", "project", "team", "tool"];
        for i in 2..=n_nodes {
            let a = word(500 + (i as usize * 7) % 20_000);
            let b = word(1000 + (i as usize * 13) % 25_000);
            let name = format!("{a}_{b}_{i}");
            let key = format!("{a} {b} {i}");
            let id = uuid_like(seed, i as u64);
            ins_node.execute(params![i, id, format!("n-{}", &id[26..]), name, key, kinds[r.below(10) as usize], t0]).map_err(e)?;
            let alias = format!("{a}{i}");
            ins_alias.execute(params![alias, i, alias]).map_err(e)?;
            ins_names.execute(params![i, format!("{name} {alias}")]).map_err(e)?;
            ins_stats.execute(params![i, t0]).map_err(e)?;
        }
        let mut ins_sess = c.prepare("INSERT INTO sessions (rid, id, started_at, last_seen_at, model) VALUES (?1, ?2, ?3, ?3, 'model-x')").map_err(e)?;
        for s in 1..=20 {
            ins_sess.execute(params![s, format!("sess-{s}"), t0 + s * 3_600_000]).map_err(e)?;
        }
        let mut ins_mem = c
            .prepare(
                "INSERT INTO memories (rid, id, ref, authority, kind, origin, trust, status, retired_reason, stage, tier, text, text_hash, search_extra,
                   subject_rid, predicate, object_rid, session_rid, valid_from, valid_to, time_bounded, recorded_at, retired_at, salience, valence,
                   tier_check_at, created_by, source_episode_rid)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 4, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?18, ?21, ?22, ?23, ?24, 'dev_x', ?25)",
            )
            .map_err(e)?;
        let mut ins_ment = c.prepare("INSERT OR IGNORE INTO mentions (node_rid, memory_rid, role, at, salience, class, current) VALUES (?1, ?2, ?3, ?4, ?5, 2, ?6)").map_err(e)?;
        let mut ins_det = c.prepare("INSERT INTO memory_details (memory_rid, detail) VALUES (?1, ?2)").map_err(e)?;
        let mut ins_sig = c.prepare("INSERT INTO signals (memory_rid, channel, value, source_kind, source_trust, at) VALUES (?1, ?2, ?3, 'agent', 3, ?4)").map_err(e)?;
        let mut ins_ev = c.prepare("INSERT INTO memory_events (at, kind, subject, session_id, data) VALUES (?1, ?2, ?3, 'sess-1', '{\"stage\":\"consolidated\"}')").map_err(e)?;
        let mut ins_ops = c.prepare("INSERT INTO ops_log (at, op, caller, session_id, affected, result) VALUES (?1, 'remember', 'dev_x', 'sess-1', ?2, 'ok')").map_err(e)?;
        let mut ins_link = c.prepare("INSERT OR IGNORE INTO links (from_rid, type, to_rid, created_at) VALUES (?1, ?2, ?3, ?4)").map_err(e)?;
        let mut ins_ep = c.prepare("INSERT INTO episodes (rid, id, ref, session_rid, created_by, min_trust, bytes, occurred_at, recorded_at, state) VALUES (?1, ?2, ?3, 1, 'dev_x', 3, 900, ?4, ?4, 2)").map_err(e)?;
        let mut ins_msg = c.prepare("INSERT INTO episode_messages (episode_rid, seq, role, source, author_rid, text) VALUES (?1, ?2, ?3, 3, ?4, ?5)").map_err(e)?;
        let node_zipf = Zipf::new(n_nodes as usize - 1, 0.9);
        let mut gist_bytes = vec![];
        for m in 1..=n {
            let at = t0 + m * 60_000;
            let rec = at + 1000;
            let ment: Vec<i64> = (0..(1 + r.below(3))).map(|_| 2 + node_zipf.sample(&mut r) as i64).collect();
            let mut extra = String::new();
            for nd in &ment {
                extra.push_str(&format!("{}_{} ", word(500 + (*nd as usize * 7) % 20_000), word(1000 + (*nd as usize * 13) % 25_000)));
            }
            let text = g.gist(&mut r);
            gist_bytes.push(text.len());
            let u = r.unit();
            let (status, reason, retired_at) = if u < 0.08 { (5, Some("rewritten"), Some(rec + 5000)) } else if u < 0.12 { (3, None, None) } else { (2, None, None) };
            let triple = r.chance(0.3);
            let (subj, pred, obj) = if triple { (Some(ment[0]), Some(PREDICATES[r.below(PREDICATES.len() as u64) as usize]), Some(2 + node_zipf.sample(&mut r) as i64)) } else { (None, None, None) };
            let superseded = r.chance(0.15);
            let bounded = !superseded && r.chance(0.1);
            let valid_to = if superseded || bounded { Some(at + 86_400_000) } else { None };
            let authority = if r.chance(0.02) { 2 } else { 3 };
            let kind = 1 + r.below(5) as i64;
            let sal = r.unit();
            let id = uuid_like(seed ^ 0x55, m as u64);
            ins_mem
                .execute(params![
                    m,
                    id,
                    format!("m-{}", &id[26..]),
                    authority,
                    kind,
                    1 + r.below(5) as i64,
                    1 + r.below(4) as i64,
                    status,
                    reason,
                    r.below(3) as i64,
                    text,
                    (fnv(text.as_bytes()) >> 1) as i64,
                    extra.trim_end(),
                    subj,
                    pred,
                    obj,
                    1 + r.below(20) as i64,
                    at,
                    valid_to,
                    bounded as i64,
                    retired_at,
                    sal,
                    (r.unit() * 2.0 - 1.0) * 0.5,
                    if r.chance(0.5) { Some(at + 30 * 86_400_000) } else { None },
                    if r.chance(0.3) { Some(1 + (m - 1) / 20) } else { None },
                ])
                .map_err(e)?;
            let current = (status != 5 && !superseded) as i64;
            for (k, nd) in ment.iter().enumerate() {
                ins_ment.execute(params![nd, m, if k == 0 && triple { 1 } else { 3 }, at, sal, current]).map_err(e)?;
            }
            if r.chance(0.1) {
                ins_det.execute(params![m, g.detail(&mut r)]).map_err(e)?;
            }
            ins_sig.execute(params![m, 1 + r.below(10) as i64, r.unit(), rec]).map_err(e)?;
            if full {
                // The outbox and the ops log (append-only, never read by recall): left out of the
                // fleet stores to fit 2,000 stores in the spike's disk budget (§2 of RESULTS).
                ins_ev.execute(params![rec, 1, format!("m:{id}")]).map_err(e)?;
                ins_ev.execute(params![rec + 4000, 2, format!("m:{id}")]).map_err(e)?;
                ins_ops.execute(params![rec, format!("[\"{id}\"]")]).map_err(e)?;
            }
            if m > 1 && r.chance(0.5) {
                ins_link.execute(params![m, 1 + r.below(8) as i64, 1 + r.below(m as u64 - 1) as i64, rec]).map_err(e)?;
            }
            if m % 20 == 0 {
                let ep = m / 20;
                let eid = uuid_like(seed ^ 0xEE, ep as u64);
                ins_ep.execute(params![ep, eid, format!("e-{}", &eid[26..]), at]).map_err(e)?;
            }
        }
        // Episode messages: 6 per episode (1 per 20 memories), inserted after their episodes.
        for ep in 1..=(n / 20) {
            for s in 0..6 {
                let role = ["user", "assistant", "tool"][r.below(3) as usize];
                ins_msg.execute(params![ep, s, role, if role == "user" { Some(2 + node_zipf.sample(&mut r) as i64) } else { None }, g.gist(&mut r)]).map_err(e)?;
            }
        }
        gist_bytes.sort();
        eprintln!("template {seed}: gist bytes median {} p10 {} p90 {}", gist_bytes[gist_bytes.len() / 2], gist_bytes[gist_bytes.len() / 10], gist_bytes[gist_bytes.len() * 9 / 10]);
    }
    c.execute_batch("UPDATE entity_stats SET mentions = (SELECT count(*) FROM mentions WHERE node_rid = entity_stats.node_rid); COMMIT; PRAGMA synchronous = FULL;").map_err(e)?;
    c.execute_batch("PRAGMA optimize; ANALYZE; PRAGMA wal_checkpoint(TRUNCATE);").map_err(e)?;
    Ok(())
}

fn cmd_gen(a: &[String]) {
    let out: String = arg(a, "--out", "data/templates".into());
    let k: u64 = arg(a, "--templates", 25);
    let n: i64 = arg(a, "--n", 10_000);
    let only: i64 = arg(a, "--only", -1);
    let full = flag(a, "--full");
    std::fs::create_dir_all(&out).unwrap();
    for s in 0..k {
        if only >= 0 && s as i64 % 3 != only {
            continue;
        }
        let t = Instant::now();
        let p = format!("{out}/t{s:02}.db");
        gen_store(&p, 1000 + s, n, full).unwrap();
        println!("template {p}: {n} memories, {:.1} MB, {:.1} s", file_size(&p) as f64 / 1e6, t.elapsed().as_secs_f64());
    }
}

fn cmd_clone(a: &[String]) {
    let tdir: String = arg(a, "--templates-dir", "data/templates".into());
    let root: String = arg(a, "--root", "data/fleet".into());
    let n: usize = arg(a, "--stores", 2000);
    let mut templates: Vec<String> = std::fs::read_dir(&tdir).unwrap().filter_map(|x| x.ok()).map(|x| x.path().to_string_lossy().to_string()).filter(|p| p.ends_with(".db")).collect();
    templates.sort();
    let t = Instant::now();
    for i in 0..n {
        let dir = format!("{root}/agents/{}", agent_dir(i));
        std::fs::create_dir_all(&dir).unwrap();
        let p = format!("{dir}/memory.db");
        if std::path::Path::new(&p).exists() {
            continue;
        }
        std::fs::copy(&templates[i % templates.len()], &p).unwrap();
        let c = open_writer(&p, Sync::Normal, 2048, 0, None).unwrap();
        let aid = agent_id(i);
        c.execute_batch("BEGIN").unwrap();
        c.execute("UPDATE store_meta SET value = ?1 WHERE key = 'agent_id'", params![aid]).unwrap();
        c.execute("UPDATE store_meta SET value = ?1 WHERE key = 'store_id'", params![uuid_like(fnv(aid.as_bytes()), 1)]).unwrap();
        c.execute("UPDATE nodes SET name = ?1, name_key = ?2 WHERE rid = 1", params![aid, aid.to_lowercase()]).unwrap();
        c.execute_batch("COMMIT; PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
        drop(c);
        if i % 200 == 199 {
            eprintln!("cloned {} stores, {:.0} s", i + 1, t.elapsed().as_secs_f64());
        }
    }
    // Registry (storage §7.5, reduced to the columns the fleet needs).
    let reg = format!("{root}/registry.db");
    remove_db(&reg);
    let c = Connection::open(&reg).unwrap();
    c.execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE stores (rid INTEGER PRIMARY KEY, agent_id TEXT NOT NULL UNIQUE, location TEXT NOT NULL UNIQUE, schema_version INTEGER NOT NULL) STRICT; BEGIN;").unwrap();
    for i in 0..n {
        c.execute("INSERT INTO stores (rid, agent_id, location, schema_version) VALUES (?1, ?2, ?3, 1)", params![i as i64 + 1, agent_id(i), agent_dir(i)]).unwrap();
    }
    c.execute_batch("COMMIT").unwrap();
    let total: u64 = (0..n).map(|i| file_size(&format!("{root}/agents/{}/memory.db", agent_dir(i)))).sum();
    println!("cloned {n} stores from {} templates in {:.1} s; total {:.2} GB", templates.len(), t.elapsed().as_secs_f64(), total as f64 / 1e9);
}

// ---------------------------------------------------------------------------------------------
// Store manager: LRU of open stores, writer + lazily opened reader (storage §7.2)
// ---------------------------------------------------------------------------------------------

struct Store {
    w: Connection,
    r: Option<Connection>,
    tick: u64,
}

struct Manager {
    root: String,
    max_open: usize,
    open: HashMap<usize, Store>,
    lru: BTreeMap<u64, usize>,
    tick: u64,
    mmap: i64,
    /// Stores that hold a reader connection, by last reader use (the design's 64 global readers).
    readers: BTreeMap<u64, usize>,
    max_readers: usize,
}

#[derive(Default)]
struct Timing {
    open: Duration,
    close: Duration,
    missed: bool,
}

impl Manager {
    fn new(root: &str, max_open: usize) -> Self {
        Manager { root: root.into(), max_open, open: HashMap::new(), lru: BTreeMap::new(), tick: 0, mmap: 0, readers: BTreeMap::new(), max_readers: usize::MAX }
    }
    /// A reader for an open store: opened lazily; when `max_readers` are open, the least recently
    /// used store's reader is closed first. Returns whether a reader was opened.
    fn ensure_reader(&mut self, i: usize) -> R<bool> {
        let tick = self.open[&i].tick;
        if self.open[&i].r.is_some() {
            if let Some(old) = self.readers.iter().find(|(_, v)| **v == i).map(|(k, _)| *k) {
                self.readers.remove(&old);
            }
            self.readers.insert(tick, i);
            return Ok(false);
        }
        if self.readers.len() >= self.max_readers {
            let (&k, &v) = self.readers.iter().next().unwrap();
            self.readers.remove(&k);
            if let Some(s) = self.open.get_mut(&v) {
                s.r = None;
            }
        }
        let r = open_reader(&self.path(i), CACHE_KIB, self.mmap)?;
        self.open.get_mut(&i).unwrap().r = Some(r);
        self.readers.insert(tick, i);
        Ok(true)
    }
    fn path(&self, i: usize) -> String {
        format!("{}/agents/{}/memory.db", self.root, agent_dir(i))
    }
    fn close_store(s: Store) -> R<()> {
        drop(s.r);
        s.w.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").map_err(e)?;
        drop(s.w);
        Ok(())
    }
    /// Gets an open store, opening it (and evicting the least recently used one) on a miss.
    fn get(&mut self, i: usize, tm: &mut Timing) -> R<&mut Store> {
        self.tick += 1;
        if let Some(s) = self.open.get_mut(&i) {
            self.lru.remove(&s.tick);
            s.tick = self.tick;
            self.lru.insert(self.tick, i);
            return Ok(self.open.get_mut(&i).unwrap());
        }
        tm.missed = true;
        if self.open.len() >= self.max_open {
            let (&old_tick, &victim) = self.lru.iter().next().unwrap();
            self.lru.remove(&old_tick);
            let s = self.open.remove(&victim).unwrap();
            if let Some(k) = self.readers.iter().find(|(_, v)| **v == victim).map(|(k, _)| *k) {
                self.readers.remove(&k);
            }
            let t = Instant::now();
            Self::close_store(s)?;
            tm.close = t.elapsed();
        }
        let t = Instant::now();
        let w = open_writer(&self.path(i), Sync::Full, CACHE_KIB, self.mmap, Some(&agent_id(i)))?;
        tm.open = t.elapsed();
        self.open.insert(i, Store { w, r: None, tick: self.tick });
        self.lru.insert(self.tick, i);
        Ok(self.open.get_mut(&i).unwrap())
    }
    fn close_all(&mut self) {
        self.readers.clear();
        for (_, s) in self.open.drain() {
            let _ = Self::close_store(s);
        }
        self.lru.clear();
    }
}

/// A recall-like read: exact name resolution (H1), lexical top-N with the join and filter of H16,
/// and the recent short-term set (H11). Returns the number of rows.
fn recall(c: &Connection, q: &str, name_key: &str) -> R<usize> {
    let mut n = 0;
    let mut st = c.prepare_cached("SELECT rid FROM nodes WHERE name_key = ?1 AND disambig = '' AND merged_into IS NULL").map_err(e)?;
    n += st.query_map(params![name_key], |r| r.get::<_, i64>(0)).map_err(e)?.count();
    let mut st = c
        .prepare_cached(
            "SELECT m.rid, m.ref, m.text, m.salience, m.recorded_at, f.score
             FROM (SELECT rowid, bm25(memory_fts) AS score FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY score LIMIT 40) f
             JOIN memories m ON m.rid = f.rowid
             WHERE m.status IN (2,3,4) AND (m.valid_to IS NULL OR m.valid_to > ?2)
             ORDER BY f.score LIMIT 10",
        )
        .map_err(e)?;
    n += st.query_map(params![q, 1_700_000_000_000i64 + 400 * 86_400_000], |r| r.get::<_, i64>(0)).map_err(e)?.count();
    let mut st = c.prepare_cached("SELECT rid, ref, text FROM memories WHERE status IN (1,2,3,4) ORDER BY recorded_at DESC LIMIT 20").map_err(e)?;
    n += st.query_map([], |r| r.get::<_, i64>(0)).map_err(e)?.count();
    Ok(n)
}

fn query_for(g: &TextGen, r: &mut Rng) -> (String, String) {
    // Two content terms joined with OR, skipping the most frequent ranks (the design drops frequent
    // terms from mixed queries, storage §10.3).
    let mut terms = vec![];
    while terms.len() < 2 {
        let t = g.term(r);
        if t.len() > 3 {
            terms.push(t);
        }
    }
    let nd = 2 + r.below(999) as usize;
    let key = format!("{} {} {nd}", word(500 + (nd * 7) % 20_000), word(1000 + (nd * 13) % 25_000));
    (format!("{} OR {}", terms[0], terms[1]), key)
}

fn write_one(c: &Connection, g: &TextGen, r: &mut Rng, rid: i64) -> R<()> {
    let op = RememberOp {
        rid,
        text: g.gist(r),
        detail: None,
        session: format!("sess-{}", 1 + r.below(20)),
        caller: "dev_fleet".into(),
        idem: format!("fleet-{rid}"),
        now: now_ms(),
        poison: false,
    };
    c.execute_batch("BEGIN IMMEDIATE; SAVEPOINT op").map_err(e)?;
    remember(c, &op)?;
    c.execute_batch("RELEASE op; COMMIT").map_err(e)
}

fn cmd_footprint(a: &[String]) {
    let root: String = arg(a, "--root", "data/fleet".into());
    let n_open: usize = arg(a, "--open", 256);
    let stores: usize = arg(a, "--stores", 2000);
    let mut m = Manager::new(&root, n_open);
    let g = TextGen::new();
    let mut r = Rng::new(3);
    let (fd0, rss0, anon0) = (open_fds(), rss_kib(), rss_anon_kib());
    let mut tm = Timing::default();
    let pick: Vec<usize> = (0..n_open).map(|k| (k * 7919) % stores).collect();
    for &i in &pick {
        m.get(i, &mut tm).unwrap();
    }
    let (fd1, rss1, anon1) = (open_fds(), rss_kib(), rss_anon_kib());
    for &i in &pick {
        let (q, key) = query_for(&g, &mut r);
        let s = m.open.get_mut(&i).unwrap();
        let path = format!("{root}/agents/{}/memory.db", agent_dir(i));
        if s.r.is_none() {
            s.r = Some(open_reader(&path, CACHE_KIB, 0).unwrap());
        }
        recall(s.r.as_ref().unwrap(), &q, &key).unwrap();
    }
    let (fd2, rss2, anon2) = (open_fds(), rss_kib(), rss_anon_kib());
    for (k, &i) in pick.iter().enumerate() {
        let s = m.open.get_mut(&i).unwrap();
        write_one(&s.w, &g, &mut r, 50_000_000 + k as i64).unwrap();
    }
    let (fd3, rss3, anon3) = (open_fds(), rss_kib(), rss_anon_kib());
    // Reads that fill each store's page cache (2 MiB per connection): 20 different queries each.
    for &i in &pick {
        let s = m.open.get_mut(&i).unwrap();
        for _ in 0..20 {
            let (q, key) = query_for(&g, &mut r);
            recall(s.r.as_ref().unwrap(), &q, &key).unwrap();
        }
    }
    let (fd4, rss4, anon4) = (open_fds(), rss_kib(), rss_anon_kib());
    let per = |a: u64, b: u64| (b as f64 - a as f64) / n_open as f64;
    let j = serde_json::json!({
        "open_stores": n_open, "baseline": {"fds": fd0, "rss_kib": rss0, "anon_kib": anon0},
        "after_open_writer": {"fds": fd1, "rss_kib": rss1, "anon_kib": anon1, "fds_per_store": per(fd0 as u64, fd1 as u64), "rss_kib_per_store": per(rss0, rss1)},
        "after_reader_and_one_recall": {"fds": fd2, "rss_kib": rss2, "anon_kib": anon2, "fds_per_store": per(fd0 as u64, fd2 as u64), "rss_kib_per_store": per(rss0, rss2)},
        "after_one_write": {"fds": fd3, "rss_kib": rss3, "anon_kib": anon3, "fds_per_store": per(fd0 as u64, fd3 as u64), "rss_kib_per_store": per(rss0, rss3)},
        "after_20_recalls_each": {"fds": fd4, "rss_kib": rss4, "anon_kib": anon4, "fds_per_store": per(fd0 as u64, fd4 as u64), "rss_kib_per_store": per(rss0, rss4), "file_kib": rss_file_kib(), "shmem_kib": rss_shmem_kib()},
    });
    println!("{}", serde_json::to_string_pretty(&j).unwrap());
    m.close_all();
    let fd5 = open_fds();
    println!("after closing all: fds {fd5}, rss {} KiB", rss_kib());
}

fn cmd_opencost(a: &[String]) {
    let root: String = arg(a, "--root", "data/fleet".into());
    let n: usize = arg(a, "--n", 200);
    let stores: usize = arg(a, "--stores", 2000);
    let g = TextGen::new();
    let mut r = Rng::new(11);
    let pick: Vec<usize> = (0..n).map(|k| (k * 104729 + 17) % stores).collect();
    let path = |i: usize| format!("{root}/agents/{}/memory.db", agent_dir(i));
    let mut out = serde_json::Map::new();
    for mode in ["cold", "warm"] {
        if mode == "cold" {
            for &i in &pick {
                evict_db(&path(i));
            }
        } else {
            for &i in &pick {
                let _ = std::fs::read(path(i)); // whole file in the OS page cache
            }
        }
        let load = wait_for_quiet(1.5, &format!("open cost ({mode})"));
        let (mut open, mut first, mut total, mut close, mut res) = (vec![], vec![], vec![], vec![], vec![]);
        for &i in &pick {
            res.push(resident_fraction(&path(i)));
            let (q, key) = query_for(&g, &mut r);
            let t = Instant::now();
            let w = open_writer(&path(i), Sync::Full, CACHE_KIB, 0, Some(&agent_id(i))).unwrap();
            let t1 = t.elapsed();
            let rd = open_reader(&path(i), CACHE_KIB, 0).unwrap();
            recall(&rd, &q, &key).unwrap();
            let t2 = t.elapsed();
            open.push(t1);
            first.push(t2 - t1);
            total.push(t2);
            let tc = Instant::now();
            drop(rd);
            w.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
            drop(w);
            close.push(tc.elapsed());
        }
        let avg_res = res.iter().sum::<f64>() / res.len() as f64;
        let (so, sf, st, sc) = (stats(&mut open), stats(&mut first), stats(&mut total), stats(&mut close));
        println!("{mode}: load {load:.2}, resident before open {:.0} %", avg_res * 100.0);
        println!("  open + pragmas + schema check: {}", so.ms());
        println!("  + reader open + first recall:  {}", sf.ms());
        println!("  total first request:           {}", st.ms());
        println!("  close (checkpoint TRUNCATE):   {}", sc.ms());
        out.insert(mode.into(), serde_json::json!({"load1": load, "resident_fraction": avg_res, "open_schema_check": so.json(), "reader_and_first_recall": sf.json(), "total": st.json(), "close": sc.json()}));
    }
    println!("{}", serde_json::Value::Object(out));
}

fn cmd_run(a: &[String]) {
    let root: String = arg(a, "--root", "data/fleet".into());
    let zipf_s: f64 = arg(a, "--zipf", 1.0);
    let n_req: usize = arg(a, "--requests", 30_000);
    let warm: usize = arg(a, "--warmup", 5_000);
    let writes: f64 = arg(a, "--writes", 0.1);
    let stores: usize = arg(a, "--stores", 2000);
    let max_open: usize = arg(a, "--max-open", 256);
    let sample_res = flag(a, "--residency");
    let g = TextGen::new();
    let mut r = Rng::new(21 + (zipf_s * 100.0) as u64);
    // Random permutation: agent popularity is not file order.
    let mut perm: Vec<usize> = (0..stores).collect();
    for i in (1..stores).rev() {
        let j = r.below(i as u64 + 1) as usize;
        perm.swap(i, j);
    }
    let z = Zipf::new(stores, zipf_s);
    let mut m = Manager::new(&root, max_open);
    m.max_readers = arg(a, "--readers", 64usize);
    let mut reader_opens_on_hit = 0usize;
    // Unique across runs on the same stores (rids of earlier runs stay in the files).
    let mut next_rid = now_ms() * 1000;
    let load = wait_for_quiet(1.5, &format!("fleet run zipf {zipf_s}"));
    let (mut hit_r, mut hit_w, mut miss_r, mut miss_w, mut miss_cold, mut miss_warm, mut closes, mut opens) = (vec![], vec![], vec![], vec![], vec![], vec![], vec![], vec![]);
    let (mut hits, mut misses) = (0usize, 0usize);
    let t_all = Instant::now();
    for k in 0..(warm + n_req) {
        let agent = perm[z.sample(&mut r)];
        let is_write = r.chance(writes);
        let (q, key) = query_for(&g, &mut r);
        let res = if sample_res && !m.open.contains_key(&agent) && k >= warm { resident_fraction(&format!("{root}/agents/{}/memory.db", agent_dir(agent))) } else { -1.0 };
        let mut tm = Timing::default();
        let t = Instant::now();
        m.get(agent, &mut tm).unwrap();
        if is_write {
            next_rid += 1;
            write_one(&m.open[&agent].w, &g, &mut r, next_rid).unwrap();
        } else {
            if m.ensure_reader(agent).unwrap() && !tm.missed {
                reader_opens_on_hit += 1;
            }
            recall(m.open[&agent].r.as_ref().unwrap(), &q, &key).unwrap();
        }
        // The eviction (checkpoint + close of another store) is reported separately: a server
        // would do it off the request path.
        let lat = t.elapsed() - tm.close;
        if k < warm {
            continue;
        }
        if tm.missed {
            misses += 1;
            opens.push(tm.open);
            if tm.close > Duration::ZERO {
                closes.push(tm.close);
            }
            if is_write { miss_w.push(lat) } else { miss_r.push(lat) }
            if res >= 0.0 {
                if res < 0.5 { miss_cold.push(lat) } else { miss_warm.push(lat) }
            }
        } else {
            hits += 1;
            if is_write { hit_w.push(lat) } else { hit_r.push(lat) }
        }
    }
    let wall = t_all.elapsed();
    let rate = hits as f64 / (hits + misses) as f64;
    let j = serde_json::json!({
        "zipf_s": zipf_s, "stores": stores, "max_open": max_open, "requests": n_req, "warmup": warm, "write_fraction": writes, "load1": load,
        "hit_rate": rate, "hits": hits, "misses": misses, "wall_s": wall.as_secs_f64(),
        "hit_read": stats(&mut hit_r).json(), "hit_write": stats(&mut hit_w).json(),
        "miss_read": stats(&mut miss_r).json(), "miss_write": stats(&mut miss_w).json(),
        "miss_cold_lt50pct_resident": stats(&mut miss_cold).json(), "miss_warm": stats(&mut miss_warm).json(),
        "open_on_miss": stats(&mut opens).json(), "evict_close": stats(&mut closes).json(),
        "fds_end": open_fds(), "rss_kib_end": rss_kib(), "open_stores_end": m.open.len(), "max_readers": m.max_readers,
        "reader_connections_end": m.readers.len(), "reader_opens_on_hits": reader_opens_on_hit,
    });
    println!("{}", serde_json::to_string_pretty(&j).unwrap());
    m.close_all();
}

fn cmd_migrate(a: &[String]) {
    let root: String = arg(a, "--root", "data/fleet".into());
    let stores: usize = arg(a, "--stores", 2000);
    let sample: usize = arg(a, "--backup-sample", 50);
    let from: usize = arg(a, "--from", 0);
    let path = |i: usize| format!("{root}/agents/{}/memory.db", agent_dir(i));
    let resident: f64 = (from..stores).step_by(10).map(|i| resident_fraction(&path(i))).sum::<f64>() / ((stores - from) as f64 / 10.0).ceil();
    let load = wait_for_quiet(1.5, "lazy migration of all stores");
    let (mut t_open, mut t_step, mut t_quick, mut t_fk, mut t_close, mut t_total, mut t_backup) = (vec![], vec![], vec![], vec![], vec![], vec![], vec![]);
    let mut backup_bytes = 0u64;
    let t_all = Instant::now();
    for i in from..stores {
        let t = Instant::now();
        let c = open_writer(&path(i), Sync::Full, CACHE_KIB, 0, Some(&agent_id(i))).unwrap();
        let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        let t1 = t.elapsed();
        if i < from + sample {
            // §13: older -> backup (VACUUM INTO) first. Measured on a sample only (disk space).
            let b = format!("{root}/agents/{}/backups", agent_dir(i));
            std::fs::create_dir_all(&b).unwrap();
            let bp = format!("{b}/memory.pre-v2.db");
            let _ = std::fs::remove_file(&bp);
            let tb = Instant::now();
            c.execute(&format!("VACUUM INTO '{bp}'"), []).unwrap();
            t_backup.push(tb.elapsed());
            backup_bytes += file_size(&bp);
            let _ = std::fs::remove_file(&bp);
        }
        let t2 = Instant::now();
        if v == 1 {
            c.execute_batch("BEGIN IMMEDIATE; ALTER TABLE memories ADD COLUMN spike_v2 INTEGER; PRAGMA user_version = 2; COMMIT;").unwrap();
        }
        let t3 = Instant::now();
        let qc: String = c.query_row("PRAGMA quick_check", [], |r| r.get(0)).unwrap();
        assert_eq!(qc, "ok");
        let t4 = Instant::now();
        let fk: i64 = c.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get(0)).unwrap();
        assert_eq!(fk, 0);
        let t5 = Instant::now();
        c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        drop(c);
        let t6 = Instant::now();
        t_open.push(t1);
        t_step.push(t3 - t2);
        t_quick.push(t4 - t3);
        t_fk.push(t5 - t4);
        t_close.push(t6 - t5);
        t_total.push(t.elapsed() - if i < from + sample { *t_backup.last().unwrap() } else { Duration::ZERO });
        if i % 250 == 249 {
            eprintln!("migrated {} stores, {:.0} s", i + 1, t_all.elapsed().as_secs_f64());
        }
    }
    let wall = t_all.elapsed();
    let j = serde_json::json!({
        "stores": stores - from, "from": from, "load1_before": load, "resident_fraction_sampled_before": resident, "wall_s": wall.as_secs_f64(),
        "open_and_version_check": stats(&mut t_open).json(), "migration_step": stats(&mut t_step).json(), "quick_check": stats(&mut t_quick).json(),
        "foreign_key_check": stats(&mut t_fk).json(), "checkpoint_close": stats(&mut t_close).json(), "per_store_total_without_backup": stats(&mut t_total).json(),
        "backup_vacuum_into_sample": stats(&mut t_backup).json(), "backup_mean_bytes": if sample > 0 { backup_bytes / sample as u64 } else { 0 },
        "load1_after": loadavg().0,
    });
    println!("{}", serde_json::to_string_pretty(&j).unwrap());
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(|s| s.as_str()) {
        Some("gen") => cmd_gen(&a),
        Some("clone") => cmd_clone(&a),
        Some("footprint") => cmd_footprint(&a),
        Some("opencost") => cmd_opencost(&a),
        Some("run") => cmd_run(&a),
        Some("migrate") => cmd_migrate(&a),
        _ => eprintln!("usage: see the header of src/bin/fleet.rs"),
    }
}
