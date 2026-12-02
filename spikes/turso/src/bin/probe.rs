//! Feature probes: runtime model, DDL compatibility, SQL features, FTS semantics, file-format
//! interop, encryption, MVCC. Usage: `probe <section> [out_dir]`, section one of
//! runtime | ddl | features | fts | interop | encryption | mvcc | all.

use std::time::{Duration, Instant};
use turso_spike::*;

fn out_dir() -> String {
    if std::env::args().nth(1).as_deref() == Some("sql") {
        return "data/probe".into();
    }
    let d = std::env::args().nth(2).unwrap_or_else(|| "data/probe".into());
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn fresh(dir: &str, name: &str) -> String {
    let p = format!("{dir}/{name}.db");
    remove_db(&p);
    p
}

fn fmt_rows(rows: &Rows) -> String {
    rows.iter().map(|r| r.iter().map(|v| v.t()).collect::<Vec<_>>().join("|")).collect::<Vec<_>>().join(";")
}

fn version_label() -> &'static str {
    if cfg!(feature = "stable") { "turso 0.8.4" } else { "turso 0.9.0-pre.7" }
}

fn main() {
    let section = std::env::args().nth(1).unwrap_or_else(|| "all".into());
    let dir = out_dir();
    println!("# probe {section} — {} — rusqlite 0.43.0 (SQLite {}), sqlite-vec 0.1.9", version_label(), rusqlite::version());
    let all = section == "all";
    if all || section == "runtime" {
        runtime(&dir);
    }
    if all || section == "ddl" {
        ddl(&dir);
    }
    if all || section == "features" {
        features(&dir);
    }
    if all || section == "fts" {
        fts(&dir);
    }
    if all || section == "interop" {
        interop(&dir);
    }
    if all || section == "encryption" {
        encryption(&dir);
    }
    if all || section == "mvcc" {
        mvcc(&dir);
    }
    if all || section == "ftsload" {
        ftsload(&dir);
    }
    if section == "ftsmerge" {
        ftsmerge(&dir);
    }
    if section == "sql" {
        // probe sql <turso|sqlite> <path> <sql>: run one statement and print rows with timing.
        let a: Vec<String> = std::env::args().collect();
        let e: Box<dyn Engine> = if a[2] == "turso" { Box::new(TursoEngine::open(&a[3], &TursoOpts::bench()).unwrap()) } else { Box::new(SqliteEngine::open(&a[3]).unwrap()) };
        let (r, d) = time(|| e.query(&a[4], &[]));
        println!("{} ({:.2} ms)", r.map(|r| fmt_rows(&r)).unwrap_or_else(|x| x), d.as_secs_f64() * 1e3);
        return;
    }
    if section == "misc" {
        misc(&dir);
    }
    if section == "lockchild" {
        // Child process: try to open the database given as argv[3].
        let p = std::env::args().nth(3).unwrap();
        match TursoEngine::open(&p, &TursoOpts::default()) {
            Ok(e) => println!("child open ok; count={:?}", e.one("SELECT count(*) FROM t", &[]).map(|v| v.i())),
            Err(e) => println!("child open error: {e}"),
        }
    }
}

// -------------------------------------------------------------------------------------------------
// Runtime and API model
// -------------------------------------------------------------------------------------------------

fn runtime(dir: &str) {
    println!("\n## runtime\n");
    println!("- 1-min load before timing: {:.2}", wait_for_quiet(1.5, "runtime probe"));
    println!("- executor: pollster::block_on (no tokio in the dependency graph of turso 0.8.4 without the `sync` feature)");
    let p = fresh(dir, "runtime");
    let e = TursoEngine::open(&p, &TursoOpts::default()).unwrap();
    e.batch("CREATE TABLE t(id INTEGER PRIMARY KEY, v TEXT); INSERT INTO t(v) VALUES ('a'),('b');").unwrap();
    println!("- sync use through pollster works: count = {}", e.one("SELECT count(*) FROM t", &[]).unwrap().i());

    // One Connection shared by two threads at the same time.
    {
        e.batch("CREATE TABLE big(id INTEGER PRIMARY KEY, v TEXT)").unwrap();
        e.batch("BEGIN").unwrap();
        for i in 0..50_000 {
            e.exec("INSERT INTO big(v) VALUES (?1)", &[V::T(format!("value {i}"))]).unwrap();
        }
        e.batch("COMMIT").unwrap();
        let conn = e.conn.clone();
        let errs = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let mut hs = vec![];
        for _ in 0..2 {
            let c = conn.clone();
            let errs = errs.clone();
            hs.push(std::thread::spawn(move || {
                for _ in 0..20 {
                    let r: Result<i64, String> = pollster::block_on(async {
                        let mut rows = c.query("SELECT count(*) FROM big WHERE v LIKE '%9%'", ()).await.map_err(|e| e.to_string())?;
                        let row = rows.next().await.map_err(|e| e.to_string())?.unwrap();
                        Ok(*row.get_value(0).unwrap().as_integer().unwrap())
                    });
                    if let Err(e) = r {
                        errs.lock().unwrap().push(e);
                    }
                }
            }));
        }
        for h in hs {
            h.join().unwrap();
        }
        let errs = errs.lock().unwrap();
        println!("- one Connection used by 2 threads concurrently: {} errors of 40 calls{}", errs.len(),
            errs.first().map(|e| format!(" (first: `{e}`)")).unwrap_or_default());
    }

    // Separate connections from one Database on several threads: read scaling. Connections are
    // opened before the clock starts; threads start together on a barrier.
    const PER: usize = 100_000;
    let path_s = format!("{dir}/runtime_sqlite.db");
    remove_db(&path_s);
    {
        let s = SqliteEngine::open(&path_s).unwrap();
        s.batch("PRAGMA journal_mode=WAL; CREATE TABLE big(id INTEGER PRIMARY KEY, v TEXT)").unwrap();
        s.batch("BEGIN").unwrap();
        for i in 0..50_000 {
            s.exec("INSERT INTO big(v) VALUES (?1)", &[V::T(format!("value {i}"))]).unwrap();
        }
        s.batch("COMMIT").unwrap();
    }
    for engine in ["turso", "sqlite"] {
        for threads in [1usize, 2, 4] {
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(threads + 1));
            let mut hs = vec![];
            for k in 0..threads {
                let b = barrier.clone();
                let c: Box<dyn Engine + Send> = if engine == "turso" { Box::new(e.connect().unwrap()) } else { Box::new(SqliteEngine::open(&path_s).unwrap()) };
                hs.push(std::thread::spawn(move || {
                    let mut r = Rng::new(k as u64);
                    c.one("SELECT v FROM big WHERE id = 1", &[]).unwrap();
                    b.wait();
                    let t = Instant::now();
                    for _ in 0..PER {
                        let id = 1 + r.below(50_000) as i64;
                        c.one("SELECT v FROM big WHERE id = ?1", &[V::I(id)]).unwrap();
                    }
                    t.elapsed()
                }));
            }
            barrier.wait();
            let t = Instant::now();
            for h in hs {
                h.join().unwrap();
            }
            let el = t.elapsed();
            println!("- {engine}: {threads} thread(s), own connection each, {PER} PK lookups per thread: {:.0} lookups/s total", (threads * PER) as f64 / el.as_secs_f64());
        }
    }

    // A reader sees a stable snapshot while a writer commits (WAL semantics).
    {
        let r = e.connect().unwrap();
        r.batch("BEGIN").unwrap();
        let before = r.one("SELECT count(*) FROM t", &[]).unwrap().i();
        e.exec("INSERT INTO t(v) VALUES ('c')", &[]).unwrap();
        let during = r.one("SELECT count(*) FROM t", &[]).unwrap().i();
        r.batch("COMMIT").unwrap();
        let after = r.one("SELECT count(*) FROM t", &[]).unwrap().i();
        println!("- snapshot isolation for a reader during a write: before={before} during={during} after={after}");
    }
    // Two writers on two connections.
    {
        let w2 = e.connect().unwrap();
        e.batch("BEGIN IMMEDIATE").unwrap();
        e.exec("INSERT INTO t(v) VALUES ('w1')", &[]).unwrap();
        let r = w2.exec("INSERT INTO t(v) VALUES ('w2')", &[]);
        println!("- second writer while first holds the write lock: {:?}", r.map(|_| "ok"));
        e.batch("COMMIT").unwrap();
    }
    // Same path opened twice in one process, and from a second process.
    {
        let again = TursoEngine::open(&p, &TursoOpts::default());
        println!("- second Builder::build() on the same path in-process: {}", match &again {
            Ok(a) => format!("ok, sees count={}", a.one("SELECT count(*) FROM t", &[]).unwrap().i()),
            Err(err) => format!("error `{err}`"),
        });
        let exe = std::env::current_exe().unwrap();
        let out = std::process::Command::new(exe).args(["lockchild", dir, &p]).output().unwrap();
        println!("- second process opening the same file while open here: {}", String::from_utf8_lossy(&out.stdout).lines().last().unwrap_or("").trim());
    }
    // Open/close cost and memory per open database, small schema.
    {
        let n = 300;
        let base = format!("{dir}/many");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let rss0 = rss_kib();
        let fds0 = open_fds();
        let mut open = vec![];
        let mut keep = vec![];
        for i in 0..n {
            let path = format!("{base}/a{i}.db");
            let (e, d) = time(|| {
                let e = TursoEngine::open(&path, &TursoOpts::default()).unwrap();
                e.batch("CREATE TABLE IF NOT EXISTS m(id INTEGER PRIMARY KEY, v TEXT); INSERT INTO m(v) VALUES ('x');").unwrap();
                e
            });
            open.push(d);
            keep.push(e);
        }
        let rss1 = rss_kib();
        let fds1 = open_fds();
        println!("- {n} small databases created and kept open: RSS +{} KiB ({:.0} KiB each), fds +{} ({:.1} each)",
            rss1 - rss0, (rss1 - rss0) as f64 / n as f64, fds1 - fds0, (fds1 - fds0) as f64 / n as f64);
        drop(keep);
        println!("- after dropping them: RSS {} KiB (was {} KiB before), fds {}", rss_kib(), rss1, open_fds());
        let mut reopen = vec![];
        for i in 0..n {
            let path = format!("{base}/a{i}.db");
            let (_, d) = time(|| {
                let e = TursoEngine::open(&path, &TursoOpts::default()).unwrap();
                e.one("SELECT count(*) FROM m", &[]).unwrap();
                drop(e);
            });
            reopen.push(d);
        }
        println!("- create small db: {}", stats(&mut open).ms());
        println!("- reopen + 1 query + close: {}", stats(&mut reopen).ms());
    }
}

