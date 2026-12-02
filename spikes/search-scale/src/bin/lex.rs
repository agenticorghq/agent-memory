//! Lexical H16 at scale (storage §10.3): FTS5 as designed, the frequent-term windowed shape against
//! the unwindowed shape. Latency on the scale set (100k / 1M), NDCG@10 / Recall@10 on the quality
//! set (BEIR NQ subset), and the hybrid (lexical + vector, RRF) sanity check.
//!
//! lex --set wiki --corpus data/wiki/corpus.jsonl --db data/wiki/lex_1m.db --tag wiki_1m --phases build,latency
//! lex --set nq --corpus data/nq/corpus.jsonl --db data/nq/lex.db --tag nq --phases build,quality
//!     --qrels data/nq/qrels.tsv --vectors data/nq/corpus.f32 --qvectors data/nq/queries.f32

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use rayon::prelude::*;
use rusqlite::Connection;
use search_scale_spike::*;
use serde_json::{Value, json};

struct Args {
    set: String,
    corpus: String,
    db: String,
    tag: String,
    phases: Vec<String>,
    queries: String,
    qrels: Option<String>,
    vectors: Option<String>,
    qvectors: Option<String>,
    nmax: usize,
    sets: Vec<String>,
}

fn args() -> Args {
    let a: Vec<String> = std::env::args().collect();
    let get = |k: &str| a.iter().position(|x| x == k).map(|i| a[i + 1].clone());
    Args {
        set: get("--set").expect("--set"),
        corpus: get("--corpus").expect("--corpus"),
        db: get("--db").expect("--db"),
        tag: get("--tag").expect("--tag"),
        phases: get("--phases").unwrap_or("build,latency".into()).split(',').map(String::from).collect(),
        queries: get("--queries").unwrap_or("data/nq/queries.jsonl".into()),
        qrels: get("--qrels"),
        vectors: get("--vectors"),
        qvectors: get("--qvectors"),
        nmax: get("--nmax").map_or(500, |x| x.parse().unwrap()),
        sets: get("--sets").unwrap_or("mixed,rare_only,frequent_only_derived".into()).split(',').map(String::from).collect(),
    }
}

fn build(a: &Args, res: &mut BTreeMap<String, Value>) {
    if std::path::Path::new(&a.db).exists() {
        return;
    }
    let docs = read_jsonl(&a.corpus);
    let rows: Vec<(i64, String, String)> = docs.iter().enumerate().map(|(i, d)| {
        // rid = load order (= time order); the NQ subset is already shuffled
        let text = d["text"].as_str().unwrap().to_string();
        let extra = d.get("title").and_then(|t| t.as_str()).unwrap_or("").to_string();
        (i as i64 + 1, text, extra)
    }).collect();
    let mut c = open(&a.db, 64 * 1024);
    let t = build_lexical(&mut c, &rows);
    drop(c);
    eprintln!("[build] {} rows in {:.1} s", rows.len(), t.as_secs_f64());
    res.insert("build_s".into(), json!(t.as_secs_f64()));
    res.insert("rows".into(), json!(rows.len()));
    res.insert("db_mb".into(), json!(std::fs::metadata(&a.db).unwrap().len() as f64 / 1e6));
}

fn nq_queries(path: &str) -> Vec<(String, String)> {
    read_jsonl(path).iter().map(|q| (q["qid"].as_str().unwrap().to_string(), q["text"].as_str().unwrap().to_string())).collect()
}

fn prepare(a: &Args, c: &Connection, frac: f64, window: i64) -> (Lex, Duration, Vec<(String, Vec<String>)>) {
    let (mut lex, t) = Lex::new(c, frac, window);
    let qs: Vec<(String, Vec<String>)> = nq_queries(&a.queries).into_iter().map(|(id, q)| (id, tokens(&q))).collect();
    let all: Vec<String> = qs.iter().flat_map(|q| q.1.clone()).collect::<HashSet<_>>().into_iter().collect();
    lex.learn_stems(c, &all);
    let tdf = lex.learn_df(c, &all);
    eprintln!("[lex] df cache for {} query terms filled in {:.0} ms", lex.df.len(), tdf.as_secs_f64() * 1e3);
    (lex, t, qs)
}

