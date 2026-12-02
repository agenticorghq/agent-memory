//! libSQL native vector index (`libsql_vector_idx`, DiskANN) against the design's core-resident binary
//! codes + primary-key rerank (AM-ADR-48), on the same vectors.
//!
//! Usage: vecidx --corpus <f32 file | synthetic> --queries <f32 file | synthetic> --n 100000
//!               [--nq 1000] [--variant none|f32|f32_1bit|f32_8|f8_1bit|f1bit] [--opts "'max_neighbors=32'"]
//!               [--dir data/vec] [--out out] [--tag x] [--phases build,query,insert] [--rebuild]
//!
//! build   table mv(rid INTEGER PRIMARY KEY, vec <type>(384), code BLOB), the index created on the
//!         empty table, then rows inserted 1,000 per transaction (synchronous = FULL), timed per
//!         10,000 rows: build time and the per-row insert cost as the index grows
//! query   recall@50 against exact cosine (ground truth by brute force in Rust) and latency for
//!         vector_top_k(k = 50), vector_top_k(k' = 100/200) + exact rerank by PK, and the core path
//!         (popcount top-400 + rerank by PK); RSS before and after
//! insert  one-row durable insert into the indexed table (one transaction, FULL) p50/p95; 64 rows per
//!         transaction with a savepoint each (the pipeline commit shape); disk size of the index
//! The SQLite build runs only the `none` variant (no vector index exists there).

use std::time::Instant;
use libsql_spike::*;

const K: usize = 50;

struct Args {
    corpus: String,
    queries: String,
    n: usize,
    nq: usize,
    variant: String,
    opts: String,
    dir: String,
    out: String,
    tag: String,
    phases: Vec<String>,
    rebuild: bool,
}

fn args() -> Args {
    let mut a = Args { corpus: "synthetic".into(), queries: "synthetic".into(), n: 100_000, nq: 1000, variant: "f32_1bit".into(), opts: String::new(),
        dir: "data/vec".into(), out: "out".into(), tag: String::new(), phases: vec!["build".into(), "query".into(), "insert".into()], rebuild: false };
    let v: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < v.len() {
        let nx = || v[i + 1].clone();
        match v[i].as_str() {
            "--corpus" => a.corpus = nx(),
            "--queries" => a.queries = nx(),
            "--n" => a.n = nx().replace('_', "").parse().unwrap(),
            "--nq" => a.nq = nx().parse().unwrap(),
            "--variant" => a.variant = nx(),
            "--opts" => a.opts = nx(),
            "--dir" => a.dir = nx(),
            "--out" => a.out = nx(),
            "--tag" => a.tag = nx(),
            "--phases" => a.phases = nx().split(',').map(|s| s.to_string()).collect(),
            "--rebuild" => { a.rebuild = true; i += 1; continue; }
            x => panic!("unknown arg {x}"),
        }
        i += 2;
    }
    a
}

/// (column type, index options) of a variant.
fn variant(a: &Args) -> (&'static str, String) {
    let (ty, base) = match a.variant.as_str() {
        "none" => ("F32_BLOB", ""),
        "f32" => ("F32_BLOB", "'metric=cosine'"),
        "f32_1bit" => ("F32_BLOB", "'metric=cosine', 'compress_neighbors=float1bit'"),
        "f32_8" => ("F32_BLOB", "'metric=cosine', 'compress_neighbors=float8'"),
        "f8_1bit" => ("F8_BLOB", "'metric=cosine', 'compress_neighbors=float1bit'"),
        "f1bit" => ("F1BIT_BLOB", "'metric=cosine'"),
        x => panic!("unknown variant {x}"),
    };
    let opts = if a.opts.is_empty() { base.to_string() } else { format!("{base}, {}", a.opts) };
    (ty, opts)
}

fn vec_sql(ty: &str) -> &'static str {
    match ty {
        "F8_BLOB" => "vector8(?2)",
        "F1BIT_BLOB" => "vector1bit(?2)",
        _ => "?2",
    }
}

