//! Compatibility probes, run by each engine's binary (outputs merged by `tables.py`).
//!
//! Usage: probe ddl|features|vector|interop-make <path>|interop-check <path>|version [dir]
//!
//!   ddl            the design DDL statement by statement (S-3 snapshot and the current docs revision)
//!   features       S-3's SQL feature and PRAGMA probes plus FTS5 options and libSQL vector probes
//!   vector         libSQL vector-index semantics (transactions, savepoints, UPDATE/DELETE, options)
//!   interop-make   writes a store with the design DDL, data and (libSQL) a vector index
//!   interop-check  opens a file written by the other engine: integrity, reads, writes

use libsql_spike::*;

fn fresh(dir: &str, name: &str) -> String {
    std::fs::create_dir_all(dir).unwrap();
    let p = format!("{dir}/{name}_{ENGINE}.db");
    remove_db(&p);
    p
}

fn fmt_rows(rows: &Rows) -> String {
    rows.iter().map(|r| r.iter().map(|v| v.t()).collect::<Vec<_>>().join("|")).collect::<Vec<_>>().join("; ")
}

fn first_line(s: &str) -> String {
    let l = s.lines().next().unwrap_or("");
    if l.len() > 90 { format!("{}…", &l[..90]) } else { l.to_string() }
}

fn run_ddl(e: &dyn Engine, file: &str, src: &str) -> (usize, usize) {
    let stmts = split_sql(src);
    let mut ok = 0;
    let mut fails = vec![];
    for s in &stmts {
        match e.batch(s) {
            Ok(()) => ok += 1,
            Err(err) => fails.push((first_line(s), err.replace('\n', " "))),
        }
    }
    println!("\n### {}: {file}: {ok}/{} statements OK\n", engine_version(), stmts.len());
    for (s, err) in &fails {
        println!("- FAIL `{s}` → {err}");
    }
    let ic = e.one("PRAGMA integrity_check", &[]).map(|v| v.t()).unwrap_or_else(|x| x);
    let fk = e.query("PRAGMA foreign_key_check", &[]).map(|r| r.len()).unwrap_or(999);
    println!("- integrity_check: {ic}; foreign_key_check rows: {fk}");
    (ok, stmts.len())
}

fn ddl(dir: &str) {
    println!("## ddl ({})", engine_version());
    for (file, src) in [
        ("store_v1.sql (S-3 snapshot)", include_str!("../../sql/store_v1.sql")),
        ("registry_v1.sql (S-3 snapshot)", include_str!("../../sql/registry_v1.sql")),
        ("store_current.sql (docs §7.4 today)", include_str!("../../sql/store_current.sql")),
        ("registry_current.sql (docs §7.5 today)", include_str!("../../sql/registry_current.sql")),
        ("bench.sql (benchmark schema)", include_str!("../../sql/bench.sql")),
    ] {
        let e = Db::open(&fresh(dir, "ddl")).unwrap();
        e.batch("PRAGMA foreign_keys=ON").unwrap();
        run_ddl(&e, file, src);
    }
}

