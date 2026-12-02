//! Crash test (S-3's, plus a vector table): a child process runs a durable write loop (memory rows
//! with a contentless FTS5 index maintained by trigger, a mention row, a 384-dim vector row and a
//! batch marker per transaction, synchronous = FULL) and prints an acknowledgement after each COMMIT
//! returns. The parent SIGKILLs it at a random moment, reopens the database and checks:
//! integrity_check, every acknowledged batch present, no partial batch, mentions and vectors
//! consistent with memories, FTS5 consistent with the table and, on libSQL, the vector index
//! consistent with its table (shadow rows = vector rows, no orphan or missing key, the last
//! acknowledged vector and 20 random ones found by vector_top_k as their own nearest neighbour).
//!
//! Usage: crash [--iters 50] [--dir data/crash] [--index "'compress_neighbors=float1bit'"]
//!        crash child <path> <first_seq> <seed> <index opts>     (internal)

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use libsql_spike::*;

fn schema(index: &str) -> String {
    let mut s = String::from("CREATE TABLE IF NOT EXISTS m (rid INTEGER PRIMARY KEY, text TEXT NOT NULL, search_extra TEXT NOT NULL DEFAULT '', status INTEGER NOT NULL);
CREATE VIRTUAL TABLE IF NOT EXISTS m_fts USING fts5(text, search_extra, content = '', contentless_delete = 1, tokenize = 'porter unicode61 remove_diacritics 2');
CREATE TRIGGER IF NOT EXISTS m_ai AFTER INSERT ON m BEGIN INSERT INTO m_fts(rowid, text, search_extra) VALUES (new.rid, new.text, new.search_extra); END;
CREATE TABLE IF NOT EXISTS mentions (node INTEGER NOT NULL, memory INTEGER NOT NULL REFERENCES m(rid) ON DELETE CASCADE, PRIMARY KEY (node, memory)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS batches (end_seq INTEGER PRIMARY KEY, n INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS vecs (rid INTEGER PRIMARY KEY REFERENCES m(rid) ON DELETE CASCADE, vec F32_BLOB(384) NOT NULL);
");
    if ENGINE == "libsql" && !index.is_empty() {
        s.push_str(&format!("CREATE INDEX IF NOT EXISTS vecs_idx ON vecs(libsql_vector_idx(vec, {index}));\n"));
    }
    s
}

fn open(path: &str) -> R<Db> {
    let e = Db::open(path)?;
    e.query("PRAGMA journal_mode = WAL", &[])?;
    e.query("PRAGMA synchronous = FULL", &[])?;
    e.query("PRAGMA foreign_keys = ON", &[])?;
    Ok(e)
}

fn child(path: &str, first: i64, seed: u64, index: &str) {
    let e = open(path).unwrap();
    e.batch(&schema(index)).unwrap();
    let g = Gen::new(20_000);
    let mut rng = Rng::new(seed);
    let mut seq = first;
    let out = std::io::stdout();
    println!("ready");
    out.lock().flush().unwrap();
    loop {
        let u = rng.unit();
        // Same mix as S-3 (70 % one row, 20 % 2-20, 10 % 100-500).
        let b = if u < 0.7 { 1 } else if u < 0.9 { 2 + rng.below(19) as i64 } else { 100 + rng.below(401) as i64 };
        e.batch("BEGIN IMMEDIATE").unwrap();
        let mut k = 0;
        while k < b {
            let c = (b - k).min(100);
            let mut sql = String::from("INSERT INTO m (rid, text, search_extra, status) VALUES ");
            let mut ms = String::from("INSERT INTO mentions (node, memory) VALUES ");
            let mut p = vec![];
            for j in 0..c {
                let rid = seq + k + j;
                if j > 0 {
                    sql.push(',');
                    ms.push(',');
                }
                sql.push_str(&format!("(?{}, ?{}, 'alltoken', 2)", 2 * j + 1, 2 * j + 2));
                ms.push_str(&format!("({}, {rid})", rid % 997));
                p.push(V::I(rid));
                p.push(V::T(format!("{} tok{rid}", g.memory(rid).text)));
            }
            e.exec(&sql, &p).unwrap();
            e.exec(&ms, &[]).unwrap();
            for j in 0..c {
                let rid = seq + k + j;
                e.exec("INSERT INTO vecs (rid, vec) VALUES (?1, ?2)", &[V::I(rid), V::B(f32_blob(&g.vector(rid)))]).unwrap();
            }
            k += c;
        }
        seq += b;
        e.exec("INSERT INTO batches (end_seq, n) VALUES (?1, ?2)", &[V::I(seq - 1), V::I(b)]).unwrap();
        e.batch("COMMIT").unwrap();
        println!("ack {}", seq - 1);
        out.lock().flush().unwrap();
    }
}

fn main() {
    let v: Vec<String> = std::env::args().collect();
    if v.get(1).map(|s| s.as_str()) == Some("child") {
        child(&v[2], v[3].parse().unwrap(), v[4].parse().unwrap(), &v[5]);
        return;
    }
    let mut iters = 50;
    let mut dir = "data/crash".to_string();
    let mut index = "'compress_neighbors=float1bit'".to_string();
    let mut i = 1;
    while i < v.len() {
        match v[i].as_str() {
            "--iters" => { iters = v[i + 1].parse().unwrap(); i += 1; }
            "--dir" => { dir = v[i + 1].clone(); i += 1; }
            "--index" => { index = v[i + 1].clone(); i += 1; }
            x => panic!("unknown arg {x}"),
        }
        i += 1;
    }
    if ENGINE != "libsql" {
        index.clear();
    }
    std::fs::create_dir_all(&dir).unwrap();
    let path = format!("{dir}/crash_{ENGINE}.db");
    remove_db(&path);
    let exe = std::env::current_exe().unwrap();
    let mut rng = Rng::new(99);
    let mut next = 1i64;
    let mut failures = 0;
    let mut total_acked = 0i64;
    let mut reopen_ms = vec![];
    let g = Gen::new(20_000);
    println!("# crash test: {}, {iters} SIGKILLs during a write loop (synchronous = FULL, FTS5, vector table{}; batches of 1-500 rows)",
        engine_version(), if index.is_empty() { " without index".to_string() } else { format!(" with libsql_vector_idx(vec, {index})") });
    for it in 0..iters {
        let mut ch = Command::new(&exe)
            .args(["child", &path, &next.to_string(), &(1000 + it).to_string(), &index])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = ch.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                match line {
                    Ok(l) => { if tx.send(l).is_err() { break; } }
                    Err(_) => break,
                }
            }
        });
        let start = Instant::now();
        loop {
            match rx.recv_timeout(Duration::from_secs(120)) {
                Ok(l) if l == "ready" => break,
                Ok(_) => {}
                Err(_) => panic!("child did not start"),
            }
            if start.elapsed() > Duration::from_secs(120) { panic!("child did not start"); }
        }
        let run_for = Duration::from_millis(200 + rng.below(1800));
        std::thread::sleep(run_for);
        ch.kill().unwrap(); // SIGKILL
        let status = ch.wait().unwrap();
        reader.join().unwrap();
        let mut max_acked = next - 1;
        let mut acks = 0;
        while let Ok(l) = rx.try_recv() {
            if let Some(x) = l.strip_prefix("ack ") {
                max_acked = max_acked.max(x.parse().unwrap());
                acks += 1;
            }
        }
        let wal = file_size(&format!("{path}-wal"));
        let t = Instant::now();
        let e = match open(&path) {
            Ok(e) => e,
            Err(err) => {
                println!("iter {it}: REOPEN FAILED: {err}");
                failures += 1;
                break;
            }
        };
        let first_q = e.query("SELECT count(*), coalesce(max(rid), 0) FROM m", &[]);
        reopen_ms.push(t.elapsed());
        let (count, max_rid) = match first_q {
            Ok(r) => (r[0][0].i(), r[0][1].i()),
            Err(err) => {
                println!("iter {it}: QUERY FAILED after reopen: {err}");
                failures += 1;
                break;
            }
        };
        let ic = e.query("PRAGMA integrity_check", &[]).map(|r| r.iter().map(|x| x[0].t()).collect::<Vec<_>>().join(";")).unwrap_or_else(|x| x);
        let max_batch = e.one("SELECT coalesce(max(end_seq), 0) FROM batches", &[]).map(|v| v.i()).unwrap_or(-1);
        let mentions = e.one("SELECT count(*) FROM mentions", &[]).map(|v| v.i()).unwrap_or(-1);
        let vecs = e.one("SELECT count(*) FROM vecs", &[]).map(|v| v.i()).unwrap_or(-1);
        let fts_all = e.one("SELECT count(*) FROM m_fts WHERE m_fts MATCH 'alltoken'", &[]).map(|v| v.i()).unwrap_or(-1);
        let fts_last = if max_acked > 0 { e.one(&format!("SELECT count(*) FROM m_fts WHERE m_fts MATCH 'tok{max_acked}'"), &[]).map(|v| v.i()).unwrap_or(-1) } else { 1 };
        // Vector index consistency (libSQL with an index only).
        let (mut idx_ok, mut idx_note) = (true, String::from("no index"));
        if !index.is_empty() && count > 0 {
            let shadow = e.one("SELECT count(*) FROM vecs_idx_shadow", &[]).map(|v| v.i()).unwrap_or(-1);
            let orphans = e.one("SELECT count(*) FROM vecs_idx_shadow s LEFT JOIN vecs v ON v.rid = s.index_key WHERE v.rid IS NULL", &[]).map(|v| v.i()).unwrap_or(-1);
            let missing = e.one("SELECT count(*) FROM vecs v LEFT JOIN vecs_idx_shadow s ON s.index_key = v.rid WHERE s.index_key IS NULL", &[]).map(|v| v.i()).unwrap_or(-1);
            let mut probes: Vec<i64> = (0..20).map(|_| 1 + rng.below(count as u64) as i64).collect();
            if max_acked > 0 {
                probes.push(max_acked);
            }
            let mut self_found = 0;
            for r in &probes {
                let q = V::B(f32_blob(&g.vector(*r)));
                let ids: Vec<i64> = e.query("SELECT id FROM vector_top_k('vecs_idx', ?1, 10)", &[q]).map(|rows| rows.iter().map(|x| x[0].i()).collect()).unwrap_or_default();
                if ids.contains(r) {
                    self_found += 1;
                }
            }
            idx_ok = shadow == vecs && orphans == 0 && missing == 0 && self_found == probes.len();
            idx_note = format!("index rows {shadow}, orphans {orphans}, missing {missing}, self-match in top-10 {self_found}/{}", probes.len());
        }
        let ok = ic == "ok" && max_rid >= max_acked && count == max_rid && max_batch == max_rid && mentions == count && vecs == count && fts_all == count && fts_last == 1 && idx_ok;
        if !ok {
            failures += 1;
        }
        println!(
            "iter {it:2}: ran {:>4} ms, {acks:>4} acks, killed ({status}); wal {wal:>9} B; reopen+first query {:>6.1} ms; rows {count} (max acked {max_acked}, max rid {max_rid}, last batch end {max_batch}); mentions {mentions}; vectors {vecs}; fts(all) {fts_all}; fts(last acked) {fts_last}; {idx_note}; integrity {ic}; {}",
            run_for.as_millis(), reopen_ms.last().unwrap().as_secs_f64() * 1e3, if ok { "OK" } else { "FAIL" }
        );
        total_acked += acks;
        next = max_rid + 1;
        drop(e);
    }
    let s = stats(&mut reopen_ms);
    println!("\nsummary: {}: {iters} kills, {failures} failures, {total_acked} acknowledged transactions, final rows {}; reopen + first query {}", engine_version(), next - 1, s.ms());
}
