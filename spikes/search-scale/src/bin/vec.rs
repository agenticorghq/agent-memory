//! Vector path at scale on real embeddings (storage §10.3, H17): recall@50 of the resident
//! binary-code index against exact cosine, k' sweep, alternatives, and single-thread latency
//! (scan in the core + primary-key rerank in SQLite).
//!
//! vec --corpus data/wiki/c1m.f32 --queries data/wiki/queries.f32 [--queries2 data/nq/queries.f32]
//!     --db data/wiki/vec_1m.db --tag wiki_1m --phases build,recall,latency,hnsw [--xmean data/nq/corpus.f32]

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use rayon::prelude::*;
use search_scale_spike::*;
use serde_json::{Value, json};

const KS: [usize; 6] = [100, 200, 400, 800, 1600, 3200];
const K: usize = 50;

struct Args {
    corpus: String,
    queries: String,
    queries2: Option<String>,
    db: String,
    tag: String,
    phases: Vec<String>,
    xmean: Option<String>,
    nq: usize,
    hnsw_m: usize,
    hnsw_efc: usize,
    /// Latency-only runs: the corpus repeated `tile` times (scan and PK-rerank costs do not depend
    /// on the vector values); no ground truth, no recall.
    tile: usize,
    nlat: usize,
}

fn args() -> Args {
    let a: Vec<String> = std::env::args().collect();
    let get = |k: &str| a.iter().position(|x| x == k).map(|i| a[i + 1].clone());
    Args {
        corpus: get("--corpus").expect("--corpus"),
        queries: get("--queries").expect("--queries"),
        queries2: get("--queries2"),
        db: get("--db").expect("--db"),
        tag: get("--tag").expect("--tag"),
        phases: get("--phases").unwrap_or("build,recall,latency".into()).split(',').map(String::from).collect(),
        xmean: get("--xmean"),
        nq: get("--nq").map_or(1000, |x| x.parse().unwrap()),
        hnsw_m: get("--hnsw-m").map_or(16, |x| x.parse().unwrap()),
        hnsw_efc: get("--hnsw-efc").map_or(200, |x| x.parse().unwrap()),
        tile: get("--tile").map_or(1, |x| x.parse().unwrap()),
        nlat: get("--nlat").map_or(1000, |x| x.parse().unwrap()),
    }
}

/// Exact top-100 per query, blocked (16 queries per corpus pass), cached next to the corpus.
fn ground_truth(corpus: &[f32], queries: &[f32], path: &str) -> Vec<Vec<u32>> {
    let nq = queries.len() / DIMS;
    if let Ok(b) = std::fs::read(path) {
        if b.len() == nq * 100 * 4 {
            let v: Vec<u32> = b.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
            return v.chunks(100).map(|c| c.to_vec()).collect();
        }
    }
    let t = Instant::now();
    let gt: Vec<Vec<u32>> = (0..nq).into_par_iter().map(|q| exact_topk(corpus, row(queries, q), 100)).collect();
    eprintln!("[gt] {nq} queries in {:.1} s", t.elapsed().as_secs_f64());
    let b: Vec<u8> = gt.iter().flatten().flat_map(|x| x.to_le_bytes()).collect();
    std::fs::write(path, b).unwrap();
    gt
}

struct Index {
    sp: Space,
    sign: Vec<u64>,
    cent: Vec<u64>,
    xcent: Option<Vec<u64>>,
    xmean: Option<Vec<f32>>,
    two: Vec<u8>,
    i8s: Vec<i8>,
    build: BTreeMap<String, f64>,
}

fn build_index(corpus: &[f32], xmean: Option<&str>) -> Index {
    let mut build = BTreeMap::new();
    let (sp, t) = time(|| Space::fit(corpus, 100_000));
    build.insert("fit_space_ms".into(), t.as_secs_f64() * 1e3);
    let (sign, t) = time(|| codes1(corpus, None));
    build.insert("codes_sign_ms".into(), t.as_secs_f64() * 1e3);
    let (cent, t) = time(|| codes1(corpus, Some(&sp.mean)));
    build.insert("codes_centred_ms".into(), t.as_secs_f64() * 1e3);
    let (two, t) = time(|| codes2(corpus, &sp));
    build.insert("codes_2bit_ms".into(), t.as_secs_f64() * 1e3);
    let (i8s, t) = time(|| codes8(corpus, &sp));
    build.insert("codes_int8_ms".into(), t.as_secs_f64() * 1e3);
    let xm = xmean.map(|p| {
        let other = load_f32(p);
        Space::fit(&other, 100_000).mean
    });
    let xcent = xm.as_ref().map(|m| codes1(corpus, Some(m)));
    Index { sp, sign, cent, xcent, xmean: xm, two, i8s, build }
}