// -------------------------------------------------------------------------------------------------
// DDL compatibility
// -------------------------------------------------------------------------------------------------

fn first_line(s: &str) -> String {
    let l = s.lines().next().unwrap_or("");
    if l.len() > 90 { format!("{}…", &l[..90]) } else { l.to_string() }
}

fn run_ddl(e: &dyn Engine, label: &str, file: &str, src: &str) -> (usize, usize) {
    let stmts = split_sql(src);
    let mut ok = 0;
    let mut fails = vec![];
    for s in &stmts {
        match e.batch(s) {
            Ok(()) => ok += 1,
            Err(err) => fails.push((first_line(s), err.replace('\n', " "))),
        }
    }
    println!("\n### {label}: {file}: {ok}/{} statements OK\n", stmts.len());
    for (s, err) in &fails {
        println!("- FAIL `{s}` → {err}");
    }
    (ok, stmts.len())
}

fn ddl(dir: &str) {
    println!("\n## ddl\n");
    let store = include_str!("../../sql/store_v1.sql");
    let registry = include_str!("../../sql/registry_v1.sql");
    {
        let s = SqliteEngine::open(&fresh(dir, "ddl_sqlite")).unwrap();
        s.batch("PRAGMA foreign_keys=ON").unwrap();
        run_ddl(&s, "baseline SQLite", "store_v1.sql", store);
        let r = SqliteEngine::open(&fresh(dir, "ddl_sqlite_reg")).unwrap();
        run_ddl(&r, "baseline SQLite", "registry_v1.sql", registry);
    }
    for (label, opts) in [
        (format!("{} default flags", version_label()), TursoOpts::default()),
        (format!("{} + experimental generated_columns, without_rowid, index_method", version_label()), TursoOpts::all_experimental()),
    ] {
        let e = TursoEngine::open(&fresh(dir, "ddl_turso"), &opts).unwrap();
        e.batch("PRAGMA foreign_keys=ON").unwrap();
        run_ddl(&e, &label, "store_v1.sql", store);
        let r = TursoEngine::open(&fresh(dir, "ddl_turso_reg"), &opts).unwrap();
        run_ddl(&r, &label, "registry_v1.sql", registry);
    }
    // The Turso adaptation used by the benchmark.
    {
        let e = TursoEngine::open(&fresh(dir, "ddl_turso_adapted"), &TursoOpts::bench()).unwrap();
        run_ddl(&e, &format!("{} adapted bench schema", version_label()), "bench_turso.sql", include_str!("../../sql/bench_turso.sql"));
        let s = SqliteEngine::open(&fresh(dir, "ddl_sqlite_bench")).unwrap();
        run_ddl(&s, "baseline SQLite bench schema", "bench_sqlite.sql", include_str!("../../sql/bench_sqlite.sql"));
    }
}

// -------------------------------------------------------------------------------------------------
// SQL feature probes
// -------------------------------------------------------------------------------------------------

struct Probe {
    name: &'static str,
    setup: &'static str,
    check: &'static str,
    /// Expected output; "ERR" means the check must fail; a prefix "~" means "contains".
    expect: &'static str,
}

