//! Part 1: power loss on SQLite and on the light CLI's spool, with LazyFS.
//!
//! LazyFS (a FUSE file system) keeps every write in its own page cache until the application
//! fsyncs; `lazyfs::clear-cache` drops whatever was not fsynced, which is what a power cut does to
//! the OS page cache. Each iteration: start a writer child on the LazyFS mount, let it write for a
//! random time, SIGKILL it (the process dies like the machine would), clear LazyFS's cache (the
//! unsynced data is lost), reopen and verify.
//!
//! Usage:
//!   powerloss sqlite --mnt <lazyfs mount> --fifo <faults fifo> --done <completed fifo> [--iters 50] [--sync full|normal] [--name x]
//!   powerloss spool  --mnt <lazyfs mount> --fifo <..> --done <..> [--iters 50] [--no-fsync]
//!   powerloss spool-bench --dir <dir on the real disk> [--n 2000]
//!   (internal) powerloss child-sqlite <path> <first_rid> <first_batch> <seed> <sync>
//!   (internal) powerloss child-spool <dir> <first_idx> <seed> <fsync 0|1>

use fleet_durability_spike::*;
use rusqlite::{Connection, params};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const POISON_BASE: i64 = 1_000_000_000;

fn clear_cache(fifo: &str, done: &str) -> Duration {
    use std::os::unix::fs::OpenOptionsExt;
    let t = Instant::now();
    // The completed-FIFO must already have a reader when LazyFS writes to it (it opens it
    // non-blocking and drops the notification otherwise), so open it before sending the command.
    let mut d = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(done).expect("open done fifo");
    {
        let mut f = std::fs::OpenOptions::new().write(true).open(fifo).expect("open faults fifo");
        f.write_all(b"lazyfs::clear-cache\n").unwrap();
    }
    let mut s = String::new();
    let mut buf = [0u8; 256];
    while !s.contains("finished::clear-cache") {
        match d.read(&mut buf) {
            Ok(n) if n > 0 => s.push_str(&String::from_utf8_lossy(&buf[..n])),
            _ => std::thread::sleep(Duration::from_millis(2)),
        }
        if t.elapsed() > Duration::from_secs(120) {
            panic!("no clear-cache completion from LazyFS");
        }
    }
    t.elapsed()
}

// ---------------------------------------------------------------------------------------------
// SQLite: group commit with a savepoint per operation (storage §7.3), design schema
// ---------------------------------------------------------------------------------------------

fn child_sqlite(path: &str, first_rid: i64, first_batch: i64, seed: u64, sync: Sync) {
    let c = open_writer(path, sync, 2048, 0, None).unwrap();
    let g = TextGen::new();
    let mut r = Rng::new(seed);
    let mut rid = first_rid;
    let mut batch = first_batch;
    let mut poison_id = POISON_BASE + (seed as i64) * 100_000;
    let out = std::io::stdout();
    println!("ready");
    out.lock().flush().unwrap();
    loop {
        let u = r.unit();
        let b = if u < 0.6 { 1 + r.below(4) } else if u < 0.95 { 5 + r.below(60) } else { 64 } as i64;
        c.execute_batch("BEGIN IMMEDIATE").unwrap();
        let first = rid;
        let mut failed = 0;
        for _ in 0..b {
            let poison = r.chance(0.02);
            let this = if poison {
                poison_id += 1;
                poison_id
            } else {
                rid
            };
            let text = if poison { format!("{} poisontoken tok{this}", g.gist(&mut r)) } else { format!("{} tok{this} alltoken", g.gist(&mut r)) };
            let op = RememberOp {
                rid: this,
                text,
                detail: if r.chance(0.1) { Some(format!("{} alldetail", g.detail(&mut r))) } else { None },
                session: format!("sess-{}", r.below(8)),
                caller: "dev_spike".into(),
                idem: format!("idem-{this}"),
                now: now_ms(),
                poison,
            };
            c.execute_batch("SAVEPOINT op").unwrap();
            match remember(&c, &op) {
                Ok(()) => {
                    c.execute_batch("RELEASE op").unwrap();
                    rid += 1;
                }
                Err(_) => {
                    c.execute_batch("ROLLBACK TO op; RELEASE op").unwrap();
                    failed += 1;
                }
            }
        }
        let n = rid - first;
        c.execute("INSERT INTO spike_batches (batch, first_rid, n, failed) VALUES (?1, ?2, ?3, ?4)", params![batch, first, n, failed]).unwrap();
        c.execute_batch("COMMIT").unwrap();
        // Acknowledged only now: the commit returned, so with synchronous = FULL the WAL is fsynced.
        println!("ack {batch} {first} {} {n} {failed}", rid - 1);
        out.lock().flush().unwrap();
        batch += 1;
    }
}