/// Recall@50 (and @10) of every variant for one query set, queries in parallel.
fn recall_phase(corpus: &[f32], queries: &[f32], gt: &[Vec<u32>], ix: &Index) -> Value {
    let nq = queries.len() / DIMS;
    let per_q: Vec<BTreeMap<String, (f64, f64)>> = (0..nq).into_par_iter().map(|qi| {
        let q = row(queries, qi);
        let truth = &gt[qi];
        let mut r = BTreeMap::new();
        let mut put = |name: String, top: Vec<u32>| {
            r.insert(name, (recall_at(&top, truth, K), recall_at(&top, truth, 10)));
        };
        let mut d16 = Vec::new();
        let mut buf = Vec::new();
        let mut sc = Vec::new();
        // 1-bit sign codes (the design), centred, centred with another corpus' mean
        let mut variants: Vec<(&str, &Vec<u64>, Option<&[f32]>)> = vec![("sign", &ix.sign, None), ("centred", &ix.cent, Some(&ix.sp.mean))];
        if let (Some(c), Some(m)) = (&ix.xcent, &ix.xmean) {
            variants.push(("centred_xmean", c, Some(m)));
        }
        let mut cent_d = Vec::new();
        for (name, codes, mean) in variants {
            let qc = code1(q, mean);
            hamming_all(codes, &qc, &mut d16, true);
            for &k in &KS {
                let c = select_k_u16(&d16, k, None);
                put(format!("{name}/k{k}"), rerank_mem(corpus, q, &c, K));
            }
            if name == "centred" {
                cent_d = d16.clone();
            }
        }
        // asymmetric distance on the centred 1-bit codes, full scan
        let lut = lut1(q, &ix.sp);
        adc1_all(&ix.cent, &lut, &mut sc);
        for &k in &KS {
            let c = select_k_f32(&sc, k, &mut buf);
            put(format!("adc1/k{k}"), rerank_mem(corpus, q, &c, K));
        }
        // 2-bit codes, asymmetric, full scan
        let lut = lut2(q, &ix.sp);
        adc2_all(&ix.two, &lut, &mut sc);
        for &k in &KS {
            let c = select_k_f32(&sc, k, &mut buf);
            put(format!("2bit/k{k}"), rerank_mem(corpus, q, &c, K));
        }
        // int8, full scan (upper reference for the int8 second stage)
        let qs = q8(q, &ix.sp);
        sc.clear();
        sc.extend(ix.i8s.chunks_exact(DIMS).map(|x| dot8(&qs, x)));
        for &k in &[50usize, 100, 200, 400] {
            let c = select_k_f32(&sc, k, &mut buf);
            put(format!("int8full/k{k}"), rerank_mem(corpus, q, &c, K));
        }
        // two stages: centred Hamming top K1, then ADC, 2-bit ADC or int8 to k', then the exact rerank
        let lut = lut1(q, &ix.sp);
        let lut2v = lut2(q, &ix.sp);
        for &k1 in &[1000usize, 2000, 4000, 8000] {
            let c1 = &select_k_u16(&cent_d, k1, None);
            for &k in &[100usize, 200, 400] {
                let c = rerank_by(c1, k, |i| adc1_one(&ix.cent[i as usize * WORDS..(i as usize + 1) * WORDS], &lut));
                put(format!("cent{k1}+adc1/k{k}"), rerank_mem(corpus, q, &c, K));
                let c = rerank_by(c1, k, |i| dot8(&qs, &ix.i8s[i as usize * DIMS..(i as usize + 1) * DIMS]));
                put(format!("cent{k1}+int8/k{k}"), rerank_mem(corpus, q, &c, K));
                let c = rerank_by(c1, k, |i| adc2_one(&ix.two[i as usize * DIMS / 4..(i as usize + 1) * DIMS / 4], &lut2v));
                put(format!("cent{k1}+2bit/k{k}"), rerank_mem(corpus, q, &c, K));
            }
        }
        r
    }).collect();
    let mut out = BTreeMap::new();
    for name in per_q[0].keys() {
        let v: Vec<(f64, f64)> = per_q.iter().map(|m| m[name]).collect();
        let r50 = v.iter().map(|x| x.0).sum::<f64>() / v.len() as f64;
        let r10 = v.iter().map(|x| x.1).sum::<f64>() / v.len() as f64;
        let mut s: Vec<f64> = v.iter().map(|x| x.0).collect();
        s.sort_by(f64::total_cmp);
        out.insert(name.clone(), json!({"recall50": (r50 * 1e4).round() / 1e4, "recall10": (r10 * 1e4).round() / 1e4, "recall50_p5": s[s.len() / 20], "min": s[0]}));
    }
    json!(out)
}