fn load_vectors(a: &Args) -> (Vec<Vec<f32>>, Vec<Vec<f32>>, String) {
    // Corpus rows beyond n (up to 400 of them) are kept for the insert phase.
    let extra = 400;
    if a.corpus == "synthetic" {
        let g = Gen::new(20_000);
        let corpus: Vec<Vec<f32>> = (1..=(a.n + extra) as i64).map(|r| g.vector(r)).collect();
        let queries: Vec<Vec<f32>> = (0..a.nq as i64).map(|q| g.query_vector(q)).collect();
        return (corpus, queries, "SYNTHETIC: S-3 generator, 512 Gaussian centroids, unit norm".into());
    }
    let corpus = read_f32_file(&a.corpus, DIMS, a.n + extra);
    let queries = read_f32_file(&a.queries, DIMS, a.nq);
    assert!(corpus.len() >= a.n, "corpus has {} rows < n {}", corpus.len(), a.n);
    (corpus, queries, format!("real: {} ({} rows used) / queries {} ({} used)", a.corpus, a.n, a.queries, a.nq))
}

fn pragmas(e: &Db) {
    for p in ["PRAGMA journal_mode = WAL", "PRAGMA synchronous = FULL", "PRAGMA cache_size = -32768", "PRAGMA temp_store = MEMORY", "PRAGMA mmap_size = 67108864", "PRAGMA journal_size_limit = 67108864"] {
        let _ = e.query(p, &[]);
    }
}