fn time_shape<F: FnMut(&[String]) -> usize>(qs: &[Vec<String>], warm: usize, mut f: F) -> (Stats, f64) {
    for q in qs.iter().cycle().take(warm) {
        f(q);
    }
    let mut d = Vec::with_capacity(qs.len());
    let mut got = 0usize;
    for q in qs {
        let t = Instant::now();
        got += f(q);
        d.push(t.elapsed());
    }
    (Stats::of(&d), got as f64 / qs.len().max(1) as f64)
}

fn overlap(a: &[i64], b: &[i64], k: usize) -> f64 {
    let s: HashSet<i64> = b.iter().take(k).copied().collect();
    if s.is_empty() {
        return 1.0;
    }
    a.iter().take(k).filter(|x| s.contains(x)).count() as f64 / s.len() as f64
}

fn latency(a: &Args, res: &mut BTreeMap<String, Value>) {
    let c = open(&a.db, 32 * 1024);
    let (lex, t, qs) = prepare(a, &c, 0.02, 2000);
    let (mut lex_core, _) = Lex::new(&c, 0.02, 2000);
    lex_core.stems = lex.stems.clone();
    lex_core.df = lex.df.clone();
    lex_core.core_rank = true;
    let mk = |frac: f64| {
        let (mut l, _) = Lex::new(&c, frac, 2000);
        l.stems = lex.stems.clone();
        l.df = lex.df.clone();
        l
    };
    let lex_t05 = mk(0.005);
    let lex_t1 = mk(0.01);
    let mut freq: Vec<(&String, &i64)> = lex.frequent.iter().collect();
    freq.sort_by(|x, y| y.1.cmp(x.1));
    eprintln!("[lex] {} rows, threshold {} docs, {} frequent terms (vocab read {:.0} ms): {:?}", lex.rows, lex.threshold, lex.frequent.len(), t.as_secs_f64() * 1e3, &freq[..freq.len().min(40)]);
    res.insert("term_stats".into(), json!({"rows": lex.rows, "threshold_docs": lex.threshold, "frequent_terms": lex.frequent.len(),
        "vocab_read_ms": t.as_secs_f64() * 1e3, "top": freq.iter().take(60).map(|(t, d)| json!([t, d])).collect::<Vec<_>>()}));

    // Query sets derived from the NQ query log (real Google questions).
    let mut sets: BTreeMap<&str, Vec<Vec<String>>> = BTreeMap::new();
    let mut classes: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, toks) in &qs {
        let (class, rare, f) = lex.classify(toks);
        *classes.entry(class.name()).or_default() += 1;
        match class {
            QClass::Mixed => {
                sets.entry("mixed").or_default().push(toks.clone());
                sets.entry("rare_only").or_default().push(rare.clone());
                if f.len() >= 2 {
                    sets.entry("frequent_only_derived").or_default().push(f.clone());
                }
            }
            QClass::RareOnly => sets.entry("rare_only").or_default().push(toks.clone()),
            QClass::FrequentOnly => {
                sets.entry("frequent_only_natural").or_default().push(toks.clone());
                sets.entry("frequent_only_derived").or_default().push(toks.clone());
            }
            QClass::Empty => {}
        }
    }
    // Single frequent terms by document-frequency band (tokens seen in the query log).
    let mut seen = HashSet::new();
    for (_, toks) in &qs {
        for t in toks {
            if let Some(df) = lex.stems.get(t).and_then(|s| lex.frequent.get(s)) {
                let frac = *df as f64 / lex.rows as f64;
                let band = if frac < 0.05 { "single_df_2_5pct" } else if frac < 0.10 { "single_df_5_10pct" } else if frac < 0.25 { "single_df_10_25pct" } else { "single_df_over_25pct" };
                if seen.insert(lex.stems[t].clone()) {
                    sets.entry(band).or_default().push(vec![t.clone()]);
                }
            }
        }
    }
    res.insert("query_classes".into(), json!(classes));
    eprintln!("[lex] NQ query classes on this store: {classes:?}");
    // resumable: sets already measured (in out/lex_<tag>.json) are kept, each new set is saved
    let mut out: BTreeMap<String, Value> = res.get("latency").and_then(|v| v.as_object()).map(|m| m.clone().into_iter().collect()).unwrap_or_default();
    let save_path = format!("out/lex_{}.json", a.tag);
    for (name, list) in &sets {
        if out.contains_key(*name) {
            eprintln!("[lat] {name}: kept from an earlier run");
            continue;
        }
        let list: Vec<Vec<String>> = list.iter().take(a.nmax).cloned().collect();
        let load = wait_for_quiet(1.5, &format!("lexical {name}"));
        let (un, un_n) = time_shape(&list, 30, |q| Lex::search_unwindowed(&c, q, 50).len());
        let (wi, wi_n) = time_shape(&list, 30, |q| lex.search_windowed(&c, q, 50).0.len());
        let (wc, _) = time_shape(&list, 30, |q| lex_core.search_windowed(&c, q, 50).0.len());
        let b1 = (lex.rows / 100).max(1);
        let (bu1, _) = time_shape(&list, 30, |q| lex.search_budget(&c, q, 50, b1).0.len());
        let b2 = (lex.rows / 50).max(1);
        let (bu2, _) = time_shape(&list, 30, |q| lex.search_budget(&c, q, 50, b2).0.len());
        let (rs, _) = time_shape(&list, 30, |q| lex.search_complete(&c, q, 50, 200).0.len());
        let (rs05, _) = time_shape(&list, 30, |q| lex_t05.search_complete(&c, q, 50, 200).0.len());
        let (rs1, _) = time_shape(&list, 30, |q| lex_t1.search_complete(&c, q, 50, 200).0.len());
        // agreement of the two shapes (no labels on this set)
        let ov: Vec<(f64, f64, f64)> = list.iter().map(|q| {
            let u = Lex::search_unwindowed(&c, q, 50);
            let w = lex.search_windowed(&c, q, 50).0;
            let r = lex.search_complete(&c, q, 50, 200).0;
            (overlap(&w, &u, 10), overlap(&w, &u, 50), overlap(&r, &u, 10))
        }).collect();
        let or10 = ov.iter().map(|x| x.2).sum::<f64>() / ov.len().max(1) as f64;
        let o10 = ov.iter().map(|x| x.0).sum::<f64>() / ov.len().max(1) as f64;
        let o50 = ov.iter().map(|x| x.1).sum::<f64>() / ov.len().max(1) as f64;
        // match counts (posting work) for context
        let mut matches: Vec<i64> = list.iter().map(|q| c.query_row("SELECT count(*) FROM memory_fts WHERE memory_fts MATCH ?1", [match_expr(q)], |r| r.get(0)).unwrap()).collect();
        matches.sort();
        eprintln!("[lat] {name} (n={}, median matches {}): unwindowed {} | windowed {} | windowed+core-rank {} | budget 1% {} | budget 2% {} | complete c200 {} | complete 0.5 % {} | complete 1 % {} | overlap@10 {o10:.3} @50 {o50:.3} | load {load:.2}",
            list.len(), matches[matches.len() / 2], un.ms(), wi.ms(), wc.ms(), bu1.ms(), bu2.ms(), rs.ms(), rs05.ms(), rs1.ms());
        out.insert(name.to_string(), json!({"n": list.len(), "load1": load, "unwindowed": un.json(), "windowed": wi.json(),
            "windowed_core_rank": wc.json(), "budget_1pct": bu1.json(), "budget_2pct": bu2.json(), "complete_c200": rs.json(), "complete_t05_c200": rs05.json(), "complete_t1_c200": rs1.json(),
            "results_unwindowed": un_n, "results_windowed": wi_n, "overlap10": o10, "overlap50": o50, "overlap10_complete": or10,
            "matches_median": matches[matches.len() / 2], "matches_p95": matches[matches.len() * 95 / 100],
            "example": list.iter().take(3).map(|q| q.join(" ")).collect::<Vec<_>>()}));
        res.insert("latency".into(), json!(out));
        std::fs::write(&save_path, serde_json::to_string_pretty(&*res).unwrap()).unwrap();
    }
    // Where the frequent-only time goes: the window alone, with and without BM25.
    let fo: Vec<Vec<String>> = sets.get("frequent_only_derived").map(|l| l.iter().take(a.nmax).cloned().collect()).unwrap_or_default();
    if !fo.is_empty() && !out.contains_key("window_parts_frequent_only_derived") {
        let load = wait_for_quiet(1.5, "window parts");
        let mut st1 = c.prepare("SELECT rowid FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rowid DESC LIMIT 2000").unwrap();
        let (norank, _) = time_shape(&fo, 30, |q| st1.query_map([match_expr(q)], |r| r.get::<_, i64>(0)).unwrap().count());
        let mut st2 = c.prepare("SELECT rowid, rank FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rowid DESC LIMIT 2000").unwrap();
        let (rank, _) = time_shape(&fo, 30, |q| st2.query_map([match_expr(q)], |r| r.get::<_, i64>(0)).unwrap().count());
        eprintln!("[lat] window parts: rowids only {} | rowids + bm25 {}", norank.ms(), rank.ms());
        out.insert("window_parts_frequent_only_derived".into(), json!({"load1": load, "rowids_only": norank.json(), "rowids_bm25": rank.json()}));
    }
    res.insert("latency".into(), json!(out));
}