fn timed<F: FnMut(usize) -> Vec<Duration>>(nq: usize, warm: usize, mut f: F) -> Vec<Vec<Duration>> {
    for i in 0..warm {
        f(i % nq);
    }
    let mut parts: Vec<Vec<Duration>> = Vec::new();
    for i in 0..nq {
        let d = f(i);
        if parts.is_empty() {
            parts = vec![Vec::with_capacity(nq); d.len()];
        }
        for (p, x) in parts.iter_mut().zip(d) {
            p.push(x);
        }
    }
    parts
}

fn latency_phase(a: &Args, corpus: &[f32], queries: &[f32], ix: &Index, res: &mut BTreeMap<String, Value>) {
    let c = open(&a.db, 32 * 1024);
    let nq = (queries.len() / DIMS).min(a.nlat);
    let n = corpus.len() / DIMS;
    let elig = vec![1u8; n];
    let mut d16 = Vec::with_capacity(n);
    let mut sc = Vec::with_capacity(n);
    let mut buf = Vec::with_capacity(n);
    let mut lat = BTreeMap::new();
    let mut put = |name: &str, parts: Vec<Vec<Duration>>, labels: &[&str], load: f64| {
        let mut o = serde_json::Map::new();
        for (l, p) in labels.iter().zip(&parts) {
            o.insert(l.to_string(), Stats::of(p).json());
        }
        o.insert("load1".into(), json!(load));
        eprintln!("[lat] {name}: {}", labels.iter().zip(&parts).map(|(l, p)| format!("{l} {}", Stats::of(p).ms())).collect::<Vec<_>>().join("; "));
        lat.insert(name.to_string(), Value::Object(o));
    };
    // Rerank alone (SQL PK fetch of k' f32 vectors + exact score), candidates from the sign scan.
    for &k in &KS {
        let load = wait_for_quiet(1.5, &format!("sign scan + PK rerank k'={k}"));
        let parts = timed(nq, 100, |i| {
            let q = row(queries, i);
            let t0 = Instant::now();
            let qc = code1(q, None);
            hamming_all(&ix.sign, &qc, &mut d16, true);
            let t1 = Instant::now();
            let cands = select_k_u16(&d16, k, Some(&elig));
            let t2 = Instant::now();
            let rids: Vec<i64> = cands.iter().map(|&x| x as i64 + 1).collect();
            let top = rerank_sql(&c, q, &rids, K);
            let t3 = Instant::now();
            assert_eq!(top.len(), K);
            vec![t3 - t0, t1 - t0, t2 - t1, t3 - t2]
        });
        put(&format!("sign_popcnt/k{k}"), parts, &["total", "scan", "select", "pk_rerank"], load);
    }
    // The S-3 shape: software popcount (no POPCNT on the default x86-64 target), k' = 400.
    let load = wait_for_quiet(1.5, "sign scan without POPCNT");
    let parts = timed(nq, 50, |i| {
        let q = row(queries, i);
        let t0 = Instant::now();
        hamming_all(&ix.sign, &code1(q, None), &mut d16, false);
        let t1 = Instant::now();
        let _ = select_k_u16(&d16, 400, Some(&elig));
        vec![Instant::now() - t0, t1 - t0]
    });
    put("sign_nopopcnt_scan/k400", parts, &["scan_select", "scan"], load);
    // ADC on 1-bit centred codes, full scan, then PK rerank.
    for &k in &[100usize, 200, 400] {
        let load = wait_for_quiet(1.5, &format!("adc1 full scan k'={k}"));
        let parts = timed(nq, 50, |i| {
            let q = row(queries, i);
            let t0 = Instant::now();
            let lut = lut1(q, &ix.sp);
            adc1_all(&ix.cent, &lut, &mut sc);
            let t1 = Instant::now();
            let cands = select_k_f32(&sc, k, &mut buf);
            let rids: Vec<i64> = cands.iter().map(|&x| x as i64 + 1).collect();
            let t2 = Instant::now();
            let _ = rerank_sql(&c, q, &rids, K);
            vec![Instant::now() - t0, t1 - t0, t2 - t1, Instant::now() - t2]
        });
        put(&format!("adc1_full/k{k}"), parts, &["total", "scan", "select", "pk_rerank"], load);
    }
    // 2-bit ADC full scan.
    let load = wait_for_quiet(1.5, "2-bit full scan");
    let parts = timed(nq, 50, |i| {
        let q = row(queries, i);
        let t0 = Instant::now();
        let lut = lut2(q, &ix.sp);
        adc2_all(&ix.two, &lut, &mut sc);
        let t1 = Instant::now();
        let cands = select_k_f32(&sc, 400, &mut buf);
        let rids: Vec<i64> = cands.iter().map(|&x| x as i64 + 1).collect();
        let t2 = Instant::now();
        let _ = rerank_sql(&c, q, &rids, K);
        vec![Instant::now() - t0, t1 - t0, t2 - t1, Instant::now() - t2]
    });
    put("2bit_full/k400", parts, &["total", "scan", "select", "pk_rerank"], load);
    // Two stages: centred Hamming top K1 -> ADC (no extra memory) or int8 (+384 B) -> k' -> PK rerank.
    for &k1 in &[2000usize, 4000, 8000] {
        for &k in &[200usize, 400] {
            for stage in ["2bit", "int8"] {
                let load = wait_for_quiet(1.5, &format!("centred {k1} + {stage} k'={k}"));
                let parts = timed(nq, 50, |i| {
                    let q = row(queries, i);
                    let t0 = Instant::now();
                    hamming_all(&ix.cent, &code1(q, Some(&ix.sp.mean)), &mut d16, true);
                    let c1 = select_k_u16(&d16, k1, Some(&elig));
                    let t1 = Instant::now();
                    let cands = if stage == "2bit" {
                        let lut = lut2(q, &ix.sp);
                        rerank_by(&c1, k, |x| adc2_one(&ix.two[x as usize * DIMS / 4..(x as usize + 1) * DIMS / 4], &lut))
                    } else {
                        let qs = q8(q, &ix.sp);
                        rerank_by(&c1, k, |x| dot8(&qs, &ix.i8s[x as usize * DIMS..(x as usize + 1) * DIMS]))
                    };
                    let t2 = Instant::now();
                    let rids: Vec<i64> = cands.iter().map(|&x| x as i64 + 1).collect();
                    let _ = rerank_sql(&c, q, &rids, K);
                    vec![Instant::now() - t0, t1 - t0, t2 - t1, Instant::now() - t2]
                });
                put(&format!("cent{k1}+{stage}/k{k}"), parts, &["total", "scan_select", "stage2", "pk_rerank"], load);
            }
        }
    }
    res.insert("latency".into(), json!(lat));
}