struct Verify {
    ok: bool,
    detail: String,
    rows: i64,
    max_rid: i64,
    max_batch: i64,
    lost_acked_ops: i64,
}

fn q1(c: &Connection, sql: &str) -> i64 {
    c.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(-1)
}

fn verify_sqlite(path: &str, acked: &[(i64, i64, i64, i64)]) -> Verify {
    let c = match open_writer(path, Sync::Full, 2048, 0, None) {
        Ok(c) => c,
        Err(x) => return Verify { ok: false, detail: format!("REOPEN FAILED: {x}"), rows: 0, max_rid: 0, max_batch: 0, lost_acked_ops: 0 },
    };
    let ic: String = c
        .prepare("PRAGMA integrity_check")
        .and_then(|mut s| s.query_map([], |r| r.get::<_, String>(0)).map(|it| it.filter_map(|x| x.ok()).collect::<Vec<_>>().join(";")))
        .unwrap_or_else(|x| x.to_string());
    let fk = q1(&c, "SELECT count(*) FROM pragma_foreign_key_check");
    let fts_ic = match c.execute("INSERT INTO memory_fts(memory_fts) VALUES ('integrity-check')", []) {
        Ok(_) => "ok".to_string(),
        Err(x) => x.to_string(),
    };
    let rows = q1(&c, "SELECT count(*) FROM memories");
    let max_rid = q1(&c, "SELECT coalesce(max(rid), 0) FROM memories WHERE rid < 1000000000");
    let poison_rows = q1(&c, "SELECT count(*) FROM memories WHERE rid >= 1000000000");
    let batch_sum = q1(&c, "SELECT coalesce(sum(n), 0) FROM spike_batches");
    let max_batch = q1(&c, "SELECT coalesce(max(batch), 0) FROM spike_batches");
    let batch_end = q1(&c, "SELECT coalesce(max(first_rid + n - 1), 0) FROM spike_batches WHERE n > 0");
    // Partial batches: a batch marker whose memory rows are not all there, or memory rows past the
    // last batch marker (rows of a transaction whose marker is missing).
    let partial = q1(&c, "SELECT count(*) FROM spike_batches b WHERE b.n <> (SELECT count(*) FROM memories m WHERE m.rid BETWEEN b.first_rid AND b.first_rid + b.n - 1)");
    let orphans = q1(&c, "SELECT count(*) FROM memories WHERE rid > (SELECT coalesce(max(first_rid + n - 1), 0) FROM spike_batches WHERE n > 0) AND rid < 1000000000");
    let ops = q1(&c, "SELECT count(*) FROM ops_log");
    let events = q1(&c, "SELECT count(*) FROM memory_events");
    let signals = q1(&c, "SELECT count(*) FROM signals");
    let jobs = q1(&c, "SELECT count(*) FROM pipeline_jobs");
    let details = q1(&c, "SELECT count(*) FROM memory_details");
    let fts_all = q1(&c, "SELECT count(*) FROM memory_fts WHERE memory_fts MATCH 'alltoken'");
    let fts_poison = q1(&c, "SELECT count(*) FROM memory_fts WHERE memory_fts MATCH 'poisontoken'");
    let fts_detail = q1(&c, "SELECT count(*) FROM detail_fts WHERE detail_fts MATCH 'alldetail'");
    // Every acknowledged operation present.
    let mut lost = 0;
    let mut last_acked = 0;
    for &(_b, first, last, n) in acked {
        if n == 0 {
            continue;
        }
        let have: i64 = c.query_row("SELECT count(*) FROM memories WHERE rid BETWEEN ?1 AND ?2", params![first, last], |r| r.get(0)).unwrap_or(-1);
        lost += n - have;
        last_acked = last_acked.max(last);
    }
    let fts_last = if last_acked > 0 { q1(&c, &format!("SELECT count(*) FROM memory_fts WHERE memory_fts MATCH 'tok{last_acked}'")) } else { 1 };
    let ok = ic == "ok"
        && fk == 0
        && fts_ic == "ok"
        && lost == 0
        && poison_rows == 0
        && partial == 0
        && orphans == 0
        && rows == batch_sum
        && max_rid == batch_end.max(0)
        && ops == rows
        && events == rows
        && signals == rows
        && jobs == rows
        && fts_all == rows
        && fts_poison == 0
        && fts_detail == details
        && fts_last == 1;
    let detail = format!(
        "integrity {ic}; fk {fk}; fts-integrity {fts_ic}; rows {rows} (batches sum {batch_sum}, max rid {max_rid}, last batch end {batch_end}); partial {partial}; orphans {orphans}; poisoned {poison_rows}; ops {ops} events {events} signals {signals} jobs {jobs}; fts all {fts_all} poison {fts_poison} details {fts_detail}/{details} last-acked {fts_last}; lost acked ops {lost}"
    );
    Verify { ok, detail, rows, max_rid, max_batch, lost_acked_ops: lost }
}