/// Re-timing of the windowed shape and the recommended fix ("complete") only, on chosen query
/// sets, with the load recorded before and after each shape; also the cheap MATCH alone (the part
/// of "complete" that FTS5 does) to split the time.
fn retime(a: &Args, res: &mut BTreeMap<String, Value>) {
    let c = open(&a.db, 32 * 1024);
    let (lex, t, qs) = prepare(a, &c, 0.02, 2000);
    eprintln!("[retime] {} rows, {} frequent terms (vocab {:.0} ms)", lex.rows, lex.frequent.len(), t.as_secs_f64() * 1e3);
    let mut sets: BTreeMap<String, Vec<Vec<String>>> = BTreeMap::new();
    for (_, toks) in &qs {
        let (class, rare, f) = lex.classify(toks);
        match class {
            QClass::Mixed => {
                sets.entry("mixed".into()).or_default().push(toks.clone());
                sets.entry("rare_only".into()).or_default().push(rare.clone());
                if f.len() >= 2 {
                    sets.entry("frequent_only_derived".into()).or_default().push(f.clone());
                }
            }
            QClass::RareOnly => sets.entry("rare_only".into()).or_default().push(toks.clone()),
            QClass::FrequentOnly => sets.entry("frequent_only_derived".into()).or_default().push(toks.clone()),
            QClass::Empty => {}
        }
    }
    let mut out = BTreeMap::new();
    let mut st = c.prepare("SELECT rowid, rank FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rank LIMIT 200").unwrap();
    for name in &a.sets {
        let list: Vec<Vec<String>> = sets.get(name).map(|l| l.iter().take(a.nmax).cloned().collect()).unwrap_or_default();
        if list.is_empty() {
            continue;
        }
        let mut o = serde_json::Map::new();
        o.insert("n".into(), json!(list.len()));
        for shape in ["windowed", "complete_c200", "complete_c400", "cheap_match_only"] {
            let load = wait_for_quiet(1.5, &format!("retime {name} {shape}"));
            let (stt, _) = time_shape(&list, 30, |q| match shape {
                "windowed" => lex.search_windowed(&c, q, 50).0.len(),
                "complete_c200" => lex.search_complete(&c, q, 50, 200).0.len(),
                "complete_c400" => lex.search_complete(&c, q, 50, 400).0.len(),
                _ => {
                    let (class, rare, _) = lex.classify(q);
                    if class == QClass::FrequentOnly || rare.is_empty() { 0 } else {
                        st.query_map([match_expr(&rare)], |r| r.get::<_, i64>(0)).unwrap().count()
                    }
                }
            });
            let after = loadavg().0;
            eprintln!("[retime] {name} {shape}: {} (load {load:.2} -> {after:.2})", stt.ms());
            o.insert(shape.into(), json!({"stats": stt.json(), "load_before": load, "load_after": after}));
        }
        out.insert(name.clone(), Value::Object(o));
        res.insert("retime".into(), json!(out));
        std::fs::write(format!("out/lex_{}.json", a.tag), serde_json::to_string_pretty(&*res).unwrap()).unwrap();
    }
    res.insert("retime".into(), json!(out));
}