// -------------------------------------------------------------------------------------------------
// Feature probes (S-3's list, minus Turso-only items, plus FTS5 options and libSQL vector items)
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
    Probe { name: "WITH RECURSIVE (graph walk, depth 3)", setup: "CREATE TABLE e(a INTEGER, b INTEGER); INSERT INTO e VALUES (1,2),(2,3),(3,4),(4,5),(1,6);",
        check: "WITH RECURSIVE r(n,d) AS (SELECT 1,0 UNION SELECT e.b, r.d+1 FROM e JOIN r ON e.a=r.n WHERE r.d<3) SELECT count(*) FROM r", expect: "5" },
    Probe { name: "Partial index used by a literal predicate (EQP)", setup: "CREATE TABLE t(rid INTEGER PRIMARY KEY, a INTEGER, s INTEGER); CREATE INDEX t_p ON t(a) WHERE s IN (2,3,4);",
        check: "EXPLAIN QUERY PLAN SELECT rid FROM t WHERE a = 5 AND s IN (2,3,4)", expect: "~t_p" },
    Probe { name: "Partial index with IS NOT NULL implied by equality (EQP)", setup: "CREATE TABLE t(rid INTEGER PRIMARY KEY, a INTEGER, s INTEGER); CREATE INDEX t_n ON t(a, s) WHERE a IS NOT NULL AND s IN (2,3,4);",
        check: "EXPLAIN QUERY PLAN SELECT s FROM t WHERE a = 5 AND s IN (2,3,4)", expect: "~t_n" },
    Probe { name: "Covering index (EQP says COVERING)", setup: "CREATE TABLE t(rid INTEGER PRIMARY KEY, a INTEGER, b INTEGER, c TEXT); CREATE INDEX t_c ON t(a, b);",
        check: "EXPLAIN QUERY PLAN SELECT b FROM t WHERE a = 1", expect: "~COVERING" },
    Probe { name: "DESC partial index serves ORDER BY ... DESC LIMIT", setup: "CREATE TABLE t(rid INTEGER PRIMARY KEY, ts INTEGER, s INTEGER); CREATE INDEX t_d ON t(ts DESC) WHERE s IN (1,2,3,4);",
        check: "EXPLAIN QUERY PLAN SELECT rid FROM t WHERE s IN (1,2,3,4) ORDER BY ts DESC LIMIT 5", expect: "~t_d" },
    Probe { name: "Composite seek a = ? AND b IN (list) (EQP)", setup: "CREATE TABLE v(rid INTEGER PRIMARY KEY, s INTEGER, m INTEGER, UNIQUE (s, m));",
        check: "EXPLAIN QUERY PLAN SELECT rid FROM v WHERE s = 1 AND m IN (5,6,7,8)", expect: "~(s=? AND m=?)" },
    Probe { name: "WITHOUT ROWID: UPDATE, DELETE, secondary index, FK cascade", setup: "PRAGMA foreign_keys=ON; CREATE TABLE p(rid INTEGER PRIMARY KEY); CREATE TABLE w(k TEXT, p INTEGER NOT NULL REFERENCES p(rid) ON DELETE CASCADE, v TEXT, PRIMARY KEY (k, p)) STRICT, WITHOUT ROWID; CREATE INDEX w_p ON w(p); INSERT INTO p VALUES (1),(2); INSERT INTO w VALUES ('a',1,'x'),('b',2,'y'),('c',2,'z'); UPDATE w SET v='q' WHERE k='b'; DELETE FROM w WHERE k='c'; DELETE FROM p WHERE rid=1;",
        check: "SELECT group_concat(k||v) FROM w", expect: "bq" },
    Probe { name: "FOREIGN KEY self-reference ON DELETE SET NULL", setup: "PRAGMA foreign_keys=ON; CREATE TABLE m(rid INTEGER PRIMARY KEY, sup INTEGER REFERENCES m(rid) ON DELETE SET NULL); INSERT INTO m VALUES (1,NULL),(2,1); DELETE FROM m WHERE rid=1;",
        check: "SELECT rid, sup FROM m", expect: "2|NULL" },
    Probe { name: "PRAGMA foreign_key_check", setup: "PRAGMA foreign_keys=OFF; CREATE TABLE p(rid INTEGER PRIMARY KEY); CREATE TABLE c(rid INTEGER PRIMARY KEY, p INTEGER REFERENCES p(rid)); INSERT INTO c(p) VALUES (99);",
        check: "PRAGMA foreign_key_check", expect: "~c" },
    Probe { name: "Triggers: AFTER INSERT ... WHEN, AFTER UPDATE OF, AFTER DELETE", setup: "CREATE TABLE m(rid INTEGER PRIMARY KEY, txt TEXT, s INTEGER); CREATE TABLE log(op TEXT, rid INTEGER);\
        CREATE TRIGGER m_ai AFTER INSERT ON m WHEN new.s <> 5 BEGIN INSERT INTO log VALUES ('i', new.rid); END;\
        CREATE TRIGGER m_au AFTER UPDATE OF txt, s ON m BEGIN DELETE FROM log WHERE rid = old.rid; INSERT INTO log SELECT 'u', new.rid WHERE new.s <> 5; END;\
        CREATE TRIGGER m_ad AFTER DELETE ON m BEGIN DELETE FROM log WHERE rid = old.rid; END;\
        INSERT INTO m VALUES (1,'a',2),(2,'b',5),(3,'c',2); UPDATE m SET s=5 WHERE rid=3; UPDATE m SET txt='z' WHERE rid=1; DELETE FROM m WHERE rid=2;",
        check: "SELECT op, rid FROM log ORDER BY rid", expect: "u|1" },
    Probe { name: "UPSERT against a partial unique index (jobs_once coalescing)", setup: "CREATE TABLE j(rid INTEGER PRIMARY KEY, kind INTEGER, target TEXT, state INTEGER, prio INTEGER); CREATE UNIQUE INDEX j_once ON j(kind, target) WHERE state = 0;\
        INSERT INTO j(kind,target,state,prio) VALUES (1,'m:1',0,1); INSERT INTO j(kind,target,state,prio) VALUES (1,'m:1',0,9) ON CONFLICT (kind, target) WHERE state = 0 DO UPDATE SET prio = max(prio, excluded.prio);",
        check: "SELECT count(*), max(prio) FROM j", expect: "1|9" },
    Probe { name: "RETURNING on UPDATE", setup: "CREATE TABLE t(rid INTEGER PRIMARY KEY, v TEXT); INSERT INTO t(v) VALUES ('a');",
        check: "UPDATE t SET v='b' WHERE rid=1 RETURNING rid, v", expect: "1|b" },
    Probe { name: "Generated column VIRTUAL + index on it", setup: "CREATE TABLE g(rid INTEGER PRIMARY KEY, a INTEGER, k INTEGER, cls INTEGER GENERATED ALWAYS AS (CASE WHEN a = 4 THEN 4 WHEN k IN (2,4) THEN 1 ELSE 2 END) VIRTUAL); CREATE INDEX g_c ON g(cls); INSERT INTO g(a,k) VALUES (4,1),(1,2),(1,1);",
        check: "SELECT group_concat(cls) FROM (SELECT cls FROM g ORDER BY rid)", expect: "4,1,2" },
    Probe { name: "STRICT refuses text in INTEGER column", setup: "CREATE TABLE s(rid INTEGER PRIMARY KEY, n INTEGER NOT NULL) STRICT;",
        check: "INSERT INTO s(n) VALUES ('abc') RETURNING rid", expect: "ERR" },
    Probe { name: "JSON: json_extract, ->>, json_each, json_group_array", setup: "",
        check: "SELECT json_extract('{\"a\":[1,2]}','$.a[1]'), '{\"b\":\"x\"}' ->> '$.b', (SELECT count(*) FROM json_each('[1,2,3]')), (SELECT json_group_array(value) FROM json_each('[3,4]'))", expect: "2|x|3|[3,4]" },
    Probe { name: "SAVEPOINT / ROLLBACK TO / RELEASE inside BEGIN", setup: "CREATE TABLE t(v INTEGER); BEGIN; INSERT INTO t VALUES (1); SAVEPOINT op; INSERT INTO t VALUES (2); ROLLBACK TO op; RELEASE op; SAVEPOINT op2; INSERT INTO t VALUES (3); RELEASE op2; COMMIT;",
        check: "SELECT group_concat(v) FROM t", expect: "1,3" },
    Probe { name: "Window: row_number() OVER (PARTITION BY ...)", setup: "CREATE TABLE e(a INTEGER, b INTEGER); INSERT INTO e VALUES (1,1),(1,2),(1,3),(2,1),(2,2);",
        check: "SELECT count(*) FROM (SELECT a, b, row_number() OVER (PARTITION BY a ORDER BY b DESC) AS rn FROM e) WHERE rn <= 2", expect: "4" },
    Probe { name: "UPDATE ... FROM", setup: "CREATE TABLE a(id INTEGER PRIMARY KEY, v INTEGER); CREATE TABLE b(id INTEGER PRIMARY KEY, v INTEGER); INSERT INTO a VALUES (1,0); INSERT INTO b VALUES (1,9); UPDATE a SET v = b.v FROM b WHERE a.id = b.id;",
        check: "SELECT v FROM a", expect: "9" },
    Probe { name: "ALTER TABLE ADD / RENAME / DROP COLUMN", setup: "CREATE TABLE t(a INTEGER, b INTEGER); ALTER TABLE t ADD COLUMN c TEXT NOT NULL DEFAULT ''; ALTER TABLE t RENAME COLUMN b TO bb; ALTER TABLE t DROP COLUMN c;",
        check: "SELECT group_concat(name) FROM pragma_table_info('t')", expect: "a,bb" },
    Probe { name: "VACUUM INTO (online backup)", setup: "CREATE TABLE t(a INTEGER); INSERT INTO t VALUES (1);",
        check: "VACUUM INTO 'data/probe/vacuum_into_copy.db'", expect: "" },
    Probe { name: "PRAGMA application_id / user_version round trip", setup: "PRAGMA application_id = 1095583053; PRAGMA user_version = 7;",
        check: "SELECT * FROM pragma_application_id, pragma_user_version", expect: "1095583053|7" },
    Probe { name: "PRAGMA integrity_check", setup: "CREATE TABLE t(a INTEGER); CREATE INDEX t_a ON t(a); INSERT INTO t VALUES (1),(2);", check: "PRAGMA integrity_check", expect: "ok" },
    // ---- Pragmas of design §7.1 / §7.2 ----
    Probe { name: "PRAGMA journal_mode = WAL", setup: "", check: "PRAGMA journal_mode = WAL", expect: "wal" },
    Probe { name: "PRAGMA synchronous = FULL (reads back 2)", setup: "PRAGMA synchronous = FULL;", check: "PRAGMA synchronous", expect: "2" },
    Probe { name: "PRAGMA synchronous = NORMAL (reads back 1)", setup: "PRAGMA synchronous = NORMAL;", check: "PRAGMA synchronous", expect: "1" },
    Probe { name: "PRAGMA foreign_keys = ON (reads back 1)", setup: "PRAGMA foreign_keys = ON;", check: "PRAGMA foreign_keys", expect: "1" },
    Probe { name: "PRAGMA foreign_keys default on a new connection", setup: "", check: "PRAGMA foreign_keys", expect: "~" },
    Probe { name: "PRAGMA busy_timeout = 5000 (read back)", setup: "PRAGMA busy_timeout = 5000;", check: "PRAGMA busy_timeout", expect: "5000" },
    Probe { name: "PRAGMA trusted_schema = OFF", setup: "PRAGMA trusted_schema = OFF;", check: "PRAGMA trusted_schema", expect: "0" },
    Probe { name: "PRAGMA temp_store = MEMORY", setup: "PRAGMA temp_store = MEMORY;", check: "PRAGMA temp_store", expect: "2" },
    Probe { name: "PRAGMA wal_autocheckpoint = 1000", setup: "", check: "PRAGMA wal_autocheckpoint = 1000", expect: "~1000" },
    Probe { name: "PRAGMA journal_size_limit = 67108864", setup: "", check: "PRAGMA journal_size_limit = 67108864", expect: "~67108864" },
    Probe { name: "PRAGMA mmap_size = 67108864", setup: "", check: "PRAGMA mmap_size = 67108864", expect: "~67108864" },
    Probe { name: "PRAGMA cache_size = -8192", setup: "PRAGMA cache_size = -8192;", check: "PRAGMA cache_size", expect: "-8192" },
    Probe { name: "PRAGMA fullfsync = ON (read back; effective on macOS only)", setup: "PRAGMA fullfsync = ON;", check: "PRAGMA fullfsync", expect: "1" },
    Probe { name: "PRAGMA checkpoint_fullfsync = ON (read back; effective on macOS only)", setup: "PRAGMA checkpoint_fullfsync = ON;", check: "PRAGMA checkpoint_fullfsync", expect: "1" },
    Probe { name: "PRAGMA query_only = 1 refuses writes", setup: "CREATE TABLE t(a INTEGER); PRAGMA query_only = 1;", check: "INSERT INTO t VALUES (1) RETURNING a", expect: "ERR" },
    Probe { name: "PRAGMA wal_checkpoint(TRUNCATE)", setup: "PRAGMA journal_mode=WAL; CREATE TABLE t(a INTEGER); INSERT INTO t VALUES (1);", check: "PRAGMA wal_checkpoint(TRUNCATE)", expect: "~0" },
    // ---- FTS5 options used by the design ----
    Probe { name: "FTS5 contentless + contentless_delete=1 + porter unicode61 remove_diacritics 2", setup: "CREATE VIRTUAL TABLE f USING fts5(text, search_extra, content='', contentless_delete=1, tokenize='porter unicode61 remove_diacritics 2'); INSERT INTO f(rowid, text, search_extra) VALUES (1,'running in the café',''),(2,'walked','x'); DELETE FROM f WHERE rowid=2;",
        check: "SELECT group_concat(rowid) FROM f WHERE f MATCH 'run AND cafe'", expect: "1" },
    Probe { name: "FTS5 trigram tokenizer (substring match)", setup: "CREATE VIRTUAL TABLE n USING fts5(names, content='', contentless_delete=1, tokenize='trigram'); INSERT INTO n(rowid, names) VALUES (7,'Kubernetes K8s'),(8,'Postgres');",
        check: "SELECT group_concat(rowid) FROM n WHERE n MATCH 'berne'", expect: "7" },
    Probe { name: "FTS5 bm25(), rank, ORDER BY rowid DESC LIMIT (AM-ADR-47 window)", setup: "CREATE VIRTUAL TABLE f USING fts5(t, content='', contentless_delete=1); INSERT INTO f(rowid,t) VALUES (1,'a b'),(2,'a'),(3,'a a c');",
        check: "SELECT group_concat(rowid) FROM (SELECT rowid FROM f WHERE f MATCH 'a' ORDER BY rowid DESC LIMIT 2)", expect: "3,2" },
    Probe { name: "fts5vocab row mode (term document counts, AM-ADR-47)", setup: "CREATE VIRTUAL TABLE f USING fts5(t, content='', contentless_delete=1); INSERT INTO f(rowid,t) VALUES (1,'a b'),(2,'a'),(3,'a c'); CREATE VIRTUAL TABLE fv USING fts5vocab(f, 'row');",
        check: "SELECT term, doc FROM fv WHERE term = 'a'", expect: "a|3" },
    Probe { name: "FTS5 contentless_unindexed (SQLite 3.48+; not used by the design)", setup: "",
        check: "CREATE VIRTUAL TABLE f USING fts5(t, u UNINDEXED, content='', contentless_unindexed=1)", expect: "" },
    // ---- Vectors ----
    Probe { name: "Native vector functions: vector32 / vector_distance_cos", setup: "", check: "SELECT round(vector_distance_cos(vector32('[1,0]'), vector32('[0,1]')), 3)", expect: "1" },
    Probe { name: "F32_BLOB(n) column type in a STRICT table", setup: "", check: "CREATE TABLE v(rid INTEGER PRIMARY KEY, e F32_BLOB(4)) STRICT", expect: "" },
    Probe { name: "libsql_vector_idx on F32_BLOB(4) + vector_top_k", setup: "CREATE TABLE v(rid INTEGER PRIMARY KEY, e F32_BLOB(4)); CREATE INDEX v_idx ON v(libsql_vector_idx(e)); INSERT INTO v VALUES (1, vector32('[1,0,0,0]')), (2, vector32('[0,1,0,0]')), (3, vector32('[0.9,0.1,0,0]'));",
        check: "SELECT group_concat(id) FROM vector_top_k('v_idx', vector32('[1,0,0,0]'), 2)", expect: "~1" },
];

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
            let ok = if let Some(sub) = exp.strip_prefix('~') { s.contains(sub) } else if exp.is_empty() { true } else { s == exp };
            (ok, s)
        }
    }
}