const PROBES: &[Probe] = &[
    Probe { name: "CTE (non-recursive)", setup: "", check: "WITH x(a) AS (SELECT 1 UNION ALL SELECT 2) SELECT sum(a) FROM x", expect: "3" },
    Probe { name: "WITH RECURSIVE (counter)", setup: "", check: "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c WHERE x<10) SELECT sum(x) FROM c", expect: "55" },
    Probe { name: "WITH RECURSIVE (graph walk, depth 3)", setup: "CREATE TABLE e(a INTEGER, b INTEGER); INSERT INTO e VALUES (1,2),(2,3),(3,4),(4,5),(1,6);",
        check: "WITH RECURSIVE r(n,d) AS (SELECT 1,0 UNION SELECT e.b, r.d+1 FROM e JOIN r ON e.a=r.n WHERE r.d<3) SELECT count(*) FROM r", expect: "5" },
    Probe { name: "Partial index used by a literal predicate (EQP)", setup: "CREATE TABLE t(rid INTEGER PRIMARY KEY, a INTEGER, s INTEGER); CREATE INDEX t_p ON t(a) WHERE s IN (2,3,4);",
        check: "EXPLAIN QUERY PLAN SELECT rid FROM t WHERE a = 5 AND s IN (2,3,4)", expect: "~t_p" },
    Probe { name: "Partial index NOT used when predicate is a bound value", setup: "CREATE TABLE t(rid INTEGER PRIMARY KEY, a INTEGER, s INTEGER); CREATE INDEX t_p ON t(a) WHERE s IN (2,3,4);",
        check: "EXPLAIN QUERY PLAN SELECT rid FROM t WHERE a = 5 AND s IN (2)", expect: "" },
    Probe { name: "Partial index with IS NOT NULL implied by equality (EQP)", setup: "CREATE TABLE t(rid INTEGER PRIMARY KEY, a INTEGER, s INTEGER); CREATE INDEX t_n ON t(a, s) WHERE a IS NOT NULL AND s IN (2,3,4);",
        check: "EXPLAIN QUERY PLAN SELECT s FROM t WHERE a = 5 AND s IN (2,3,4)", expect: "~t_n" },
    Probe { name: "Same, with the IS NOT NULL spelled out in the query (EQP)", setup: "CREATE TABLE t(rid INTEGER PRIMARY KEY, a INTEGER, s INTEGER); CREATE INDEX t_n ON t(a, s) WHERE a IS NOT NULL AND s IN (2,3,4);",
        check: "EXPLAIN QUERY PLAN SELECT s FROM t WHERE a = 5 AND a IS NOT NULL AND s IN (2,3,4)", expect: "~t_n" },
    Probe { name: "Expression index (lower(name)) used (EQP)", setup: "CREATE TABLE t(rid INTEGER PRIMARY KEY, name TEXT); CREATE INDEX t_e ON t(lower(name));",
        check: "EXPLAIN QUERY PLAN SELECT rid FROM t WHERE lower(name) = 'x'", expect: "~t_e" },
    Probe { name: "Covering index (EQP says COVERING)", setup: "CREATE TABLE t(rid INTEGER PRIMARY KEY, a INTEGER, b INTEGER, c TEXT); CREATE INDEX t_c ON t(a, b);",
        check: "EXPLAIN QUERY PLAN SELECT b FROM t WHERE a = 1", expect: "~COVERING" },
    Probe { name: "DESC partial index serves ORDER BY ... DESC LIMIT (no temp b-tree)", setup: "CREATE TABLE t(rid INTEGER PRIMARY KEY, ts INTEGER, s INTEGER); CREATE INDEX t_d ON t(ts DESC) WHERE s IN (1,2,3,4);",
        check: "EXPLAIN QUERY PLAN SELECT rid FROM t WHERE s IN (1,2,3,4) ORDER BY ts DESC LIMIT 5", expect: "~t_d" },
    Probe { name: "IN list of 64 bound values uses the index", setup: "CREATE TABLE t(rid INTEGER PRIMARY KEY, a INTEGER, b INTEGER); CREATE INDEX t_a ON t(a, b);",
        check: "EXPLAIN QUERY PLAN SELECT b FROM t WHERE a IN (1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51,52,53,54,55,56,57,58,59,60,61,62,63,64)", expect: "~t_a" },
    Probe { name: "WITHOUT ROWID: create + insert + select", setup: "CREATE TABLE w(k TEXT, n INTEGER, v TEXT, PRIMARY KEY (k, n)) WITHOUT ROWID; INSERT INTO w VALUES ('a',1,'x'),('b',2,'y');",
        check: "SELECT count(*) FROM w", expect: "2" },
    Probe { name: "WITHOUT ROWID: UPDATE", setup: "CREATE TABLE w(k TEXT, n INTEGER, v TEXT, PRIMARY KEY (k, n)) WITHOUT ROWID; INSERT INTO w VALUES ('a',1,'x'); UPDATE w SET v='z' WHERE k='a';",
        check: "SELECT v FROM w", expect: "z" },
    Probe { name: "WITHOUT ROWID: DELETE", setup: "CREATE TABLE w(k TEXT, n INTEGER, PRIMARY KEY (k, n)) WITHOUT ROWID; INSERT INTO w VALUES ('a',1),('b',2); DELETE FROM w WHERE k='a';",
        check: "SELECT count(*) FROM w", expect: "1" },
    Probe { name: "WITHOUT ROWID: secondary index", setup: "CREATE TABLE w(k TEXT, n INTEGER, PRIMARY KEY (k, n)) WITHOUT ROWID; CREATE INDEX w_n ON w(n); INSERT INTO w VALUES ('a',1);",
        check: "SELECT k FROM w WHERE n = 1", expect: "a" },
    Probe { name: "WITHOUT ROWID: FOREIGN KEY ... ON DELETE CASCADE", setup: "PRAGMA foreign_keys=ON; CREATE TABLE p(rid INTEGER PRIMARY KEY); CREATE TABLE w(k TEXT, p INTEGER NOT NULL REFERENCES p(rid) ON DELETE CASCADE, PRIMARY KEY (k, p)) WITHOUT ROWID; INSERT INTO p VALUES (1); INSERT INTO w VALUES ('a',1); DELETE FROM p;",
        check: "SELECT count(*) FROM w", expect: "0" },
    Probe { name: "FOREIGN KEY ON DELETE CASCADE (rowid tables)", setup: "PRAGMA foreign_keys=ON; CREATE TABLE p(rid INTEGER PRIMARY KEY); CREATE TABLE c(rid INTEGER PRIMARY KEY, p INTEGER NOT NULL REFERENCES p(rid) ON DELETE CASCADE); INSERT INTO p VALUES (1),(2); INSERT INTO c(p) VALUES (1),(1),(2); DELETE FROM p WHERE rid=1;",
        check: "SELECT count(*) FROM c", expect: "1" },
    Probe { name: "FOREIGN KEY ON DELETE SET NULL", setup: "PRAGMA foreign_keys=ON; CREATE TABLE p(rid INTEGER PRIMARY KEY); CREATE TABLE c(rid INTEGER PRIMARY KEY, p INTEGER REFERENCES p(rid) ON DELETE SET NULL); INSERT INTO p VALUES (1); INSERT INTO c(p) VALUES (1); DELETE FROM p;",
        check: "SELECT count(*), count(p) FROM c", expect: "1|0" },
    Probe { name: "FOREIGN KEY self-reference ON DELETE SET NULL", setup: "PRAGMA foreign_keys=ON; CREATE TABLE m(rid INTEGER PRIMARY KEY, sup INTEGER REFERENCES m(rid) ON DELETE SET NULL); INSERT INTO m VALUES (1,NULL),(2,1); DELETE FROM m WHERE rid=1;",
        check: "SELECT rid, sup FROM m", expect: "2|NULL" },
    Probe { name: "FOREIGN KEY violation refused", setup: "PRAGMA foreign_keys=ON; CREATE TABLE p(rid INTEGER PRIMARY KEY); CREATE TABLE c(rid INTEGER PRIMARY KEY, p INTEGER REFERENCES p(rid));",
        check: "INSERT INTO c(p) VALUES (99) RETURNING rid", expect: "ERR" },
    Probe { name: "PRAGMA foreign_key_check", setup: "PRAGMA foreign_keys=OFF; CREATE TABLE p(rid INTEGER PRIMARY KEY); CREATE TABLE c(rid INTEGER PRIMARY KEY, p INTEGER REFERENCES p(rid)); INSERT INTO c(p) VALUES (99);",
        check: "PRAGMA foreign_key_check", expect: "~c" },
    Probe { name: "Triggers: AFTER INSERT ... WHEN, AFTER UPDATE OF, AFTER DELETE", setup: "CREATE TABLE m(rid INTEGER PRIMARY KEY, txt TEXT, s INTEGER); CREATE TABLE log(op TEXT, rid INTEGER);\
        CREATE TRIGGER m_ai AFTER INSERT ON m WHEN new.s <> 5 BEGIN INSERT INTO log VALUES ('i', new.rid); END;\
        CREATE TRIGGER m_au AFTER UPDATE OF txt, s ON m BEGIN DELETE FROM log WHERE rid = old.rid; INSERT INTO log SELECT 'u', new.rid WHERE new.s <> 5; END;\
        CREATE TRIGGER m_ad AFTER DELETE ON m BEGIN DELETE FROM log WHERE rid = old.rid; END;\
        INSERT INTO m VALUES (1,'a',2),(2,'b',5),(3,'c',2); UPDATE m SET s=5 WHERE rid=3; UPDATE m SET txt='z' WHERE rid=1; DELETE FROM m WHERE rid=2;",
        check: "SELECT op, rid FROM log ORDER BY rid", expect: "u|1" },
    Probe { name: "UPSERT ON CONFLICT DO UPDATE with excluded", setup: "CREATE TABLE k(name TEXT PRIMARY KEY, n INTEGER NOT NULL); INSERT INTO k VALUES ('a',1); INSERT INTO k VALUES ('a',5) ON CONFLICT(name) DO UPDATE SET n = n + excluded.n;",
        check: "SELECT n FROM k", expect: "6" },
    Probe { name: "UPSERT against a partial unique index (jobs_once coalescing)", setup: "CREATE TABLE j(rid INTEGER PRIMARY KEY, kind INTEGER, target TEXT, state INTEGER, prio INTEGER); CREATE UNIQUE INDEX j_once ON j(kind, target) WHERE state = 0;\
        INSERT INTO j(kind,target,state,prio) VALUES (1,'m:1',0,1); INSERT INTO j(kind,target,state,prio) VALUES (1,'m:1',0,9) ON CONFLICT (kind, target) WHERE state = 0 DO UPDATE SET prio = max(prio, excluded.prio);",
        check: "SELECT count(*), max(prio) FROM j", expect: "1|9" },
    Probe { name: "Partial UNIQUE index enforced", setup: "CREATE TABLE r(rid INTEGER PRIMARY KEY, k TEXT, s INTEGER); CREATE UNIQUE INDEX r_k ON r(k) WHERE k IS NOT NULL AND s IN (0,2); INSERT INTO r(k,s) VALUES ('x',2);",
        check: "INSERT INTO r(k,s) VALUES ('x',0) RETURNING rid", expect: "ERR" },
    Probe { name: "RETURNING on INSERT/UPDATE/DELETE", setup: "CREATE TABLE t(rid INTEGER PRIMARY KEY, v TEXT); INSERT INTO t(v) VALUES ('a');",
        check: "UPDATE t SET v='b' WHERE rid=1 RETURNING rid, v", expect: "1|b" },
    Probe { name: "Generated column VIRTUAL + index on it", setup: "CREATE TABLE g(rid INTEGER PRIMARY KEY, a INTEGER, k INTEGER, cls INTEGER GENERATED ALWAYS AS (CASE WHEN a = 4 THEN 4 WHEN k IN (2,4) THEN 1 ELSE 2 END) VIRTUAL); CREATE INDEX g_c ON g(cls); INSERT INTO g(a,k) VALUES (4,1),(1,2),(1,1);",
        check: "SELECT group_concat(cls) FROM (SELECT cls FROM g ORDER BY rid)", expect: "4,1,2" },
    Probe { name: "Generated column STORED", setup: "CREATE TABLE g(rid INTEGER PRIMARY KEY, a INTEGER, b INTEGER GENERATED ALWAYS AS (a*2) STORED); INSERT INTO g(a) VALUES (3);",
        check: "SELECT b FROM g", expect: "6" },
    Probe { name: "CHECK constraint violation refused", setup: "CREATE TABLE c(rid INTEGER PRIMARY KEY, t INTEGER NOT NULL CHECK (t IN (0,1,2,3)));",
        check: "INSERT INTO c(t) VALUES (7) RETURNING rid", expect: "ERR" },
    Probe { name: "Table CHECK across columns refused", setup: "CREATE TABLE c(rid INTEGER PRIMARY KEY, a INTEGER, b INTEGER, CHECK ((a IS NULL) = (b IS NULL)));",
        check: "INSERT INTO c(a,b) VALUES (1,NULL) RETURNING rid", expect: "ERR" },
    Probe { name: "STRICT refuses text in INTEGER column", setup: "CREATE TABLE s(rid INTEGER PRIMARY KEY, n INTEGER NOT NULL) STRICT;",
        check: "INSERT INTO s(n) VALUES ('abc') RETURNING rid", expect: "ERR" },
    Probe { name: "STRICT, WITHOUT ROWID combined", setup: "CREATE TABLE s(k TEXT NOT NULL, n INTEGER NOT NULL, PRIMARY KEY (k,n)) STRICT, WITHOUT ROWID; INSERT INTO s VALUES ('a',1);",
        check: "SELECT count(*) FROM s", expect: "1" },
    Probe { name: "JSON: json_extract, ->>, json_each, json_group_array", setup: "",
        check: "SELECT json_extract('{\"a\":[1,2]}','$.a[1]'), '{\"b\":\"x\"}' ->> '$.b', (SELECT count(*) FROM json_each('[1,2,3]')), (SELECT json_group_array(value) FROM json_each('[3,4]'))", expect: "2|x|3|[3,4]" },
    Probe { name: "SAVEPOINT / ROLLBACK TO / RELEASE inside BEGIN", setup: "CREATE TABLE t(v INTEGER); BEGIN; INSERT INTO t VALUES (1); SAVEPOINT op; INSERT INTO t VALUES (2); ROLLBACK TO op; RELEASE op; SAVEPOINT op2; INSERT INTO t VALUES (3); RELEASE op2; COMMIT;",
        check: "SELECT group_concat(v) FROM t", expect: "1,3" },
    Probe { name: "Window: row_number() OVER (PARTITION BY ...) for per-node limits", setup: "CREATE TABLE e(a INTEGER, b INTEGER); INSERT INTO e VALUES (1,1),(1,2),(1,3),(2,1),(2,2);",
        check: "SELECT count(*) FROM (SELECT a, b, row_number() OVER (PARTITION BY a ORDER BY b DESC) AS rn FROM e) WHERE rn <= 2", expect: "4" },
    Probe { name: "Row values for keyset pagination", setup: "CREATE TABLE t(a INTEGER, b INTEGER); INSERT INTO t VALUES (1,1),(1,2),(2,1);",
        check: "SELECT count(*) FROM t WHERE (a, b) > (1, 1)", expect: "2" },
    Probe { name: "INSERT OR IGNORE / OR REPLACE", setup: "CREATE TABLE t(k TEXT PRIMARY KEY, v INTEGER); INSERT INTO t VALUES ('a',1); INSERT OR IGNORE INTO t VALUES ('a',2); INSERT OR REPLACE INTO t VALUES ('b',3); INSERT OR REPLACE INTO t VALUES ('b',4);",
        check: "SELECT group_concat(v) FROM (SELECT v FROM t ORDER BY k)", expect: "1,4" },
    Probe { name: "UPDATE ... FROM", setup: "CREATE TABLE a(id INTEGER PRIMARY KEY, v INTEGER); CREATE TABLE b(id INTEGER PRIMARY KEY, v INTEGER); INSERT INTO a VALUES (1,0); INSERT INTO b VALUES (1,9); UPDATE a SET v = b.v FROM b WHERE a.id = b.id;",
        check: "SELECT v FROM a", expect: "9" },
    Probe { name: "ALTER TABLE ADD / RENAME / DROP COLUMN", setup: "CREATE TABLE t(a INTEGER, b INTEGER); ALTER TABLE t ADD COLUMN c TEXT NOT NULL DEFAULT ''; ALTER TABLE t RENAME COLUMN b TO bb; ALTER TABLE t DROP COLUMN c;",
        check: "SELECT group_concat(name) FROM pragma_table_info('t')", expect: "a,bb" },
    Probe { name: "VACUUM INTO (online backup)", setup: "CREATE TABLE t(a INTEGER); INSERT INTO t VALUES (1);",
        check: "VACUUM INTO 'data/probe/vacuum_into_copy.db'", expect: "" },
    Probe { name: "PRAGMA application_id / user_version round trip", setup: "PRAGMA application_id = 1095583053; PRAGMA user_version = 7;",
        check: "SELECT * FROM pragma_application_id, pragma_user_version", expect: "1095583053|7" },
    Probe { name: "PRAGMA integrity_check", setup: "CREATE TABLE t(a INTEGER); CREATE INDEX t_a ON t(a); INSERT INTO t VALUES (1),(2);", check: "PRAGMA integrity_check", expect: "ok" },
    Probe { name: "PRAGMA quick_check", setup: "CREATE TABLE t(a INTEGER);", check: "PRAGMA quick_check", expect: "ok" },
    Probe { name: "PRAGMA journal_mode = WAL", setup: "", check: "PRAGMA journal_mode = WAL", expect: "wal" },
    Probe { name: "PRAGMA synchronous = NORMAL (reads back 1)", setup: "PRAGMA synchronous = NORMAL;", check: "PRAGMA synchronous", expect: "1" },
    Probe { name: "PRAGMA synchronous = FULL (reads back 2)", setup: "PRAGMA synchronous = FULL;", check: "PRAGMA synchronous", expect: "2" },
    Probe { name: "PRAGMA wal_autocheckpoint = 1000", setup: "", check: "PRAGMA wal_autocheckpoint = 1000", expect: "~1000" },
    Probe { name: "PRAGMA journal_size_limit = 67108864", setup: "", check: "PRAGMA journal_size_limit = 67108864", expect: "~67108864" },
    Probe { name: "PRAGMA mmap_size = 67108864", setup: "", check: "PRAGMA mmap_size = 67108864", expect: "~67108864" },
    Probe { name: "PRAGMA cache_size = -8192", setup: "PRAGMA cache_size = -8192;", check: "PRAGMA cache_size", expect: "-8192" },
    Probe { name: "PRAGMA trusted_schema = OFF", setup: "PRAGMA trusted_schema = OFF;", check: "PRAGMA trusted_schema", expect: "0" },
    Probe { name: "PRAGMA temp_store = MEMORY", setup: "PRAGMA temp_store = MEMORY;", check: "PRAGMA temp_store", expect: "2" },
    Probe { name: "PRAGMA busy_timeout = 5000 (read back)", setup: "PRAGMA busy_timeout = 5000;", check: "PRAGMA busy_timeout", expect: "5000" },
    Probe { name: "PRAGMA query_only = 1 refuses writes", setup: "CREATE TABLE t(a INTEGER); PRAGMA query_only = 1;", check: "INSERT INTO t VALUES (1) RETURNING a", expect: "ERR" },
    Probe { name: "PRAGMA wal_checkpoint(TRUNCATE)", setup: "CREATE TABLE t(a INTEGER); INSERT INTO t VALUES (1);", check: "PRAGMA wal_checkpoint(TRUNCATE)", expect: "~0" },
    Probe { name: "PRAGMA fullfsync / checkpoint_fullfsync (macOS durability)", setup: "PRAGMA fullfsync = ON; PRAGMA checkpoint_fullfsync = ON;", check: "PRAGMA fullfsync", expect: "1" },
    Probe { name: "Virtual table module fts5", setup: "", check: "CREATE VIRTUAL TABLE f USING fts5(text, content='', contentless_delete=1, tokenize='porter unicode61 remove_diacritics 2')", expect: "" },
    Probe { name: "Virtual table module vec0 (sqlite-vec)", setup: "", check: "CREATE VIRTUAL TABLE v USING vec0(embedding float[4] distance_metric=cosine)", expect: "" },
    Probe { name: "Native vectors: vector32 / vector_distance_cos", setup: "", check: "SELECT round(vector_distance_cos(vector32('[1,0]'), vector32('[0,1]')), 3)", expect: "1" },
    Probe { name: "Native vectors: vector8 (int8) and vector1bit (Hamming)", setup: "",
        check: "SELECT round(vector_distance_cos(vector8('[1,2,3,4]'), vector8('[1,2,3,4]')), 3), vector_distance_cos(vector1bit('[1,-1,1,-1]'), vector1bit('[1,1,1,1]'))", expect: "0|2" },
    Probe { name: "Native vector index (libSQL-style libsql_vector_idx / DiskANN)", setup: "CREATE TABLE v(rid INTEGER PRIMARY KEY, e F32_BLOB(4));",
        check: "CREATE INDEX v_idx ON v(libsql_vector_idx(e))", expect: "" },
    Probe { name: "Turso FTS index (CREATE INDEX ... USING fts)", setup: "CREATE TABLE d(rid INTEGER PRIMARY KEY, text TEXT);",
        check: "CREATE INDEX d_fts ON d USING fts (text)", expect: "" },
];