/// H17 as recommended: centred codes (and the design's sign codes for reference), Hamming scan
/// with POPCNT, counting selection, PK rerank in SQLite; on the store's real vectors.
fn latency2_phase(a: &Args, corpus: &[f32], queries: &[f32], ix: &Index, res: &mut BTreeMap<String, Value>) {
    let c = open(&a.db, 32 * 1024);
    let nq = (queries.len() / DIMS).min(a.nlat);
    let n = corpus.len() / DIMS;
    let elig = vec![1u8; n];
    let mut d16 = Vec::with_capacity(n);
    let mut lat = BTreeMap::new();
    let configs: Vec<(&str, &Vec<u64>, Option<&[f32]>, usize)> = vec![
        ("sign", &ix.sign, None, 400),
        ("centred", &ix.cent, Some(&ix.sp.mean), 400),
        ("centred", &ix.cent, Some(&ix.sp.mean), 800),
        ("centred", &ix.cent, Some(&ix.sp.mean), 1600),
        ("centred", &ix.cent, Some(&ix.sp.mean), 3200),
    ];
    for (name, codes, mean, k) in configs {
        let load = wait_for_quiet(1.5, &format!("{name} k'={k} on real vectors"));
        let mut recall = 0.0;
        let parts = timed(nq, 100, |i| {
            let q = row(queries, i);
            let t0 = Instant::now();
            let qc = code1(q, mean);
            hamming_all(codes, &qc, &mut d16, true);
            let t1 = Instant::now();
            let cands = select_k_u16(&d16, k, Some(&elig));
            let t2 = Instant::now();
            let rids: Vec<i64> = cands.iter().map(|&x| x as i64 + 1).collect();
            let top = rerank_sql(&c, q, &rids, K);
            let t3 = Instant::now();
            assert_eq!(top.len(), K);
            recall += top.len() as f64; // keeps the result live
            vec![t3 - t0, t1 - t0, t2 - t1, t3 - t2]
        });
        let after = loadavg().0;
        let mut o = serde_json::Map::new();
        for (l, p) in ["total", "scan", "select", "pk_rerank"].iter().zip(&parts) {
            o.insert(l.to_string(), Stats::of(p).json());
        }
        o.insert("load_before".into(), json!(load));
        o.insert("load_after".into(), json!(after));
        eprintln!("[lat2] {name}/k{k}: total {} ; scan {} ; select {} ; pk_rerank {} (load {load:.2} -> {after:.2}; {recall})",
            Stats::of(&parts[0]).ms(), Stats::of(&parts[1]).ms(), Stats::of(&parts[2]).ms(), Stats::of(&parts[3]).ms());
        lat.insert(format!("{name}/k{k}"), Value::Object(o));
    }
    res.insert("latency_real".into(), json!(lat));
}