fn features(dir: &str) {
    println!("## features ({})", engine_version());
    std::fs::create_dir_all("data/probe").unwrap();
    for p in PROBES {
        let _ = std::fs::remove_file("data/probe/vacuum_into_copy.db");
        let e = Db::open(&fresh(dir, "feat")).unwrap();
        let (ok, s) = run_probe(&e, p);
        let s = s.replace('|', "\\|");
        let s = if s.chars().count() > 140 { format!("{}…", s.chars().take(140).collect::<String>()) } else { s };
        println!("| {} | {} {} |", p.name, if ok { "PASS" } else { "FAIL" }, s);
    }
    // Compile options that matter for parity.
    let e = Db::open(":memory:").unwrap();
    let opts = e.query("PRAGMA compile_options", &[]).map(|r| r.iter().map(|x| x[0].t()).collect::<Vec<_>>().join(" ")).unwrap_or_default();
    println!("\ncompile_options: {opts}");
}

// -------------------------------------------------------------------------------------------------
// libSQL vector index semantics
// -------------------------------------------------------------------------------------------------

fn show(label: &str, r: R<Rows>) {
    println!("- {label}: {}", match r { Ok(rows) => fmt_rows(&rows), Err(e) => format!("ERROR {}", e.replace('\n', " ")) });
}