/// SQLite-side equivalents (sqlite-vec / FTS5) for probes that name Turso-native functions.
const SQLITE_ALT: &[(&str, &str, &str, &str)] = &[
    ("Native vectors: vector32 / vector_distance_cos", "", "SELECT round(vec_distance_cosine(vec_f32('[1,0]'), vec_f32('[0,1]')), 3)", "1"),
    ("Native vectors: vector8 (int8) and vector1bit (Hamming)", "", "SELECT round(vec_distance_cosine(vec_int8('[1,2,3,4]'), vec_int8('[1,2,3,4]')), 3), vec_distance_hamming(vec_quantize_binary(vec_f32('[1,-1,1,-1,1,1,1,1]')), vec_quantize_binary(vec_f32('[1,1,1,1,1,1,1,1]')))", "0|2"),
    ("Native vector index (libSQL-style libsql_vector_idx / DiskANN)", "", "SELECT 'n/a: sqlite-vec vec0 is an exact (brute-force) index; no ANN in 0.1.9'", "~n/a"),
    ("Turso FTS index (CREATE INDEX ... USING fts)", "CREATE TABLE d(rid INTEGER PRIMARY KEY, text TEXT);", "CREATE VIRTUAL TABLE d_fts USING fts5(text, content='d', content_rowid='rid')", ""),
];