fn read_qrels(path: &str) -> HashMap<String, HashMap<i64, i32>> {
    let mut m: HashMap<String, HashMap<i64, i32>> = HashMap::new();
    for l in std::fs::read_to_string(path).unwrap().lines() {
        let f: Vec<&str> = l.split('\t').collect();
        m.entry(f[0].to_string()).or_default().insert(f[1].parse().unwrap(), f[2].parse().unwrap());
    }
    m
}

#[derive(Default)]
struct Agg {
    ndcg: f64,
    rec: f64,
    n: usize,
}

fn quality(a: &Args, res: &mut BTreeMap<String, Value>) {
    let c = open(&a.db, 64 * 1024);
    let qrels = read_qrels(a.qrels.as_ref().expect("--qrels"));
    let (lex, _, qs) = prepare(a, &c, 0.02, 2000);
    let qtext: HashMap<String, String> = nq_queries(&a.queries).into_iter().collect();
    eprintln!("[quality] {} rows, threshold {}, {} frequent terms", lex.rows, lex.threshold, lex.frequent.len());
    // Vector lists: exact, design binary path, and the recommended alternative.
    let (vex, vbin, vcent, vadc) = match (&a.vectors, &a.qvectors) {
        (Some(v), Some(qv)) => {
            let corpus = load_f32(v);
            let qvec = load_f32(qv);
            let sp = Space::fit(&corpus, 100_000);
            let sign = codes1(&corpus, None);
            let cent = codes1(&corpus, Some(&sp.mean));
            let nq = qvec.len() / DIMS;
            let lists: Vec<[Vec<i64>; 4]> = (0..nq).into_par_iter().map(|i| {
                let q = row(&qvec, i);
                let to_rid = |v: Vec<u32>| v.into_iter().map(|x| x as i64 + 1).collect::<Vec<i64>>();
                let ex = to_rid(exact_topk(&corpus, q, 50));
                let mut d = Vec::new();
                hamming_all(&sign, &code1(q, None), &mut d, true);
                let b = to_rid(rerank_mem(&corpus, q, &select_k_u16(&d, 400, None), 50));
                hamming_all(&cent, &code1(q, Some(&sp.mean)), &mut d, true);
                let ce = to_rid(rerank_mem(&corpus, q, &select_k_u16(&d, 400, None), 50));
                let c1 = select_k_u16(&d, 4000, None);
                let lut = lut1(q, &sp);
                let c2 = rerank_by(&c1, 400, |x| adc1_one(&cent[x as usize * WORDS..(x as usize + 1) * WORDS], &lut));
                let ad = to_rid(rerank_mem(&corpus, q, &c2, 50));
                [ex, b, ce, ad]
            }).collect();
            let mut out = (vec![], vec![], vec![], vec![]);
            for [e, b, ce, ad] in lists {
                out.0.push(e);
                out.1.push(b);
                out.2.push(ce);
                out.3.push(ad);
            }
            (out.0, out.1, out.2, out.3)
        }
        _ => (vec![], vec![], vec![], vec![]),
    };
    let has_vec = !vex.is_empty();
    // Lexical variants: unwindowed; windowed as designed; fixes (wider windows, frequent-only
    // falling back to the unwindowed shape over the rarest two frequent terms).
    let variants: Vec<(&str, f64, i64)> = vec![("windowed_2pct_w2000", 0.02, 2000), ("windowed_2pct_w10000", 0.02, 10000), ("windowed_5pct_w2000", 0.05, 2000), ("windowed_10pct_w2000", 0.10, 2000)];
    let mut lexes: Vec<(&str, Lex)> = Vec::new();
    for (name, frac, w) in &variants {
        let (mut l, _) = Lex::new(&c, *frac, *w);
        l.stems = lex.stems.clone();
        l.df = lex.df.clone();
        lexes.push((name, l));
    }
    let (mut lcore, _) = Lex::new(&c, 0.02, 2000);
    lcore.stems = lex.stems.clone();
    lcore.df = lex.df.clone();
    lcore.core_rank = true;
    let mut agg: BTreeMap<String, Agg> = BTreeMap::new();
    let mut add = |key: String, got: &[i64], rel: &HashMap<i64, i32>| {
        let e = agg.entry(key).or_default();
        e.ndcg += ndcg(got, rel, 10);
        e.rec += recall_rel(got, rel, 10);
        e.n += 1;
    };
    let mut per_class: BTreeMap<String, usize> = BTreeMap::new();
    let corpus_docs = read_jsonl(&a.corpus);
    for (qi, (qid, toks)) in qs.iter().enumerate() {
        let Some(rel) = qrels.get(qid) else { continue };
        let (class, rare, f) = lex.classify(toks);
        let cls = class.name();
        *per_class.entry(cls.into()).or_default() += 1;
        // "low lexical overlap" (paraphrase-like): the relevant passages share at most half of the
        // query's non-frequent tokens
        let rel_toks: HashSet<String> = rel.keys().flat_map(|r| {
            let d = &corpus_docs[(*r - 1) as usize];
            tokens(&format!("{} {}", d["title"].as_str().unwrap_or(""), d["text"].as_str().unwrap()))
        }).collect();
        let shared = rare.iter().filter(|t| rel_toks.contains(*t)).count();
        let para = rare.is_empty() || (shared as f64) <= 0.5 * rare.len() as f64;
        let groups = |g: &str| vec![format!("all/{g}"), format!("{cls}/{g}"), if para { format!("low_overlap/{g}") } else { format!("high_overlap/{g}") }];
        let un = Lex::search_unwindowed(&c, toks, 50);
        for k in groups("lex_unwindowed") { add(k, &un, rel); }
        let mut wins = Vec::new();
        for (name, l) in &lexes {
            let (w, _) = l.search_windowed(&c, toks, 50);
            for k in groups(&format!("lex_{name}")) { add(k, &w, rel); }
            wins.push(w);
        }
        // Fix candidate: frequent-only queries keep only their two rarest frequent terms, unwindowed.
        let fix = if class == QClass::FrequentOnly {
            let mut ff = f.clone();
            ff.sort_by_key(|t| lex.frequent[&lex.stems[t]]);
            ff.truncate(2);
            Lex::search_unwindowed(&c, &ff, 50)
        } else {
            wins[0].clone()
        };
        for k in groups("lex_fix_rarest2") { add(k, &fix, rel); }
        let (w, _) = lcore.search_windowed(&c, toks, 50);
        for k in groups("lex_windowed_2pct_w2000_core_rank") { add(k, &w, rel); }
        let (w, _) = lex.search_rescore(&c, toks, 50, 200);
        for k in groups("lex_rescore_2pct_c200") { add(k, &w, rel); }
        let (w, _) = lex.search_complete(&c, toks, 50, 200);
        for k in groups("lex_complete_2pct_c200") { add(k, &w, rel); }
        let (w, _) = lex.search_complete(&c, toks, 50, 400);
        for k in groups("lex_complete_2pct_c400") { add(k, &w, rel); }
        let (w, _) = lex.search_rescore(&c, toks, 50, 1000);
        for k in groups("lex_rescore_2pct_c1000") { add(k, &w, rel); }
        for pct in [1i64, 2, 5] {
            let (w, _) = lex.search_budget(&c, toks, 50, (lex.rows * pct / 100).max(1));
            for k in groups(&format!("lex_budget_{pct}pct")) { add(k, &w, rel); }
        }
        if has_vec {
            for (name, v) in [("vec_exact", &vex[qi]), ("vec_sign_k400", &vbin[qi]), ("vec_centred_k400", &vcent[qi]), ("vec_cent4000_adc_k400", &vadc[qi])] {
                for k in groups(name) { add(k, v, rel); }
            }
            let h = rrf(&[(&un, 1.0), (&vex[qi], 1.0)], 50);
            for k in groups("hybrid_unwindowed+exact") { add(k, &h, rel); }
            let h = rrf(&[(&wins[0], 1.0), (&vbin[qi], 1.0)], 50);
            for k in groups("hybrid_design_windowed+sign_k400") { add(k, &h, rel); }
            let h = rrf(&[(&wins[0], 1.0), (&vadc[qi], 1.0)], 50);
            for k in groups("hybrid_windowed+cent4000_adc") { add(k, &h, rel); }
        }
        if qi < 3 {
            eprintln!("[q] {qid} {:?} class {cls} rare {:?}", qtext[qid], rare);
        }
    }
    let mut out = BTreeMap::new();
    for (k, v) in &agg {
        out.insert(k.clone(), json!({"ndcg10": (v.ndcg / v.n as f64 * 1e4).round() / 1e4, "recall10": (v.rec / v.n as f64 * 1e4).round() / 1e4, "n": v.n}));
    }
    for (k, v) in &out {
        if k.starts_with("all/") || k.starts_with("frequent_only/") || k.starts_with("low_overlap/") {
            eprintln!("[quality] {k}: {v}");
        }
    }
    res.insert("quality_classes".into(), json!(per_class));
    res.insert("quality".into(), json!(out));
    res.insert("term_stats".into(), json!({"rows": lex.rows, "threshold_docs": lex.threshold, "frequent_terms": lex.frequent.len()}));
}