fn vector(dir: &str) {
    println!("## vector ({})", engine_version());
    let e = Db::open(&fresh(dir, "vec")).unwrap();
    e.batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON").unwrap();
    show("create table", e.query("CREATE TABLE v(rid INTEGER PRIMARY KEY, e F32_BLOB(4))", &[]));
    show("index with options", e.query("CREATE INDEX v_idx ON v(libsql_vector_idx(e, 'metric=cosine', 'compress_neighbors=float1bit', 'max_neighbors=16'))", &[]));
    show("schema objects", e.query("SELECT type, name, coalesce(sql,'') FROM sqlite_master ORDER BY name", &[]));
    show("insert 3", e.query("INSERT INTO v VALUES (1, vector32('[1,0,0,0]')), (2, vector32('[0,1,0,0]')), (3, vector32('[0.9,0.1,0,0]'))", &[]));
    show("top_k", e.query("SELECT id FROM vector_top_k('v_idx', vector32('[1,0,0,0]'), 3)", &[]));
    show("top_k join + distance", e.query("SELECT v.rid, round(vector_distance_cos(v.e, vector32('[1,0,0,0]')),4) FROM vector_top_k('v_idx', vector32('[1,0,0,0]'), 3) k JOIN v ON v.rid = k.id", &[]));
    show("rollback removes index entry", e.batch("BEGIN; INSERT INTO v VALUES (4, vector32('[1,0,0,0.01]')); ROLLBACK").and_then(|_| e.query("SELECT group_concat(id) FROM vector_top_k('v_idx', vector32('[1,0,0,0.01]'), 4)", &[])));
    show("savepoint rollback", e.batch("BEGIN; SAVEPOINT a; INSERT INTO v VALUES (5, vector32('[1,0,0,0.02]')); ROLLBACK TO a; RELEASE a; INSERT INTO v VALUES (6, vector32('[0,0,1,0]')); COMMIT").and_then(|_| e.query("SELECT group_concat(id) FROM vector_top_k('v_idx', vector32('[1,0,0,0.02]'), 10)", &[])));
    show("update moves vector", e.batch("UPDATE v SET e = vector32('[0,0,0,1]') WHERE rid = 1").and_then(|_| e.query("SELECT id FROM vector_top_k('v_idx', vector32('[0,0,0,1]'), 1)", &[])));
    show("delete", e.batch("DELETE FROM v WHERE rid = 1").and_then(|_| e.query("SELECT group_concat(id) FROM vector_top_k('v_idx', vector32('[0,0,0,1]'), 10)", &[])));
    show("NULL vector allowed (not indexed)", e.query("INSERT INTO v VALUES (7, NULL) RETURNING rid", &[]));
    show("wrong dimension refused", e.query("INSERT INTO v VALUES (8, vector32('[1,0,0]')) RETURNING rid", &[]));
    show("plain f32 blob accepted", e.query("INSERT INTO v VALUES (9, ?1) RETURNING rid", &[V::B(f32_blob(&[0.5, 0.5, 0.5, 0.5]))]));
    show("shadow row count vs table", e.query("SELECT (SELECT count(*) FROM v_idx_shadow), (SELECT count(*) FROM v WHERE e IS NOT NULL)", &[]));
    show("integrity_check", e.query("PRAGMA integrity_check", &[]));
    show("index params (libsql_vector_meta_shadow)", e.query("SELECT name, length(metadata) FROM libsql_vector_meta_shadow", &[]));
    show("vector index on STRICT table", e.batch("CREATE TABLE s(rid INTEGER PRIMARY KEY, e F32_BLOB(4)) STRICT; CREATE INDEX s_idx ON s(libsql_vector_idx(e))").map(|_| vec![vec![V::T("ok".into())]]));
    show("vector index on BLOB column of a STRICT table", e.batch("CREATE TABLE s2(rid INTEGER PRIMARY KEY, e BLOB NOT NULL) STRICT; CREATE INDEX s2_idx ON s2(libsql_vector_idx(e))").map(|_| vec![vec![V::T("ok".into())]]));
    show("partial vector index (WHERE)", e.batch("CREATE TABLE p(rid INTEGER PRIMARY KEY, tier INTEGER, e F32_BLOB(4)); CREATE INDEX p_idx ON p(libsql_vector_idx(e)) WHERE tier = 0").map(|_| vec![vec![V::T("ok".into())]]));
    show("vector index on WITHOUT ROWID table", e.batch("CREATE TABLE w(k INTEGER PRIMARY KEY, e F32_BLOB(4)) WITHOUT ROWID; CREATE INDEX w_idx ON w(libsql_vector_idx(e))").map(|_| vec![vec![V::T("ok".into())]]));
    show("filter needs a post-filter (top_k then WHERE)", e.query("SELECT v.rid FROM vector_top_k('v_idx', vector32('[0,1,0,0]'), 3) k JOIN v ON v.rid = k.id WHERE v.rid <> 2", &[]));
    for t in ["F32_BLOB", "F8_BLOB", "F1BIT_BLOB", "F16_BLOB", "FB16_BLOB", "F64_BLOB"] {
        let ok = e.batch(&format!("CREATE TABLE t_{t}(rid INTEGER PRIMARY KEY, e {t}(8)); CREATE INDEX i_{t} ON t_{t}(libsql_vector_idx(e)); INSERT INTO t_{t} VALUES (1, vector('[1,0,0,0,0,0,0,0]'));"));
        show(&format!("column type {t}(8) + index + insert"), ok.and_then(|_| e.query(&format!("SELECT count(*) FROM vector_top_k('i_{t}', vector('[1,0,0,0,0,0,0,0]'), 1)"), &[])));
    }
    for opt in ["'compress_neighbors=float8'", "'compress_neighbors=float1bit'", "'max_neighbors=8'", "'search_l=50'", "'insert_l=20'", "'alpha=1.4'", "'metric=l2'", "'metric=l2', 'compress_neighbors=float1bit'"] {
        let t = format!("o{}", opt.len());
        let _ = e.batch(&format!("DROP TABLE IF EXISTS {t}"));
        show(&format!("index option {opt}"), e.batch(&format!("CREATE TABLE {t}(rid INTEGER PRIMARY KEY, e F32_BLOB(8)); CREATE INDEX {t}_i ON {t}(libsql_vector_idx(e, {opt}))")).map(|_| vec![vec![V::T("ok".into())]]));
    }
    show("final integrity_check", e.query("PRAGMA integrity_check", &[]));
}

