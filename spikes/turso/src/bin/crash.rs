//! Crash test: a child process runs a durable write loop (memory rows with an FTS index, a mention
//! row and a batch marker per transaction, synchronous = FULL) and prints an acknowledgement after
//! each COMMIT returns. The parent SIGKILLs it at a random moment, reopens the database and checks:
//! integrity_check, every acknowledged batch present, no partial batch, mentions consistent with
//! memories, and the FTS index consistent with the table (row count and the last acknowledged
//! row's unique token).
//!
//! Usage: crash --engine turso|sqlite [--iters 50] [--dir data/crash]
//!        crash child <engine> <path> <first_seq> <seed>     (internal)

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use turso_spike::*;

const SCHEMA_TURSO: &str = "CREATE TABLE IF NOT EXISTS m (rid INTEGER PRIMARY KEY, text TEXT NOT NULL, search_extra TEXT NOT NULL DEFAULT '', status INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS m_fts ON m USING fts (text, search_extra);
CREATE TABLE IF NOT EXISTS mentions (node INTEGER NOT NULL, memory INTEGER NOT NULL REFERENCES m(rid) ON DELETE CASCADE, PRIMARY KEY (node, memory));
CREATE TABLE IF NOT EXISTS batches (end_seq INTEGER PRIMARY KEY, n INTEGER NOT NULL);";

const SCHEMA_SQLITE: &str = "CREATE TABLE IF NOT EXISTS m (rid INTEGER PRIMARY KEY, text TEXT NOT NULL, search_extra TEXT NOT NULL DEFAULT '', status INTEGER NOT NULL);
CREATE VIRTUAL TABLE IF NOT EXISTS m_fts USING fts5(text, search_extra, content = '', contentless_delete = 1, tokenize = 'porter unicode61 remove_diacritics 2');
CREATE TRIGGER IF NOT EXISTS m_ai AFTER INSERT ON m BEGIN INSERT INTO m_fts(rowid, text, search_extra) VALUES (new.rid, new.text, new.search_extra); END;
CREATE TABLE IF NOT EXISTS mentions (node INTEGER NOT NULL, memory INTEGER NOT NULL REFERENCES m(rid) ON DELETE CASCADE, PRIMARY KEY (node, memory)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS batches (end_seq INTEGER PRIMARY KEY, n INTEGER NOT NULL);";

fn open(engine: &str, path: &str) -> R<Box<dyn Engine>> {
    let e: Box<dyn Engine> = if engine == "turso" {
        Box::new(TursoEngine::open(path, &TursoOpts { index_method: true, ..Default::default() })?)
    } else {
        Box::new(SqliteEngine::open(path)?)
    };
    e.query("PRAGMA journal_mode = WAL", &[])?;
    e.query("PRAGMA synchronous = FULL", &[])?;
    e.query("PRAGMA foreign_keys = ON", &[])?;
    Ok(e)
}

fn fts_count(engine: &str, term: &str) -> String {
    if engine == "turso" {
        format!("SELECT count(*) FROM m WHERE fts_match(text, search_extra, '{term}')")
    } else {
        format!("SELECT count(*) FROM m_fts WHERE m_fts MATCH '{term}'")
    }
}

fn child(engine: &str, path: &str, first: i64, seed: u64) {
    let e = open(engine, path).unwrap();
    e.batch(if engine == "turso" { SCHEMA_TURSO } else { SCHEMA_SQLITE }).unwrap();
    let g = Gen::new(20_000);
    let mut rng = Rng::new(seed);
    let mut seq = first;
    let out = std::io::stdout();
    println!("ready");
    out.lock().flush().unwrap();
    loop {
        let u = rng.unit();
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
                let text = format!("{} tok{rid}", g.memory(rid).text);
                p.push(V::I(rid));
                p.push(V::T(text));
            }
            e.exec(&sql, &p).unwrap();
            e.exec(&ms, &[]).unwrap();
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
        child(&v[2], &v[3], v[4].parse().unwrap(), v[5].parse().unwrap());
        return;
    }
    let mut engine = "turso".to_string();
    let mut iters = 50;
    let mut dir = "data/crash".to_string();
    let mut i = 1;
    while i < v.len() {
        match v[i].as_str() {
            "--engine" => { engine = v[i + 1].clone(); i += 1; }
            "--iters" => { iters = v[i + 1].parse().unwrap(); i += 1; }
            "--dir" => { dir = v[i + 1].clone(); i += 1; }
            x => panic!("unknown arg {x}"),
        }
        i += 1;
    }
    std::fs::create_dir_all(&dir).unwrap();
    let path = format!("{dir}/crash_{engine}.db");
    remove_db(&path);
    let exe = std::env::current_exe().unwrap();
    let mut rng = Rng::new(99);
    let mut next = 1i64;
    let mut failures = 0;
    let mut total_acked = 0i64;
    let mut reopen_ms = vec![];
    println!("# crash test: {engine}, {iters} SIGKILLs during a write loop (synchronous = FULL, FTS index, batches of 1-500 rows)");
    for it in 0..iters {
        let mut ch = Command::new(&exe)
            .args(["child", &engine, &path, &next.to_string(), &(1000 + it).to_string()])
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
        // Wait for "ready", then let it write for a random 0.2-2.0 s.
        let start = Instant::now();
        loop {
            match rx.recv_timeout(Duration::from_secs(60)) {
                Ok(l) if l == "ready" => break,
                Ok(_) => {}
                Err(_) => panic!("child did not start"),
            }
            if start.elapsed() > Duration::from_secs(60) { panic!("child did not start"); }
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
        // Reopen and verify.
        let t = Instant::now();
        let e = match open(&engine, &path) {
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
        let fts_all = e.one(&fts_count(&engine, "alltoken"), &[]).map(|v| v.i()).unwrap_or(-1);
        let fts_last = if max_acked > 0 { e.one(&fts_count(&engine, &format!("tok{max_acked}")), &[]).map(|v| v.i()).unwrap_or(-1) } else { 1 };
        let ok = ic == "ok" && max_rid >= max_acked && count == max_rid && max_batch == max_rid && mentions == count && fts_all == count && fts_last == 1;
        if !ok {
            failures += 1;
        }
        println!(
            "iter {it:2}: ran {:>4} ms, {acks:>4} acks, killed ({status}); wal {wal:>9} B; reopen+first query {:>6.1} ms; rows {count} (max acked {max_acked}, max rid {max_rid}, last batch end {max_batch}); mentions {mentions}; fts(all) {fts_all}; fts(last acked) {fts_last}; integrity {ic}; {}",
            run_for.as_millis(), reopen_ms.last().unwrap().as_secs_f64() * 1e3, if ok { "OK" } else { "FAIL" }
        );
        total_acked += acks;
        next = max_rid + 1;
        drop(e);
    }
    let s = stats(&mut reopen_ms);
    println!("\nsummary: {engine}: {iters} kills, {failures} failures, {total_acked} acknowledged transactions, final rows {}; reopen + first query {}", next - 1, s.ms());
}