fn run_child(args: &[&str]) -> (std::process::Child, std::sync::mpsc::Receiver<String>, std::thread::JoinHandle<()>) {
    let exe = std::env::current_exe().unwrap();
    let mut ch = Command::new(exe).args(args).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
    let stdout = ch.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let h = std::thread::spawn(move || {
        for l in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    (ch, rx, h)
}

fn wait_ready(rx: &std::sync::mpsc::Receiver<String>) {
    let start = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_secs(120)) {
            Ok(l) if l == "ready" => return,
            Ok(_) => {}
            Err(_) => panic!("child did not start"),
        }
        if start.elapsed() > Duration::from_secs(120) {
            panic!("child did not start");
        }
    }
}

fn sqlite_test(args: &[String]) {
    let mnt: String = arg(args, "--mnt", String::new());
    let fifo: String = arg(args, "--fifo", String::new());
    let done: String = arg(args, "--done", String::new());
    let iters: usize = arg(args, "--iters", 50);
    let sync = Sync::parse(&arg(args, "--sync", "full".to_string()));
    let name: String = arg(args, "--name", format!("{}", sync.sql().to_lowercase()));
    let root: String = arg(args, "--root", String::new());
    let dir = format!("{mnt}/agents/powerloss-{name}--000000000000");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = format!("{dir}/memory.db");
    {
        let c = create_store(&path, "agt_powerloss", Sync::Full, &[BATCH_DDL]).unwrap();
        c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
    }
    // Make the freshly created store durable before the first fault (as the server would have
    // done long before): an fsync of the file and its WAL via a FULL checkpoint above.
    clear_cache(&fifo, &done);
    let mut rng = Rng::new(4242);
    let (mut next_rid, mut next_batch) = (2i64, 1i64);
    let mut failures = 0;
    let mut lost_iters = 0;
    let mut lost_total = 0;
    let mut total_acked_ops = 0;
    let mut total_acked_batches = 0;
    let mut reopen = vec![];
    let mut wal_sizes = vec![];
    println!(
        "# power-loss test (LazyFS clear-cache after SIGKILL): SQLite {}, design schema v1, synchronous = {}, group commit 1-64 ops with a SAVEPOINT each (2 % poisoned), {iters} faults",
        rusqlite::version(),
        sync.sql()
    );
    println!("# store: {path}");
    for it in 0..iters {
        let (mut ch, rx, h) = run_child(&["child-sqlite", &path, &next_rid.to_string(), &next_batch.to_string(), &(7000 + it as u64).to_string(), sync.sql()]);
        wait_ready(&rx);
        let run_for = Duration::from_millis(100 + rng.below(2900));
        std::thread::sleep(run_for);
        ch.kill().unwrap();
        let _ = ch.wait();
        h.join().unwrap();
        let mut acked = vec![];
        let mut acked_ops = 0;
        while let Ok(l) = rx.try_recv() {
            if let Some(x) = l.strip_prefix("ack ") {
                let v: Vec<i64> = x.split_whitespace().map(|s| s.parse().unwrap()).collect();
                acked.push((v[0], v[1], v[2], v[3]));
                acked_ops += v[3];
            }
        }
        let wal_before = if root.is_empty() { 0 } else { file_size(&format!("{root}/agents/powerloss-{name}--000000000000/memory.db-wal")) };
        let cc = clear_cache(&fifo, &done);
        let wal_after = if root.is_empty() { 0 } else { file_size(&format!("{root}/agents/powerloss-{name}--000000000000/memory.db-wal")) };
        wal_sizes.push((wal_before, wal_after));
        let t = Instant::now();
        let v = verify_sqlite(&path, &acked);
        reopen.push(t.elapsed());
        if !v.ok {
            failures += 1;
        }
        if v.lost_acked_ops > 0 {
            lost_iters += 1;
            lost_total += v.lost_acked_ops;
        }
        total_acked_ops += acked_ops;
        total_acked_batches += acked.len();
        let last_ack = acked.last().map(|a| a.2).unwrap_or(0);
        println!(
            "iter {it:2}: ran {:>4} ms, {:>4} acked batches / {:>5} ops (last acked rid {last_ack}); clear-cache {:.1} ms; backing WAL {wal_before} B; verify {:.0} ms; {}; {}",
            run_for.as_millis(),
            acked.len(),
            acked_ops,
            cc.as_secs_f64() * 1e3,
            reopen.last().unwrap().as_secs_f64() * 1e3,
            v.detail,
            if v.ok { "OK" } else { "FAIL" }
        );
        next_rid = v.max_rid.max(next_rid - 1) + 1;
        next_batch = v.max_batch.max(next_batch - 1) + 1;
        if v.detail.starts_with("REOPEN FAILED") {
            break;
        }
        let _ = v.rows;
    }
    let s = stats(&mut reopen);
    println!(
        "\nsummary: sqlite synchronous={} : {iters} power-loss faults, {failures} failed iterations, {lost_iters} iterations lost acknowledged operations ({lost_total} ops lost in total); {total_acked_batches} acknowledged transactions / {total_acked_ops} acknowledged ops; final rows {}; reopen + verify {}",
        sync.sql(),
        next_rid - 2,
        s.ms()
    );
}