fn run_probe_sqlite(e: &dyn Engine, p: &Probe) -> (bool, String) {
    if let Some((_, setup, check, expect)) = SQLITE_ALT.iter().find(|a| a.0 == p.name) {
        let alt = Probe { name: p.name, setup, check, expect };
        let (ok, s) = run_probe(e, &alt);
        return (ok, format!("[equivalent: {}] {s}", check));
    }
    run_probe(e, p)
}

fn run_probe(e: &dyn Engine, p: &Probe) -> (bool, String) {
    if !p.setup.is_empty() {
        if let Err(err) = e.batch(p.setup) {
            return (false, format!("setup error: {}", err.replace('\n', " ")));
        }
    }
    let got = e.query(p.check, &[]);
    match (got, p.expect) {
        (Err(err), "ERR") => (true, format!("refused as expected: {}", err.replace('\n', " "))),
        (Err(err), _) => (false, format!("error: {}", err.replace('\n', " "))),
        (Ok(rows), "ERR") => (false, format!("accepted (expected refusal): {}", fmt_rows(&rows))),
        (Ok(rows), exp) => {
            let s = fmt_rows(&rows);
            let ok = if let Some(sub) = exp.strip_prefix('~') {
                s.contains(sub)
            } else if p.check.starts_with("EXPLAIN") && exp.is_empty() {
                // "Not used" probe: success means the partial index is NOT named.
                !s.contains("t_p")
            } else if exp.is_empty() {
                true
            } else {
                s == exp
            };
            (ok, s)
        }
    }
}

fn features(dir: &str) {
    println!("\n## features\n");
    println!("| Probe | SQLite {} | {} (flags off) | {} (experimental flags on) |", rusqlite::version(), version_label(), version_label());
    println!("| --- | --- | --- | --- |");
    std::fs::create_dir_all("data/probe").unwrap();
    for p in PROBES {
        let _ = std::fs::remove_file("data/probe/vacuum_into_copy.db");
        let s = SqliteEngine::open(&fresh(dir, "feat_sqlite")).unwrap();
        let rs = run_probe_sqlite(&s, p);
        drop(s);
        let _ = std::fs::remove_file("data/probe/vacuum_into_copy.db");
        let t = TursoEngine::open(&fresh(dir, "feat_turso"), &TursoOpts::default()).unwrap();
        let rt = run_probe(&t, p);
        drop(t);
        let _ = std::fs::remove_file("data/probe/vacuum_into_copy.db");
        let tx = TursoEngine::open(&fresh(dir, "feat_turso_x"), &TursoOpts::all_experimental()).unwrap();
        let rx = run_probe(&tx, p);
        drop(tx);
        let cell = |(ok, s): (bool, String)| {
            let s = s.replace('|', "\\|");
            let s = if s.chars().count() > 160 { format!("{}…", s.chars().take(160).collect::<String>()) } else { s };
            format!("{} {}", if ok { "PASS" } else { "FAIL" }, s)
        };
        println!("| {} | {} | {} | {} |", p.name, cell(rs), cell(rt), cell(rx));
    }
}

// -------------------------------------------------------------------------------------------------
// Turso FTS semantics
// -------------------------------------------------------------------------------------------------

fn fts(dir: &str) {
    println!("\n## fts (Turso tantivy FTS)\n");
    let p = fresh(dir, "fts");
    let fo = TursoOpts { index_method: true, ..Default::default() };
    let e = TursoEngine::open(&p, &fo).unwrap();
    let show = |label: &str, r: R<Rows>| println!("- {label}: {}", match r { Ok(rows) => fmt_rows(&rows), Err(e) => format!("ERROR {e}") });
    e.batch("CREATE TABLE m(rid INTEGER PRIMARY KEY, text TEXT NOT NULL, search_extra TEXT NOT NULL DEFAULT '', status INTEGER NOT NULL DEFAULT 2)").unwrap();
    show("CREATE INDEX ... USING fts (text, search_extra)", e.query("CREATE INDEX m_fts ON m USING fts (text, search_extra)", &[]));
    show("partial FTS index (WHERE status <> 5)", e.query("CREATE INDEX m_fts_p ON m USING fts (text) WHERE status <> 5", &[]));
    show("second FTS index on same table, other tokenizer", e.query("CREATE INDEX m_fts_ng ON m USING fts (search_extra) WITH (tokenizer = 'ngram')", &[]));
    show("schema rows", e.query("SELECT type, name, tbl_name FROM sqlite_schema ORDER BY name", &[]));
    e.exec("INSERT INTO m(rid, text, search_extra) VALUES (1, 'The deploy pipeline failed on billing tests', 'billing service')", &[]).unwrap();
    show("read-after-write (autocommit insert, then match 'billing')", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'billing')", &[]));
    e.batch("BEGIN").unwrap();
    e.exec("INSERT INTO m(rid, text) VALUES (2, 'zebra crossing near the office')", &[]).unwrap();
    show("inside open transaction, match 'zebra' (own write)", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'zebra')", &[]));
    e.batch("COMMIT").unwrap();
    show("after COMMIT, match 'zebra'", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'zebra')", &[]));
    e.exec("UPDATE m SET text = 'giraffe crossing' WHERE rid = 2", &[]).unwrap();
    show("after UPDATE text→giraffe: match 'zebra'", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'zebra')", &[]));
    show("after UPDATE: match 'giraffe'", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'giraffe')", &[]));
    e.exec("DELETE FROM m WHERE rid = 2", &[]).unwrap();
    show("after DELETE: match 'giraffe'", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'giraffe')", &[]));
    e.batch("BEGIN").unwrap();
    e.exec("INSERT INTO m(rid, text) VALUES (3, 'rollback ghost')", &[]).unwrap();
    e.batch("ROLLBACK").unwrap();
    show("after ROLLBACK of insert: match 'ghost'", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'ghost')", &[]));
    e.exec("INSERT INTO m(rid, text) VALUES (4, 'Running runners ran quickly to the café')", &[]).unwrap();
    show("stemming: match 'run'", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'run')", &[]));
    show("stemming: match 'running'", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'running')", &[]));
    show("diacritics: match 'cafe'", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'cafe')", &[]));
    show("prefix: match 'runn*'", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'runn*')", &[]));
    show("phrase: match '\"deploy pipeline\"'", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, '\"deploy pipeline\"')", &[]));
    show("boolean: 'billing AND NOT café'", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'billing AND NOT running')", &[]));
    show("column filter: 'search_extra:billing'", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'search_extra:billing')", &[]));
    show("MATCH operator form", e.query("SELECT rid FROM m WHERE (text, search_extra) MATCH 'billing'", &[]));
    show("bm25 score + ORDER BY + LIMIT", e.query("SELECT rid, round(fts_score(text, search_extra, 'billing OR running'), 3) AS s FROM m WHERE fts_match(text, search_extra, 'billing OR running') ORDER BY s DESC LIMIT 5", &[]));
    show("default operator: 'billing nosuchword'", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'billing nosuchword')", &[]));
    show("explicit OR: 'billing OR nosuchword'", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'billing OR nosuchword')", &[]));
    show("NOT form 1: 'billing -running'", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'billing -running')", &[]));
    show("NOT form 2: '+billing -running'", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, '+billing -running')", &[]));
    show("NOT form 3: 'billing AND NOT running' (documented)", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'billing AND NOT running')", &[]));
    show("score, unrounded, WHERE fts_match + ORDER BY score", e.query("SELECT rid, fts_score(text, search_extra, 'billing OR running') AS s FROM m WHERE fts_match(text, search_extra, 'billing OR running') ORDER BY s DESC LIMIT 5", &[]));
    show("score, pattern without WHERE", e.query("SELECT rid, fts_score(text, search_extra, 'billing OR running') AS s FROM m ORDER BY s DESC LIMIT 5", &[]));
    show("score in a subquery then joined (design H16 shape)", e.query("SELECT m.rid, f.s FROM (SELECT rid, fts_score(text, search_extra, 'billing OR running') AS s FROM m WHERE fts_match(text, search_extra, 'billing OR running') ORDER BY s DESC LIMIT 200) f JOIN m ON m.rid = f.rid WHERE m.status IN (2,3,4) ORDER BY f.s DESC LIMIT 50", &[]));
    show("unbalanced quote in query", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, '\"billing')", &[]));
    show("query with ':' and '-' (identifier-like)", e.query("SELECT rid FROM m WHERE fts_match(text, search_extra, 'billing/rounding.rs foo-bar')", &[]));
    show("fts_highlight", e.query("SELECT fts_highlight(text, '[', ']', 'billing') FROM m WHERE rid = 1", &[]));
    show("EXPLAIN QUERY PLAN of filtered FTS query", e.query("EXPLAIN QUERY PLAN SELECT rid FROM m WHERE fts_match(text, search_extra, 'billing') AND status IN (2,3,4) ORDER BY fts_score(text, search_extra, 'billing') DESC LIMIT 10", &[]));
    show("FTS on a WITHOUT ROWID-free contentless variant: CREATE VIRTUAL TABLE ... USING fts5", e.query("CREATE VIRTUAL TABLE f5 USING fts5(text)", &[]));

    // Segment growth: many small commits, then OPTIMIZE INDEX.
    println!("\n### segment growth under single-row commits\n");
    let p2 = fresh(dir, "fts_segments");
    let e2 = TursoEngine::open(&p2, &fo).unwrap();
    e2.batch("CREATE TABLE m(rid INTEGER PRIMARY KEY, text TEXT NOT NULL); CREATE INDEX m_fts ON m USING fts (text);").unwrap();
    let dir_tables = e2.query("SELECT name FROM sqlite_schema WHERE type='table' AND name LIKE '%fts%'", &[]).unwrap();
    println!("- backing tables: {}", fmt_rows(&dir_tables));
    let backing = dir_tables.first().map(|r| r[0].t()).unwrap_or_default();
    let g = Gen::new(1000);
    e2.batch("BEGIN").unwrap();
    for rid in 1..=10_000 {
        e2.exec("INSERT INTO m(rid, text) VALUES (?1, ?2)", &[V::I(rid), V::T(g.memory(rid).text)]).unwrap();
    }
    e2.batch("COMMIT").unwrap();
    let probe_q = |e: &TursoEngine| {
        let mut s = vec![];
        for i in 0..50 {
            let w = word(200 + i);
            let (_, d) = time(|| e.query("SELECT rid FROM m WHERE fts_match(text, ?1) ORDER BY fts_score(text, ?1) DESC LIMIT 50", &[V::T(w)]).unwrap());
            s.push(d);
        }
        stats(&mut s)
    };
    let _ = &backing;
    let seg = |e: &TursoEngine| -> String {
        e.query("PRAGMA page_count", &[]).map(|r| format!("{} pages", fmt_rows(&r))).unwrap_or_else(|x| x)
    };
    println!("- 10k rows in one transaction: db size {}, query {}", seg(&e2), probe_q(&e2).ms());
    for round in 1..=4 {
        for k in 0..500 {
            let rid = 10_000 + (round - 1) * 500 + k + 1;
            e2.exec("INSERT INTO m(rid, text) VALUES (?1, ?2)", &[V::I(rid), V::T(g.memory(rid).text)]).unwrap();
        }
        println!("- after {} single-row commits: db size {}, query {}", round * 500, seg(&e2), probe_q(&e2).ms());
    }
    let (r, d) = time(|| e2.batch("OPTIMIZE INDEX m_fts"));
    println!("- OPTIMIZE INDEX m_fts: {:?} in {:.1} ms; db size {}, query {}", r, d.as_secs_f64() * 1e3, seg(&e2), probe_q(&e2).ms());
    drop(e2);
    let (e3, d) = time(|| TursoEngine::open(&p2, &fo).unwrap());
    let (r, d2) = time(|| e3.query("SELECT count(*) FROM m WHERE fts_match(text, ?1)", &[V::T(word(3))]).unwrap());
    println!("- reopen {:.2} ms; first FTS query after reopen {:.2} ms (count {})", d.as_secs_f64() * 1e3, d2.as_secs_f64() * 1e3, fmt_rows(&r));
    let (_, d3) = time(|| e3.query("SELECT count(*) FROM m WHERE fts_match(text, ?1)", &[V::T(word(4))]).unwrap());
    println!("- second FTS query {:.2} ms", d3.as_secs_f64() * 1e3);
    println!("- integrity_check: {}", e3.query("PRAGMA integrity_check", &[]).map(|r| fmt_rows(&r)).unwrap_or_else(|x| x));
}