fn main() {
    let a = args();
    std::fs::create_dir_all(&a.dir).unwrap();
    std::fs::create_dir_all(&a.out).unwrap();
    let (ty, opts) = variant(&a);
    let indexed = a.variant != "none";
    if indexed && ENGINE != "libsql" {
        panic!("vector index variants need the libsql build");
    }
    let path = format!("{}/vec_{}_{}_{}.db", a.dir, ENGINE, a.variant, a.n);
    let tag = if a.tag.is_empty() { String::new() } else { format!("_{}", a.tag) };
    let jpath = format!("{}/vec_{}_{}_{}{}.json", a.out, ENGINE, a.variant, a.n, tag);
    let mut res: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(&jpath).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let log = |res: &mut serde_json::Map<String, serde_json::Value>, k: &str, v: serde_json::Value| {
        println!("{k}: {v}");
        res.insert(k.to_string(), v);
    };
    log(&mut res, "engine", serde_json::json!(engine_version()));
    log(&mut res, "variant", serde_json::json!({"name": a.variant, "column": format!("{ty}(384)"), "index": if indexed { format!("libsql_vector_idx(vec, {opts})") } else { "none".to_string() }}));
    let t = Instant::now();
    let (corpus, queries, source) = load_vectors(&a);
    log(&mut res, "vectors", serde_json::json!(source));
    println!("[vec] loaded {} corpus + {} query vectors in {:.1} s", corpus.len(), queries.len(), t.elapsed().as_secs_f64());

    if a.phases.iter().any(|p| p == "build") && (a.rebuild || !std::path::Path::new(&path).exists()) {
        remove_db(&path);
        let l = wait_for_quiet(1.5, "vec_build");
        let e = Db::open(&path).unwrap();
        pragmas(&e);
        e.batch(&format!("CREATE TABLE mv (rid INTEGER PRIMARY KEY, vec {ty}(384), code BLOB NOT NULL)")).unwrap();
        if indexed {
            e.batch(&format!("CREATE INDEX mv_idx ON mv(libsql_vector_idx(vec, {opts}))")).unwrap();
        }
        let ins = format!("INSERT INTO mv (rid, vec, code) VALUES (?1, {}, ?3)", vec_sql(ty));
        let t = Instant::now();
        let mut curve = vec![];
        let mut tl = Instant::now();
        let step = if a.n >= 500_000 { 50_000 } else { 10_000 };
        for (i, v) in corpus.iter().take(a.n).enumerate() {
            if i % 1000 == 0 {
                e.batch("BEGIN").unwrap();
            }
            e.exec(&ins, &[V::I(i as i64 + 1), V::B(f32_blob(v)), V::B(bit_code(v))]).unwrap();
            if i % 1000 == 999 || i + 1 == a.n {
                e.batch("COMMIT").unwrap();
            }
            if (i + 1) % step == 0 {
                let ms_per_row = tl.elapsed().as_secs_f64() * 1e3 / step as f64;
                println!("[build] {} rows, {:.0} s, last {step}: {:.3} ms/row, load {:.2}", i + 1, t.elapsed().as_secs_f64(), ms_per_row, loadavg().0);
                curve.push(serde_json::json!([i + 1, ms_per_row, loadavg().0]));
                tl = Instant::now();
            }
        }
        let build_s = t.elapsed().as_secs_f64();
        let wal = file_size(&format!("{path}-wal"));
        let (_, ck) = time(|| e.query("PRAGMA wal_checkpoint(TRUNCATE)", &[]));
        let sizes = e.query("SELECT name, sum(pgsize) FROM dbstat GROUP BY name ORDER BY 2 DESC", &[]).unwrap_or_default();
        log(&mut res, "build", serde_json::json!({
            "rows": a.n, "load1_before": l, "seconds": build_s, "rows_per_s": a.n as f64 / build_s,
            "ms_per_row_curve(rows, ms/row over last step, load1)": curve,
            "wal_bytes_before_checkpoint": wal, "checkpoint_ms": ck.as_secs_f64() * 1e3,
            "db_bytes": file_size(&path),
            "bytes_by_object": sizes.iter().map(|r| format!("{}: {}", r[0].t(), r[1].i())).collect::<Vec<_>>(),
            "rss_kib_after_build": rss_kib(),
        }));
    }

    if a.phases.iter().any(|p| p == "query") {
        let t = Instant::now();
        let gt_path = format!("{}/gt_{}_{}_{}.u32", a.dir, short(&a.corpus), a.n, a.nq);
        let gt = ground_truth(&corpus[..a.n], &queries, K, &gt_path);
        println!("[query] ground truth (exact cosine top-{K}) for {} queries in {:.1} s", queries.len(), t.elapsed().as_secs_f64());
        let truth: Vec<Vec<i64>> = gt.iter().map(|r| r.iter().map(|&x| x as i64 + 1).collect()).collect();
        let rss0 = rss_kib();
        let e = Db::open(&path).unwrap();
        pragmas(&e);
        let mut q = serde_json::Map::new();
        if indexed {
            for kq in [K, 100, 200] {
                let l = wait_for_quiet(1.5, "vec_topk");
                // The query vector must have the column's type (F8 / F1BIT columns need a converted query).
                let qexpr = match ty { "F8_BLOB" => "vector8(?1)", "F1BIT_BLOB" => "vector1bit(?1)", _ => "?1" };
                let sql = format!("SELECT id FROM vector_top_k('mv_idx', {qexpr}, {kq})");
                let mut times = vec![];
                let mut rec = vec![];
                for (i, qv) in queries.iter().enumerate() {
                    let qb = V::B(f32_blob(qv));
                    let t = Instant::now();
                    let ids: Vec<i64> = e.query(&sql, &[qb]).unwrap().iter().map(|r| r[0].i()).collect();
                    let top = if kq == K { ids } else if ty == "F32_BLOB" { rerank(&e, &ids, qv) } else { rerank_mem(&corpus, &ids, qv) };
                    times.push(t.elapsed());
                    rec.push(recall(&top, &truth[i]));
                }
                let s = stats(&mut times);
                let r = rec.iter().sum::<f64>() / rec.len() as f64;
                let label = if kq == K { "vector_top_k(50)".to_string() } else { format!("vector_top_k({kq}) + exact rerank by PK") };
                println!("[query] {label}: recall@50 {r:.4}; {}", s.ms());
                q.insert(label, serde_json::json!({"recall_at_50": r, "recall_p05": pct(&rec, 0.05), "latency": s.json(), "load1_before": l}));
            }
            q.insert("rss_kib_after_index_queries".into(), serde_json::json!(rss_kib() - rss0));
        }
        // The design's path on the same vectors: resident codes, popcount top-k', rerank by PK
        // (only meaningful when the table holds f32 vectors).
        if ty != "F32_BLOB" {
            q.insert("rss_kib_process_end".into(), serde_json::json!(rss_kib()));
            log(&mut res, "query", serde_json::Value::Object(q));
            std::fs::write(&jpath, serde_json::to_string_pretty(&res).unwrap()).unwrap();
            return;
        }
        let ((rids, codes), load_t) = time(|| {
            let rows = e.query("SELECT rid, code FROM mv", &[]).unwrap();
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
        q.insert("core_codes_load_ms".into(), serde_json::json!(load_t.as_secs_f64() * 1e3));
        q.insert("core_codes_bytes".into(), serde_json::json!(codes.len() * 8 + rids.len() * 8));
        for kp in [400usize, 800, 1600] {
            let l = wait_for_quiet(1.5, "vec_core");
            let mut times = vec![];
            let mut scan = vec![];
            let mut rec = vec![];
            for (i, qv) in queries.iter().enumerate() {
                let t = Instant::now();
                let top = hamming_topk(&codes, 6, &code_words(qv), kp);
                scan.push(t.elapsed());
                let cands: Vec<i64> = top.iter().map(|&k| rids[k as usize]).collect();
                let best = rerank(&e, &cands, qv);
                times.push(t.elapsed());
                rec.push(recall(&best, &truth[i]));
            }
            let s = stats(&mut times);
            let ss = stats(&mut scan);
            let r = rec.iter().sum::<f64>() / rec.len() as f64;
            let label = format!("core codes popcount top-{kp} + exact rerank by PK");
            println!("[query] {label}: recall@50 {r:.4}; {} (scan alone {})", s.ms(), ss.ms());
            q.insert(label, serde_json::json!({"recall_at_50": r, "recall_p05": pct(&rec, 0.05), "latency": s.json(), "scan_only": ss.json(), "load1_before": l}));
        }
        q.insert("rss_kib_process_end".into(), serde_json::json!(rss_kib()));
        log(&mut res, "query", serde_json::Value::Object(q));
    }

    if a.phases.iter().any(|p| p == "insert") {
        let e = Db::open(&path).unwrap();
        pragmas(&e);
        let ins = format!("INSERT INTO mv (rid, vec, code) VALUES (?1, {}, ?3)", vec_sql(ty));
        let base = e.one("SELECT max(rid) FROM mv", &[]).unwrap().i();
        // Rows inserted with the index present: corpus rows beyond n, else the (real) query vectors.
        let mut extra: Vec<&Vec<f32>> = corpus.iter().skip(a.n).collect();
        if extra.is_empty() {
            extra = queries.iter().collect();
        }
        let mut next = 0usize;
        let mut pick = || { let v = extra[next % extra.len()].clone(); next += 1; v };
        let l = wait_for_quiet(1.5, "vec_insert");
        let mut times = vec![];
        let mut rid = base + 1;
        for i in 0..320 {
            let v = pick();
            let t = Instant::now();
            e.batch("BEGIN IMMEDIATE").unwrap();
            e.exec(&ins, &[V::I(rid), V::B(f32_blob(&v)), V::B(bit_code(&v))]).unwrap();
            e.batch("COMMIT").unwrap();
            if i >= 20 {
                times.push(t.elapsed());
            }
            rid += 1;
        }
        let s1 = stats(&mut times);
        println!("[insert] one vector row per durable transaction (FULL): {}", s1.ms());
        // Pipeline commit shape: 64 rows per transaction, a savepoint per row.
        let mut per_op = vec![];
        let t = Instant::now();
        for _ in 0..10 {
            e.batch("BEGIN IMMEDIATE").unwrap();
            for _ in 0..64 {
                let v = pick();
                let t1 = Instant::now();
                e.batch("SAVEPOINT op").unwrap();
                e.exec(&ins, &[V::I(rid), V::B(f32_blob(&v)), V::B(bit_code(&v))]).unwrap();
                e.batch("RELEASE op").unwrap();
                per_op.push(t1.elapsed());
                rid += 1;
            }
            e.batch("COMMIT").unwrap();
        }
        let gc = 640.0 / t.elapsed().as_secs_f64();
        let so = stats(&mut per_op);
        println!("[insert] 64 rows per transaction with a savepoint each: {gc:.0} rows/s; per row {}", so.ms());
        // Delete cost (retire/evict path) with the index present.
        let mut dt = vec![];
        for r in (base + 1)..(base + 101) {
            let t = Instant::now();
            e.batch("BEGIN IMMEDIATE").unwrap();
            e.exec("DELETE FROM mv WHERE rid = ?1", &[V::I(r)]).unwrap();
            e.batch("COMMIT").unwrap();
            dt.push(t.elapsed());
        }
        let sd = stats(&mut dt);
        println!("[insert] one-row durable DELETE: {}", sd.ms());
        let _ = e.query("PRAGMA wal_checkpoint(TRUNCATE)", &[]);
        let sizes = e.query("SELECT name, sum(pgsize) FROM dbstat GROUP BY name ORDER BY 2 DESC", &[]).unwrap_or_default();
        let ic = if a.n <= 200_000 { e.one("PRAGMA integrity_check", &[]).map(|v| v.t()).unwrap_or_else(|x| x) } else { "skipped (size)".into() };
        log(&mut res, "insert", serde_json::json!({
            "load1_before": l, "single_row_txn_full": s1.json(), "group64_rows_per_s": gc, "group64_per_row": so.json(),
            "delete_single_row_txn_full": sd.json(), "db_bytes": file_size(&path),
            "bytes_by_object": sizes.iter().map(|r| format!("{}: {}", r[0].t(), r[1].i())).collect::<Vec<_>>(),
            "integrity_check": ic,
        }));
    }
    std::fs::write(&jpath, serde_json::to_string_pretty(&res).unwrap()).unwrap();
}

fn short(p: &str) -> String {
    p.rsplit('/').next().unwrap_or(p).replace(".f32", "")
}

fn pct(v: &[f64], p: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    s[((s.len() as f64 - 1.0) * p).round() as usize]
}

/// Exact rerank from the f32 vectors held in memory (for tables whose column is not f32).
fn rerank_mem(corpus: &[Vec<f32>], rids: &[i64], q: &[f32]) -> Vec<i64> {
    let mut d: Vec<(f32, i64)> = rids.iter().map(|&r| (-dot(&corpus[(r - 1) as usize], q), r)).collect();
    d.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    d.into_iter().take(K).map(|x| x.1).collect()
}

/// Exact rerank by the primary key: fetch the f32 blobs (the canonical copy), cosine in the core.
fn rerank(e: &Db, rids: &[i64], q: &[f32]) -> Vec<i64> {
    if rids.is_empty() {
        return vec![];
    }
    let list = rids.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
    let rows = e.query(&format!("SELECT rid, vector_extract_f32(vec) FROM mv WHERE rid IN ({list})").replace("vector_extract_f32(vec)", "vec"), &[]).unwrap();
    let mut d: Vec<(f32, i64)> = rows.iter().map(|r| match &r[1] { V::B(b) if b.len() >= DIMS * 4 => (-dot(&blob_f32(&b[..DIMS * 4]), q), r[0].i()), _ => (0.0, r[0].i()) }).collect();
    d.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    d.into_iter().take(K).map(|x| x.1).collect()
}