// ---------------------------------------------------------------------------------------------
// Light CLI spool: tmp/ -> fsync -> rename into new/ -> fsync new/ (server and CLI §7)
// ---------------------------------------------------------------------------------------------

fn record(idx: u64, r: &mut Rng) -> Vec<u8> {
    let len = 200 + r.below(8000) as usize;
    let mut payload = vec![0u8; len];
    for b in payload.iter_mut() {
        *b = b'a' + (r.below(26) as u8);
    }
    let mut out = format!("SPOOL1 {idx} {len} {:016x}\n", fnv(&payload)).into_bytes();
    out.extend_from_slice(&payload);
    out
}

fn check_record(bytes: &[u8]) -> Result<u64, String> {
    let nl = bytes.iter().position(|b| *b == b'\n').ok_or("no header")?;
    let h = String::from_utf8_lossy(&bytes[..nl]).to_string();
    let p: Vec<&str> = h.split_whitespace().collect();
    if p.len() != 4 || p[0] != "SPOOL1" {
        return Err(format!("bad header ({} bytes)", bytes.len()));
    }
    let len: usize = p[2].parse().map_err(|_| "len")?;
    let body = &bytes[nl + 1..];
    if body.len() != len {
        return Err(format!("torn: {} of {len} bytes", body.len()));
    }
    if format!("{:016x}", fnv(body)) != p[3] {
        return Err("checksum".into());
    }
    p[1].parse().map_err(|_| "idx".into())
}