fn hnsw_phase(a: &Args, corpus: &[f32], queries: &[f32], gt: &[Vec<u32>], res: &mut BTreeMap<String, Value>) {
    use hnsw_rs::prelude::*;
    let n = corpus.len() / DIMS;
    let rows: Vec<Vec<f32>> = (0..n).map(|i| row(corpus, i).to_vec()).collect();
    let rss0 = rss_mib();
    let nb_layer = 16.min((n as f32).ln().trunc() as usize);
    let h = Hnsw::<f32, DistDot>::new(a.hnsw_m, n, nb_layer, a.hnsw_efc, DistDot {});
    let data: Vec<(&Vec<f32>, usize)> = rows.iter().enumerate().map(|(i, v)| (v, i)).collect();
    let t = Instant::now();
    h.parallel_insert(&data);
    let build_s = t.elapsed().as_secs_f64();
    let rss1 = rss_mib();
    eprintln!("[hnsw] M={} efc={} build {build_s:.1} s on {} threads, RSS +{:.0} MiB", a.hnsw_m, a.hnsw_efc, rayon::current_num_threads(), rss1 - rss0);
    let mut o = serde_json::Map::new();
    o.insert("m".into(), json!(a.hnsw_m));
    o.insert("ef_construction".into(), json!(a.hnsw_efc));
    o.insert("build_s".into(), json!(build_s));
    o.insert("threads".into(), json!(rayon::current_num_threads()));
    o.insert("rss_growth_mib".into(), json!(rss1 - rss0));
    let nq = (queries.len() / DIMS).min(a.nlat);
    for ef in [64usize, 128, 256, 512] {
        let rec: f64 = (0..nq).into_par_iter().map(|i| {
            let got: Vec<u32> = h.search(row(queries, i), K, ef).iter().map(|x| x.d_id as u32).collect();
            recall_at(&got, &gt[i], K)
        }).sum::<f64>() / nq as f64;
        let load = wait_for_quiet(1.5, &format!("hnsw ef={ef}"));
        let parts = timed(nq, 100, |i| {
            let t0 = Instant::now();
            let r = h.search(row(queries, i), K, ef);
            assert!(!r.is_empty());
            vec![t0.elapsed()]
        });
        let s = Stats::of(&parts[0]);
        eprintln!("[hnsw] ef={ef} recall@50 {rec:.3} latency {}", s.ms());
        o.insert(format!("ef{ef}"), json!({"recall50": rec, "latency": s.json(), "load1": load}));
    }
    res.insert("hnsw".into(), Value::Object(o));
}