// -------------------------------------------------------------------------------------------------
// File-format interop with SQLite
// -------------------------------------------------------------------------------------------------

fn sqlite3_cli(path: &str, sql: &str) -> String {
    match std::process::Command::new("sqlite3").arg(path).arg(sql).output() {
        Ok(o) => {
            let s = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            s.trim().replace('\n', " / ")
        }
        Err(e) => format!("sqlite3 CLI not available: {e}"),
    }
}

fn interop(dir: &str) {
    println!("\n## interop (file format)\n");
    // 1. Turso writes plain tables, indexes, STRICT, partial index; SQLite reads.
    let p = fresh(dir, "interop_turso_plain");
    {
        let e = TursoEngine::open(&p, &TursoOpts::default()).unwrap();
        e.batch("CREATE TABLE t(rid INTEGER PRIMARY KEY, a INTEGER NOT NULL, s INTEGER NOT NULL, txt TEXT) STRICT; CREATE INDEX t_p ON t(a) WHERE s IN (2,3,4);\
                 PRAGMA application_id = 1095583053; PRAGMA user_version = 1;").unwrap();
        e.batch("BEGIN").unwrap();
        for i in 0..20_000 {
            e.exec("INSERT INTO t(a, s, txt) VALUES (?1, ?2, ?3)", &[V::I(i % 100), V::I(i % 6), V::T(format!("row {i} {}", "x".repeat((i % 50) as usize)))]).unwrap();
        }
        e.batch("COMMIT").unwrap();
        println!("- Turso wrote 20k rows (not closed yet); wal size {} B", file_size(&format!("{p}-wal")));
        // Copy the files while Turso still has them open (WAL not checkpointed).
        for suf in ["", "-wal"] {
            let _ = std::fs::copy(format!("{p}{suf}"), format!("{dir}/interop_copy.db{suf}"));
        }
    }
    println!("- after Turso close: wal size {} B (checkpoint on close?)", file_size(&format!("{p}-wal")));
    println!("- sqlite3 CLI on Turso file: {}", sqlite3_cli(&p, "PRAGMA integrity_check; SELECT count(*), sum(a) FROM t; PRAGMA application_id; PRAGMA user_version; EXPLAIN QUERY PLAN SELECT rid FROM t WHERE a=5 AND s IN (2,3,4);"));
    println!("- sqlite3 CLI on copy taken with an un-checkpointed Turso WAL: {}", sqlite3_cli(&format!("{dir}/interop_copy.db"), "PRAGMA integrity_check; SELECT count(*) FROM t;"));
    {
        let s = SqliteEngine::open(&p).unwrap();
        s.exec("INSERT INTO t(a, s, txt) VALUES (1, 2, 'written by sqlite')", &[]).unwrap();
        println!("- rusqlite appends a row to the Turso file: count = {}", s.one("SELECT count(*) FROM t", &[]).unwrap().i());
    }
    {
        let e = TursoEngine::open(&p, &TursoOpts::default()).unwrap();
        println!("- Turso reopens after SQLite wrote: count = {}, integrity_check = {}", e.one("SELECT count(*) FROM t", &[]).unwrap().i(),
            e.query("PRAGMA integrity_check", &[]).map(|r| fmt_rows(&r)).unwrap_or_else(|x| x));
    }

    // 2. Turso file with an FTS index and a generated column; SQLite reads.
    let p2 = fresh(dir, "interop_turso_fts");
    {
        let e = TursoEngine::open(&p2, &TursoOpts::bench()).unwrap();
        e.batch("CREATE TABLE m(rid INTEGER PRIMARY KEY, a INTEGER, text TEXT, cls INTEGER GENERATED ALWAYS AS (a*2) VIRTUAL); CREATE INDEX m_fts ON m USING fts (text);\
                 INSERT INTO m(a, text) VALUES (1, 'hello world'), (2, 'bye world');").unwrap();
    }
    println!("- sqlite3 CLI on a Turso file with an FTS index: {}", sqlite3_cli(&p2, "SELECT count(*) FROM m; PRAGMA integrity_check;"));
    println!("- sqlite3 CLI schema of that file: {}", sqlite3_cli(&p2, "SELECT type||':'||name FROM sqlite_schema;"));
    println!("- sqlite3 CLI with writable_schema=ON: {}", sqlite3_cli(&p2, "PRAGMA writable_schema=ON; SELECT count(*), sum(cls) FROM m;"));

    // 3. SQLite file with FTS5 contentless + vec0; Turso reads.
    let p3 = fresh(dir, "interop_sqlite_fts5");
    {
        let s = SqliteEngine::open(&p3).unwrap();
        s.batch("PRAGMA journal_mode=WAL; CREATE TABLE m(rid INTEGER PRIMARY KEY, text TEXT);\
                 CREATE VIRTUAL TABLE m_fts USING fts5(text, content='', contentless_delete=1, tokenize='porter unicode61 remove_diacritics 2');\
                 CREATE VIRTUAL TABLE v USING vec0(embedding float[4] distance_metric=cosine);\
                 INSERT INTO m VALUES (1,'hello world'); INSERT INTO m_fts(rowid, text) VALUES (1,'hello world'); INSERT INTO v(rowid, embedding) VALUES (1, '[1,0,0,0]');").unwrap();
    }
    {
        match TursoEngine::open(&p3, &TursoOpts::default()) {
            Ok(e) => {
                println!("- Turso opens a SQLite file with fts5 + vec0: ok");
                println!("  - plain table: {}", e.query("SELECT count(*) FROM m", &[]).map(|r| fmt_rows(&r)).unwrap_or_else(|x| x));
                println!("  - fts5 table: {}", e.query("SELECT rowid FROM m_fts WHERE m_fts MATCH 'hello'", &[]).map(|r| fmt_rows(&r)).unwrap_or_else(|x| x));
                println!("  - vec0 table: {}", e.query("SELECT rowid FROM v WHERE embedding MATCH '[1,0,0,0]' AND k = 1", &[]).map(|r| fmt_rows(&r)).unwrap_or_else(|x| x));
                println!("  - write to plain table: {}", e.exec("INSERT INTO m VALUES (2, 'x')", &[]).map(|_| "ok".to_string()).unwrap_or_else(|x| x));
                println!("  - integrity_check: {}", e.query("PRAGMA integrity_check", &[]).map(|r| fmt_rows(&r)).unwrap_or_else(|x| x));
            }
            Err(err) => println!("- Turso opens a SQLite file with fts5 + vec0: error `{err}`"),
        }
    }
    // 4. WITHOUT ROWID table written by SQLite, read and updated by Turso.
    let p4 = fresh(dir, "interop_sqlite_wr");
    {
        let s = SqliteEngine::open(&p4).unwrap();
        s.batch("CREATE TABLE w(k TEXT, n INTEGER, v TEXT, PRIMARY KEY (k,n)) WITHOUT ROWID; INSERT INTO w VALUES ('a',1,'x'),('b',2,'y');").unwrap();
    }
    {
        let e = TursoEngine::open(&p4, &TursoOpts::default()).unwrap();
        println!("- Turso reads a SQLite WITHOUT ROWID table: {}", e.query("SELECT k, n, v FROM w ORDER BY k", &[]).map(|r| fmt_rows(&r)).unwrap_or_else(|x| x));
        println!("- Turso updates it: {}", e.exec("UPDATE w SET v = 'z' WHERE k = 'a'", &[]).map(|n| format!("ok ({n})")).unwrap_or_else(|x| x));
    }
}