fn fsync_dir(dir: &str) {
    let d = std::fs::File::open(dir).unwrap();
    unsafe {
        libc::fsync(d.as_raw_fd());
    }
}

fn spool_write(dir: &str, idx: u64, r: &mut Rng, fsync: bool) -> String {
    let name = format!("{idx:020}.amp");
    let tmp = format!("{dir}/tmp/{name}");
    let data = record(idx, r);
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).unwrap();
        f.write_all(&data).unwrap();
        if fsync {
            f.sync_all().unwrap();
        }
    }
    std::fs::rename(&tmp, format!("{dir}/new/{name}")).unwrap();
    fsync_dir(&format!("{dir}/new"));
    name
}

fn child_spool(dir: &str, first: u64, seed: u64, fsync: bool) {
    let mut r = Rng::new(seed);
    let out = std::io::stdout();
    println!("ready");
    out.lock().flush().unwrap();
    let mut idx = first;
    loop {
        let name = spool_write(dir, idx, &mut r, fsync);
        println!("ack {name}");
        out.lock().flush().unwrap();
        idx += 1;
    }
}

fn spool_test(args: &[String]) {
    let mnt: String = arg(args, "--mnt", String::new());
    let fifo: String = arg(args, "--fifo", String::new());
    let done: String = arg(args, "--done", String::new());
    let iters: usize = arg(args, "--iters", 50);
    let fsync = !flag(args, "--no-fsync");
    let dir = format!("{mnt}/spool-{}", if fsync { "fsync" } else { "nofsync" });
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["tmp", "new", "rejected"] {
        std::fs::create_dir_all(format!("{dir}/{d}")).unwrap();
    }
    fsync_dir(&dir);
    clear_cache(&fifo, &done);
    let mut rng = Rng::new(77);
    let mut next = 1u64;
    let (mut failures, mut lost_total, mut torn_total, mut acked_total, mut lost_iters) = (0, 0, 0, 0, 0);
    println!(
        "# spool power-loss test: tmp/ write, {}rename into new/, fsync of new/; LazyFS clear-cache after SIGKILL; {iters} faults",
        if fsync { "fsync, " } else { "NO fsync of the record (negative control), " }
    );
    for it in 0..iters {
        let (mut ch, rx, h) = run_child(&["child-spool", &dir, &next.to_string(), &(9000 + it as u64).to_string(), if fsync { "1" } else { "0" }]);
        wait_ready(&rx);
        let run_for = Duration::from_millis(50 + rng.below(950));
        std::thread::sleep(run_for);
        ch.kill().unwrap();
        let _ = ch.wait();
        h.join().unwrap();
        let mut acked = vec![];
        while let Ok(l) = rx.try_recv() {
            if let Some(x) = l.strip_prefix("ack ") {
                acked.push(x.to_string());
            }
        }
        clear_cache(&fifo, &done);
        // Every acknowledged record must be in new/ and complete; nothing torn may be in new/.
        let mut lost = 0;
        for n in &acked {
            match std::fs::read(format!("{dir}/new/{n}")) {
                Ok(b) => {
                    if check_record(&b).is_err() {
                        lost += 1;
                    }
                }
                Err(_) => lost += 1,
            }
        }
        let mut in_new = 0;
        let mut torn = 0;
        let mut torn_example = String::new();
        let mut max_idx = next - 1;
        for ent in std::fs::read_dir(format!("{dir}/new")).unwrap() {
            let ent = ent.unwrap();
            in_new += 1;
            let b = std::fs::read(ent.path()).unwrap_or_default();
            match check_record(&b) {
                Ok(i) => max_idx = max_idx.max(i),
                Err(x) => {
                    torn += 1;
                    if torn_example.is_empty() {
                        torn_example = format!("{}: {x}", ent.file_name().to_string_lossy());
                    }
                    let nm = ent.file_name().to_string_lossy().to_string();
                    if let Ok(i) = nm.trim_end_matches(".amp").parse::<u64>() {
                        max_idx = max_idx.max(i);
                    }
                }
            }
        }
        let tmp_left = std::fs::read_dir(format!("{dir}/tmp")).unwrap().count();
        let ok = lost == 0 && torn == 0;
        if !ok {
            failures += 1;
        }
        if lost > 0 {
            lost_iters += 1;
        }
        lost_total += lost;
        torn_total += torn;
        acked_total += acked.len();
        println!(
            "iter {it:2}: ran {:>4} ms, {:>4} acked records; in new/ {in_new}; lost or torn acked {lost}; torn in new/ {torn} {torn_example}; tmp/ leftovers {tmp_left}; {}",
            run_for.as_millis(),
            acked.len(),
            if ok { "OK" } else { "FAIL" }
        );
        // The client's replay would consume new/; start the next iteration from an empty spool.
        for d in ["new", "tmp"] {
            for ent in std::fs::read_dir(format!("{dir}/{d}")).unwrap() {
                let _ = std::fs::remove_file(ent.unwrap().path());
            }
        }
        next = max_idx + 1 + 1000;
    }
    println!(
        "\nsummary: spool fsync={fsync}: {iters} power-loss faults, {failures} failed iterations, {lost_iters} iterations lost acknowledged records ({lost_total} lost, {torn_total} torn files in new/), {acked_total} acknowledged records"
    );
}