// -------------------------------------------------------------------------------------------------
// Interop
// -------------------------------------------------------------------------------------------------

fn interop_make(path: &str) {
    remove_db(path);
    let e = Db::open(path).unwrap();
    e.batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA application_id = 1095583053; PRAGMA user_version = 1;").unwrap();
    e.batch(include_str!("../../sql/store_current.sql")).unwrap();
    e.batch("INSERT INTO nodes (rid, id, ref, name, name_key, kind, trust, created_at, updated_at) VALUES (1, 'n1', 'n-1', 'Kubernetes', 'kubernetes', 'tool', 2, 0, 0);
             INSERT INTO node_names(rowid, names) VALUES (1, 'Kubernetes K8s');
             INSERT INTO memories (rid, id, ref, authority, kind, origin, trust, status, text, text_hash, valid_from, recorded_at, created_by) VALUES (1, 'm1', 'm-1', 2, 1, 1, 2, 2, 'the cluster runs kubernetes', 1, 0, 0, 'x'), (2, 'm2', 'm-2', 2, 1, 1, 2, 2, 'running backups nightly', 2, 0, 0, 'x');").unwrap();
    if ENGINE == "libsql" {
        e.batch("CREATE TABLE vec_lib (rid INTEGER PRIMARY KEY, e F32_BLOB(4)); CREATE INDEX vec_lib_idx ON vec_lib(libsql_vector_idx(e, 'compress_neighbors=float1bit'));
                 INSERT INTO vec_lib VALUES (1, vector32('[1,0,0,0]')), (2, vector32('[0,1,0,0]'));").unwrap();
    }
    e.query("PRAGMA wal_checkpoint(TRUNCATE)", &[]).unwrap();
    println!("made {path} with {} (schema objects: {})", engine_version(), e.one("SELECT count(*) FROM sqlite_master", &[]).unwrap().i());
}

fn interop_check(path: &str) {
    println!("### {} opens {path}", engine_version());
    let e = match Db::open(path) {
        Ok(e) => e,
        Err(err) => { println!("- open: ERROR {err}"); return; }
    };
    show("integrity_check", e.query("PRAGMA integrity_check", &[]));
    show("application_id, user_version", e.query("SELECT * FROM pragma_application_id, pragma_user_version", &[]));
    show("count memories", e.query("SELECT count(*) FROM memories", &[]));
    show("FTS5 query (porter)", e.query("SELECT group_concat(rowid) FROM memory_fts WHERE memory_fts MATCH 'run'", &[]));
    show("trigram query", e.query("SELECT group_concat(rowid) FROM node_names WHERE node_names MATCH 'berne'", &[]));
    show("insert memory (FTS5 trigger)", e.query("INSERT INTO memories (rid, id, ref, authority, kind, origin, trust, status, text, text_hash, valid_from, recorded_at, created_by) VALUES (3, 'm3', 'm-3', 2, 1, 1, 2, 2, 'kubernetes upgrade', 3, 0, 0, 'x') RETURNING rid", &[]));
    let has_vec = e.one("SELECT count(*) FROM sqlite_master WHERE name = 'vec_lib'", &[]).map(|v| v.i()).unwrap_or(0) > 0;
    if has_vec {
        show("schema of vector objects", e.query("SELECT type, name FROM sqlite_master WHERE name LIKE '%vec%' OR name LIKE 'libsql%' ORDER BY name", &[]));
        show("read the vector table", e.query("SELECT count(*), sum(length(e)) FROM vec_lib", &[]));
        show("insert into the vector table (index maintenance)", e.query("INSERT INTO vec_lib VALUES (3, ?1) RETURNING rid", &[V::B(f32_blob(&[0.0, 0.0, 1.0, 0.0]))]));
        show("update the vector table", e.query("UPDATE vec_lib SET e = ?1 WHERE rid = 2 RETURNING rid", &[V::B(f32_blob(&[0.0, 0.0, 0.0, 1.0]))]));
        show("delete from the vector table", e.query("DELETE FROM vec_lib WHERE rid = 1 RETURNING rid", &[]));
        show("vector_top_k", e.query("SELECT group_concat(id) FROM vector_top_k('vec_lib_idx', vector32('[0,0,1,0]'), 3)", &[]));
        show("shadow rows vs table rows", e.query("SELECT (SELECT count(*) FROM vec_lib_idx_shadow), (SELECT count(*) FROM vec_lib)", &[]));
        show("DROP INDEX vec_lib_idx", e.batch("DROP INDEX vec_lib_idx").map(|_| vec![]));
        show("after drop: objects", e.query("SELECT group_concat(name) FROM sqlite_master WHERE name LIKE '%vec%' OR name LIKE 'libsql%'", &[]));
    }
    show("final integrity_check", e.query("PRAGMA integrity_check", &[]));
}

/// Encryption at rest with SQLite3MultipleCiphers (build with `--features libsql-mc`).
fn encryption(dir: &str) {
    println!("## encryption ({})", engine_version());
    std::fs::create_dir_all(dir).unwrap();
    let raw_open = |p: &str| -> R<Db> { sq::Connection::open(p).map(|c| Db { conn: c }).map_err(|e| e.to_string()) };
    show("sqlite3mc_version()", raw_open(":memory:").unwrap().query("SELECT sqlite3mc_version()", &[]));
    for cipher in ["aes256cbc", "chacha20", "sqlcipher", "aes128cbc", "ascon128", "aegis"] {
        let p = format!("{dir}/enc_{cipher}.db");
        remove_db(&p);
        let e = raw_open(&p).unwrap();
        let set = e.query(&format!("PRAGMA cipher = '{cipher}'"), &[]).and_then(|_| e.query("PRAGMA key = 'correct horse'", &[]));
        if let Err(err) = set {
            println!("- {cipher}: key setup ERROR {err}");
            continue;
        }
        let w = e.batch("PRAGMA journal_mode=WAL; CREATE TABLE t(x TEXT); CREATE VIRTUAL TABLE f USING fts5(x); INSERT INTO t VALUES ('zzsecretzz'); INSERT INTO f VALUES ('zzsecretzz');");
        let wal_plain = std::fs::read(format!("{p}-wal")).map(|b| b.windows(10).any(|x| x == b"zzsecretzz")).unwrap_or(false);
        let _ = e.query("PRAGMA wal_checkpoint(TRUNCATE)", &[]);
        drop(e);
        let db_plain = std::fs::read(&p).map(|b| b.windows(10).any(|x| x == b"zzsecretzz")).unwrap_or(true);
        let nokey = raw_open(&p).and_then(|e| e.query("SELECT count(*) FROM t", &[]));
        let wrong = raw_open(&p).and_then(|e| { e.query(&format!("PRAGMA cipher = '{cipher}'"), &[])?; e.query("PRAGMA key = 'wrong'", &[])?; e.query("SELECT count(*) FROM t", &[]) });
        let right = raw_open(&p).and_then(|e| { e.query(&format!("PRAGMA cipher = '{cipher}'"), &[])?; e.query("PRAGMA key = 'correct horse'", &[])?; e.query("SELECT (SELECT count(*) FROM t), (SELECT count(*) FROM f WHERE f MATCH 'zzsecretzz')", &[]) });
        let rekey = raw_open(&p).and_then(|e| { e.query(&format!("PRAGMA cipher = '{cipher}'"), &[])?; e.query("PRAGMA key = 'correct horse'", &[])?; e.query("PRAGMA rekey = 'new key'", &[])?; Ok::<(), String>(()) })
            .and_then(|_| raw_open(&p)).and_then(|e| { e.query(&format!("PRAGMA cipher = '{cipher}'"), &[])?; e.query("PRAGMA key = 'new key'", &[])?; e.query("SELECT count(*) FROM t", &[]) });
        let cli = std::process::Command::new("sqlite3").arg(&p).arg("SELECT count(*) FROM t").output().map(|o| format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)).trim().to_string()).unwrap_or_else(|e| e.to_string());
        println!("- {cipher}: write {:?}; plaintext in WAL before checkpoint: {wal_plain}; plaintext in db file: {db_plain}; open without key: {}; wrong key: {}; right key: {}; rekey then reopen: {}; sqlite3 CLI: {cli}",
            w.err(), fmt_r(nokey), fmt_r(wrong), fmt_r(right), fmt_r(rekey));
    }
}

fn fmt_r(r: R<Rows>) -> String {
    match r { Ok(rows) => format!("ok {}", fmt_rows(&rows)), Err(e) => format!("ERROR {}", e.replace('\n', " ")) }
}

fn main() {
    let v: Vec<String> = std::env::args().collect();
    let what = v.get(1).cloned().unwrap_or_default();
    let dir = v.get(2).cloned().unwrap_or_else(|| "data/probe".into());
    match what.as_str() {
        "version" => println!("{}", engine_version()),
        "ddl" => ddl(&dir),
        "features" => features(&dir),
        "vector" => vector(&dir),
        "interop-make" => interop_make(&dir),
        "interop-check" => interop_check(&dir),
        "encryption" => encryption(&dir),
        x => panic!("unknown probe {x}"),
    }
}