fn main() {
    let a = args();
    let mut res: BTreeMap<String, Value> = BTreeMap::new();
    let out = format!("out/vec_{}.json", a.tag);
    if let Ok(s) = std::fs::read_to_string(&out) {
        if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&s) {
            res.extend(m);
        }
    }
    res.insert("machine".into(), machine());
    let mut corpus = load_f32(&a.corpus);
    if a.tile > 1 {
        let one = corpus.clone();
        for _ in 1..a.tile {
            corpus.extend_from_slice(&one);
        }
        res.insert("tiled_from".into(), json!({"corpus": a.corpus, "times": a.tile}));
    }
    let queries = load_f32(&a.queries);
    let n = corpus.len() / DIMS;
    res.insert("n".into(), json!(n));
    eprintln!("[vec] {} rows, {} queries, phases {:?}", n, queries.len() / DIMS, a.phases);
    let gt = if a.tile > 1 { vec![] } else { ground_truth(&corpus, &queries, &format!("{}.gt", a.db)) };
    let save = |res: &BTreeMap<String, Value>| std::fs::write(&out, serde_json::to_string_pretty(res).unwrap()).unwrap();

    if a.phases.iter().any(|p| p == "build") {
        let fresh = !std::path::Path::new(&a.db).exists();
        let mut c = open(&a.db, 32 * 1024);
        if fresh {
            let t = build_vectors(&mut c, &corpus);
            res.insert("sqlite_build_s".into(), json!(t.as_secs_f64()));
        }
        drop(c);
        res.insert("sqlite_file_mb".into(), json!(std::fs::metadata(&a.db).unwrap().len() as f64 / 1e6));
        // Resident index built on open: sequential read of memory_vectors.code (warm page cache).
        let c = open(&a.db, 2 * 1024);
        let rss0 = rss_mib();
        let ((codes, rids), t) = time(|| load_codes(&c));
        let rss1 = rss_mib();
        assert_eq!(rids.len(), n);
        res.insert("resident_index_load_ms".into(), json!(t.as_secs_f64() * 1e3));
        res.insert("resident_index_rss_mib".into(), json!(rss1 - rss0));
        eprintln!("[build] load {} codes from SQLite in {:.0} ms (+{:.1} MiB RSS)", rids.len(), t.as_secs_f64() * 1e3, rss1 - rss0);
        drop((codes, rids));
        save(&res);
    }
    let ix = build_index(&corpus, a.xmean.as_deref());
    res.insert("index_build_ms".into(), json!(ix.build));
    if a.phases.iter().any(|p| p == "recall") {
        let t = Instant::now();
        res.insert("recall".into(), recall_phase(&corpus, &queries[..a.nq.min(queries.len() / DIMS) * DIMS], &gt, &ix));
        if let Some(q2) = &a.queries2 {
            let q2v = load_f32(q2);
            let q2v = &q2v[..a.nq.min(q2v.len() / DIMS) * DIMS];
            let gt2 = ground_truth(&corpus, q2v, &format!("{}.gt2", a.db));
            res.insert("recall_q2".into(), recall_phase(&corpus, q2v, &gt2, &ix));
        }
        eprintln!("[recall] {:.1} s", t.elapsed().as_secs_f64());
        save(&res);
    }
    if a.phases.iter().any(|p| p == "latency") {
        latency_phase(&a, &corpus, &queries, &ix, &mut res);
        save(&res);
    }
    if a.phases.iter().any(|p| p == "latency2") {
        latency2_phase(&a, &corpus, &queries, &ix, &mut res);
        save(&res);
    }
    if a.phases.iter().any(|p| p == "hnsw") {
        hnsw_phase(&a, &corpus, &queries, &gt, &mut res);
        save(&res);
    }
    save(&res);
}