// -------------------------------------------------------------------------------------------------
// Encryption at rest
// -------------------------------------------------------------------------------------------------

fn encryption(dir: &str) {
    println!("\n## encryption (experimental)\n");
    let key = "2d7a30108d3eb3e45c90a732041fe54778bdcf707c76749fab7da335d1b39c1d".to_string();
    for cipher in ["aegis256", "aes256gcm"] {
        let p = fresh(dir, &format!("enc_{cipher}"));
        let o = TursoOpts { encryption: Some((cipher.into(), key.clone())), ..Default::default() };
        let r = (|| -> R<()> {
            let e = TursoEngine::open(&p, &o)?;
            e.batch("CREATE TABLE t(v TEXT); CREATE INDEX t_v ON t(v);")?;
            e.batch("BEGIN")?;
            for i in 0..2000 {
                e.exec("INSERT INTO t VALUES (?1)", &[V::T(format!("SECRET_MARKER_{i}"))])?;
            }
            e.batch("COMMIT")?;
            Ok(())
        })();
        println!("- {cipher}: create + 2000 rows: {:?}", r);
        let mut raw = std::fs::read(&p).unwrap_or_default();
        raw.extend(std::fs::read(format!("{p}-wal")).unwrap_or_default());
        let plain = raw.windows(13).any(|w| w == b"SECRET_MARKER");
        println!("  - plaintext marker visible in db+wal bytes: {plain}");
        let reopen = TursoEngine::open(&p, &o).and_then(|e| e.one("SELECT count(*) FROM t", &[]));
        println!("  - reopen with key: {:?}", reopen.map(|v| v.i()));
        let nokey = TursoEngine::open(&p, &TursoOpts::default()).and_then(|e| e.one("SELECT count(*) FROM t", &[]));
        println!("  - reopen without key: {:?}", nokey.map(|v| v.i()));
        let wrong = TursoOpts { encryption: Some((cipher.into(), "00".repeat(32))), ..Default::default() };
        let w = TursoEngine::open(&p, &wrong).and_then(|e| e.one("SELECT count(*) FROM t", &[]));
        println!("  - reopen with wrong key: {:?}", w.map(|v| v.i()));
        println!("  - sqlite3 CLI: {}", sqlite3_cli(&p, "SELECT count(*) FROM t;"));
    }
}

// -------------------------------------------------------------------------------------------------
// MVCC / BEGIN CONCURRENT
// -------------------------------------------------------------------------------------------------

fn mvcc(dir: &str) {
    println!("\n## mvcc (experimental)\n");
    let p = fresh(dir, "mvcc");
    let e = TursoEngine::open(&p, &TursoOpts { index_method: true, ..Default::default() }).unwrap();
    println!("- PRAGMA journal_mode = mvcc: {}", e.query("PRAGMA journal_mode = mvcc", &[]).map(|r| fmt_rows(&r)).unwrap_or_else(|x| x));
    println!("- create table: {:?}", e.batch("CREATE TABLE t(id INTEGER PRIMARY KEY, w INTEGER, v TEXT); CREATE INDEX t_w ON t(w);"));
    println!("- FTS index under MVCC: {:?}", e.batch("CREATE TABLE d(rid INTEGER PRIMARY KEY, text TEXT); CREATE INDEX d_fts ON d USING fts (text);"));
    let n_per = 2000;
    for threads in [1usize, 4] {
        e.batch("DELETE FROM t").unwrap();
        let t = Instant::now();
        let busy = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let mut hs = vec![];
        for k in 0..threads {
            let c = e.connect().unwrap();
            let busy = busy.clone();
            hs.push(std::thread::spawn(move || {
                let mut i = 0;
                while i < n_per {
                    let r = (|| -> R<()> {
                        c.batch("BEGIN CONCURRENT")?;
                        for j in 0..10 {
                            c.exec("INSERT INTO t(id, w, v) VALUES (?1, ?2, 'x')", &[V::I((k * 1_000_000 + i + j) as i64), V::I(k as i64)])?;
                        }
                        c.batch("COMMIT")
                    })();
                    match r {
                        Ok(()) => i += 10,
                        Err(_) => {
                            busy.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let _ = c.batch("ROLLBACK");
                            std::thread::sleep(Duration::from_micros(50));
                        }
                    }
                }
            }));
        }
        for h in hs {
            h.join().unwrap();
        }
        let el = t.elapsed();
        println!("- BEGIN CONCURRENT, {threads} writer thread(s), 10 rows/txn: {:.0} rows/s, {} retries; count = {}",
            (threads * n_per) as f64 / el.as_secs_f64(), busy.load(std::sync::atomic::Ordering::Relaxed),
            e.one("SELECT count(*) FROM t", &[]).unwrap().i());
    }
    // Write-write conflict on the same row.
    let a = e.connect().unwrap();
    let b = e.connect().unwrap();
    e.exec("INSERT INTO t(id, w, v) VALUES (-1, 0, 'x')", &[]).unwrap();
    a.batch("BEGIN CONCURRENT").unwrap();
    b.batch("BEGIN CONCURRENT").unwrap();
    a.exec("UPDATE t SET v = 'a' WHERE id = -1", &[]).unwrap();
    let rb = b.exec("UPDATE t SET v = 'b' WHERE id = -1", &[]);
    let ca = a.batch("COMMIT");
    let cb = if rb.is_ok() { b.batch("COMMIT") } else { let _ = b.batch("ROLLBACK"); Err("update refused".into()) };
    println!("- same-row conflict: a.commit={ca:?} b.update={:?} b.commit={cb:?}", rb.map(|_| ()));
    drop((a, b));
    drop(e);
    println!("- sqlite3 CLI on the MVCC file after close: {}", sqlite3_cli(&p, "SELECT count(*) FROM t; PRAGMA journal_mode;"));
    println!("- files: {:?}", std::fs::read_dir(dir).unwrap().filter_map(|d| d.ok()).map(|d| d.file_name().to_string_lossy().to_string()).filter(|n| n.starts_with("mvcc")).collect::<Vec<_>>());
}