/// Only the "complete" shape at lower frequent-term thresholds (quality set).
fn quality2(a: &Args, res: &mut BTreeMap<String, Value>) {
    let c = open(&a.db, 64 * 1024);
    let qrels = read_qrels(a.qrels.as_ref().expect("--qrels"));
    let (lex, _, qs) = prepare(a, &c, 0.02, 2000);
    let mut out = BTreeMap::new();
    for frac in [0.005, 0.01, 0.02] {
        let (mut l, _) = Lex::new(&c, frac, 2000);
        l.stems = lex.stems.clone();
        l.df = lex.df.clone();
        for cands in [200i64, 400] {
            let (mut nd, mut rc, mut n) = (0.0, 0.0, 0usize);
            let mut cls: BTreeMap<&str, usize> = BTreeMap::new();
            for (qid, toks) in &qs {
                let Some(rel) = qrels.get(qid) else { continue };
                let (got, class) = l.search_complete(&c, toks, 50, cands);
                *cls.entry(class.name()).or_default() += 1;
                nd += ndcg(&got, rel, 10);
                rc += recall_rel(&got, rel, 10);
                n += 1;
            }
            let k = format!("complete_t{}_c{cands}", frac * 100.0);
            eprintln!("[quality2] {k}: ndcg10 {:.4} recall10 {:.4} classes {cls:?} ({} frequent terms)", nd / n as f64, rc / n as f64, l.frequent.len());
            out.insert(k, json!({"ndcg10": nd / n as f64, "recall10": rc / n as f64, "n": n, "classes": cls, "frequent_terms": l.frequent.len()}));
        }
    }
    res.insert("quality2".into(), json!(out));
}

fn main() {
    let a = args();
    let out = format!("out/lex_{}.json", a.tag);
    let mut res: BTreeMap<String, Value> = BTreeMap::new();
    if let Ok(s) = std::fs::read_to_string(&out) {
        if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&s) {
            res.extend(m);
        }
    }
    res.insert("machine".into(), machine());
    res.insert("set".into(), json!(a.set));
    let save = |res: &BTreeMap<String, Value>| std::fs::write(&out, serde_json::to_string_pretty(res).unwrap()).unwrap();
    if a.phases.iter().any(|p| p == "build") {
        build(&a, &mut res);
        save(&res);
    }
    if a.phases.iter().any(|p| p == "latency") {
        latency(&a, &mut res);
        save(&res);
    }
    if a.phases.iter().any(|p| p == "retime") {
        retime(&a, &mut res);
        save(&res);
    }
    if a.phases.iter().any(|p| p == "quality2") {
        quality2(&a, &mut res);
        save(&res);
    }
    if a.phases.iter().any(|p| p == "quality") {
        quality(&a, &mut res);
        save(&res);
    }
}