fn spool_bench(args: &[String]) {
    let dir: String = arg(args, "--dir", "data/spoolbench".to_string());
    let n: usize = arg(args, "--n", 2000);
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["tmp", "new"] {
        std::fs::create_dir_all(format!("{dir}/{d}")).unwrap();
    }
    let load = wait_for_quiet(1.5, "spool-bench");
    let mut r = Rng::new(5);
    let mut lat = vec![];
    for i in 0..n {
        let t = Instant::now();
        spool_write(&dir, i as u64, &mut r, true);
        lat.push(t.elapsed());
        if i % 500 == 499 {
            for ent in std::fs::read_dir(format!("{dir}/new")).unwrap() {
                let _ = std::fs::remove_file(ent.unwrap().path());
            }
        }
    }
    let s = stats(&mut lat);
    println!("spooled write (tmp write + fsync + rename + fsync new/), real disk, load {load:.2}: {}", s.ms());
    println!("{}", serde_json::json!({"spool_write": s.json(), "load1": load}));
    let _ = std::fs::remove_dir_all(&dir);
}

fn main() {
    let v: Vec<String> = std::env::args().collect();
    match v.get(1).map(|s| s.as_str()) {
        Some("child-sqlite") => child_sqlite(&v[2], v[3].parse().unwrap(), v[4].parse().unwrap(), v[5].parse().unwrap(), Sync::parse(&v[6])),
        Some("child-spool") => child_spool(&v[2], v[3].parse().unwrap(), v[4].parse().unwrap(), v[5] == "1"),
        Some("sqlite") => sqlite_test(&v),
        Some("spool") => spool_test(&v),
        Some("spool-bench") => spool_bench(&v),
        _ => eprintln!("usage: see the header of src/bin/powerloss.rs"),
    }
}