// -------------------------------------------------------------------------------------------------
// FTS write cost: per-statement segment publication
// -------------------------------------------------------------------------------------------------

fn ftsload(dir: &str) {
    println!("\n## ftsload (insert cost with an FTS index)\n");
    println!("- 1-min load before timing: {:.2}", wait_for_quiet(1.5, "ftsload probe"));
    let g = Gen::new(20_000);
    let n = 5_000i64;
    let fo = TursoOpts { index_method: true, ..Default::default() };
    for (label, with_fts, multi) in [
        ("turso, no FTS index, 1 row per INSERT", false, false),
        ("turso, FTS index, 1 row per INSERT", true, false),
        ("turso, FTS index, 500 rows per INSERT statement", true, true),
    ] {
        let p = fresh(dir, "ftsload");
        let e = TursoEngine::open(&p, &fo).unwrap();
        e.batch("CREATE TABLE m(rid INTEGER PRIMARY KEY, text TEXT NOT NULL, search_extra TEXT NOT NULL)").unwrap();
        if with_fts {
            e.batch("CREATE INDEX m_fts ON m USING fts (text, search_extra)").unwrap();
        }
        let t = Instant::now();
        e.batch("BEGIN").unwrap();
        if multi {
            let mut rid = 1;
            while rid <= n {
                let mut sql = String::from("INSERT INTO m(rid, text, search_extra) VALUES ");
                let mut params = vec![];
                for k in 0..500 {
                    if k > 0 { sql.push(','); }
                    sql.push_str(&format!("(?{}, ?{}, ?{})", 3 * k + 1, 3 * k + 2, 3 * k + 3));
                    let m = g.memory(rid + k);
                    params.extend([V::I(rid + k), V::T(m.text), V::T(m.search_extra)]);
                }
                e.exec(&sql, &params).unwrap();
                rid += 500;
            }
        } else {
            for rid in 1..=n {
                let m = g.memory(rid);
                e.exec("INSERT INTO m(rid, text, search_extra) VALUES (?1, ?2, ?3)", &[V::I(rid), V::T(m.text), V::T(m.search_extra)]).unwrap();
            }
        }
        e.batch("COMMIT").unwrap();
        let el = t.elapsed();
        let pages = e.one("PRAGMA page_count", &[]).unwrap().i();
        println!("- {label}: {n} rows in one transaction: {:.2} s ({:.0} rows/s), {} pages", el.as_secs_f64(), n as f64 / el.as_secs_f64(), pages);
    }
    {
        let p = fresh(dir, "ftsload_sqlite");
        let s = SqliteEngine::open(&p).unwrap();
        s.batch("PRAGMA journal_mode=WAL; CREATE TABLE m(rid INTEGER PRIMARY KEY, text TEXT NOT NULL, search_extra TEXT NOT NULL);\
                 CREATE VIRTUAL TABLE m_fts USING fts5(text, search_extra, content='', contentless_delete=1, tokenize='porter unicode61 remove_diacritics 2');\
                 CREATE TRIGGER m_ai AFTER INSERT ON m BEGIN INSERT INTO m_fts(rowid, text, search_extra) VALUES (new.rid, new.text, new.search_extra); END;").unwrap();
        let t = Instant::now();
        s.batch("BEGIN").unwrap();
        for rid in 1..=n {
            let m = g.memory(rid);
            s.exec("INSERT INTO m(rid, text, search_extra) VALUES (?1, ?2, ?3)", &[V::I(rid), V::T(m.text), V::T(m.search_extra)]).unwrap();
        }
        s.batch("COMMIT").unwrap();
        let el = t.elapsed();
        println!("- sqlite FTS5 contentless + trigger, 1 row per INSERT: {n} rows: {:.2} s ({:.0} rows/s), {} pages", el.as_secs_f64(), n as f64 / el.as_secs_f64(), s.one("PRAGMA page_count", &[]).unwrap().i());
    }
}

// -------------------------------------------------------------------------------------------------
// Misc: backups of FTS databases, flags needed to reopen, checkpoint on close
// -------------------------------------------------------------------------------------------------

fn misc(dir: &str) {
    println!("\n## misc\n");
    let fo = TursoOpts { index_method: true, ..Default::default() };
    let p = fresh(dir, "misc_fts");
    {
        let e = TursoEngine::open(&p, &fo).unwrap();
        e.batch("CREATE TABLE m(rid INTEGER PRIMARY KEY, text TEXT NOT NULL); CREATE INDEX m_fts ON m USING fts (text);").unwrap();
        let g = Gen::new(1000);
        e.batch("BEGIN").unwrap();
        let mut sql = String::from("INSERT INTO m(rid, text) VALUES ");
        let mut prm = vec![];
        for k in 0..500 {
            if k > 0 { sql.push(','); }
            sql.push_str(&format!("(?{}, ?{})", 2 * k + 1, 2 * k + 2));
            prm.extend([V::I(k as i64 + 1), V::T(g.memory(k as i64 + 1).text)]);
        }
        e.exec(&sql, &prm).unwrap();
        e.batch("COMMIT").unwrap();
        let copy = format!("{dir}/misc_fts_copy.db");
        remove_db(&copy);
        println!("- VACUUM INTO on a database with an FTS index: {:?}", e.batch(&format!("VACUUM INTO '{copy}'")));
        let c = TursoEngine::open(&copy, &fo).unwrap();
        println!("  - copy: rows {:?}, FTS count for '{}' {:?} (source {:?})",
            c.one("SELECT count(*) FROM m", &[]).map(|v| v.i()), word(3),
            c.one(&format!("SELECT count(*) FROM m WHERE fts_match(text, '{}')", word(3)), &[]).map(|v| v.i()),
            e.one(&format!("SELECT count(*) FROM m WHERE fts_match(text, '{}')", word(3)), &[]).map(|v| v.i()));
        println!("  - copy integrity_check: {:?}", c.query("PRAGMA integrity_check", &[]).map(|r| fmt_rows(&r)));
    }
    println!("- WAL bytes after the last handle was dropped: {}", file_size(&format!("{p}-wal")));
    match TursoEngine::open(&p, &TursoOpts::default()) {
        Ok(e) => {
            println!("- reopen WITHOUT the index_method flag: ok");
            println!("  - plain query: {:?}", e.one("SELECT count(*) FROM m", &[]).map(|v| v.i()));
            println!("  - FTS query: {:?}", e.one(&format!("SELECT count(*) FROM m WHERE fts_match(text, '{}')", word(3)), &[]).map(|v| v.i()));
            println!("  - INSERT (index must be maintained): {:?}", e.exec("INSERT INTO m(rid, text) VALUES (100000, 'kilo lima')", &[]));
        }
        Err(err) => println!("- reopen WITHOUT the index_method flag: error `{err}`"),
    }
    // DROP the FTS index, then SQLite can open the file again?
    {
        let e = TursoEngine::open(&p, &fo).unwrap();
        println!("- DROP INDEX m_fts: {:?}", e.batch("DROP INDEX m_fts"));
        println!("  - remaining schema: {:?}", e.query("SELECT type, name FROM sqlite_schema", &[]).map(|r| fmt_rows(&r)));
    }
    println!("- sqlite3 CLI after DROP INDEX: {}", sqlite3_cli(&p, "PRAGMA integrity_check; SELECT count(*) FROM m;"));
}

/// Single-row INSERT cost with an FTS index under different auto-merge thresholds.
fn ftsmerge(dir: &str) {
    println!("\n## ftsmerge (single-row INSERT cost vs PRAGMA fts_merge_threshold)\n");
    let g = Gen::new(20_000);
    let fo = TursoOpts { index_method: true, ..Default::default() };
    for thr in ["32 (default)", "0", "1000"] {
        let p = fresh(dir, "ftsmerge");
        let e = TursoEngine::open(&p, &fo).unwrap();
        e.batch("CREATE TABLE m(rid INTEGER PRIMARY KEY, text TEXT NOT NULL); CREATE INDEX m_fts ON m USING fts (text);").unwrap();
        let v = thr.split(' ').next().unwrap();
        println!("- set threshold {v}: {:?}", e.batch(&format!("PRAGMA fts_merge_threshold = {v}")));
        let t = Instant::now();
        e.batch("BEGIN").unwrap();
        for rid in 1..=1000 {
            e.exec("INSERT INTO m(rid, text) VALUES (?1, ?2)", &[V::I(rid), V::T(g.memory(rid).text)]).unwrap();
        }
        e.batch("COMMIT").unwrap();
        let el = t.elapsed();
        let (_, q) = time(|| e.one(&format!("SELECT count(*) FROM m WHERE fts_match(text, '{}')", word(3)), &[]).unwrap());
        println!("  - threshold {thr}: 1000 single-row INSERTs in one txn: {:.0} rows/s; then one FTS count query {:.1} ms; pages {}",
            1000.0 / el.as_secs_f64(), q.as_secs_f64() * 1e3, e.one("PRAGMA page_count", &[]).unwrap().i());
    }
}
