//! The pinned bench corpora and their two pending gates (plan A12, evaluation §4 S3):
//!
//! - `corpus-embed`: embeds a JSONL corpus (or query set) with the pinned model through our own
//!   embedder, resumably, into row-major f32 (`dims` per row), the layout the spikes used;
//! - `s3-real`: **A1a-8**, binary-code recall@50 ≥ 0.95 of exact cosine at 100k real embeddings
//!   (the core's centred codes and candidate rule, `k' = 32k`, then the exact rerank), for sentence
//!   and question-shaped queries; and **A1a-3's pending part**, the frequent-term lexical shape
//!   within 1 point of NDCG@10 of the unwindowed shape on the pinned BEIR NQ subset, through the
//!   engine's own lexical generator over a SQLite store.
//!
//! The corpora are rebuilt by `crates/agent-memory-testkit/tools/corpus/corpora.sh`, cached on the
//! bench runner and never committed.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use agent_memory_core::model::enums::{Status, Tier};
use agent_memory_core::model::vectors::{centred_code, code_flags, EmbeddingSpace, SpaceState};
use agent_memory_core::ports::{Embedder, Purpose, SeqIds};
use agent_memory_core::read::lexical::{search, LexConfig};
use agent_memory_core::runtime::codes::{CodeIndex, CODE_CANDIDATES};
use agent_memory_core::storage::*;
use agent_memory_testkit::conformance::mem;
use agent_memory_testkit::embed::{EmbedConfig, GraniteEmbedder, GRANITE_R2};
use agent_memory_testkit::BackendKind;
use serde_json::Value;

pub(crate) const DIMS: usize = 384;

pub(crate) fn jsonl(path: &Path) -> Result<Vec<Value>, String> {
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    std::io::BufReader::new(f)
        .lines()
        .map(|l| {
            let l = l.map_err(|e| e.to_string())?;
            serde_json::from_str::<Value>(&l).map_err(|e| format!("{}: {e}", path.display()))
        })
        .collect()
}

/// `corpus-embed --model <dir> --in <jsonl> --out <f32> [--field text] [--title-field title] [--query]
/// [--threads N]`: row-major f32, `DIMS` per input row, in input order. Resumes after the rows
/// already in `--out`. `--title-field`: the embedded text is `title + " " + text` (NQ).
pub fn embed(mut it: std::slice::Iter<'_, String>, usage: &str) -> Result<(), String> {
    let (mut model, mut input, mut out) = (PathBuf::new(), PathBuf::new(), PathBuf::new());
    let (mut field, mut title, mut query, mut threads) = ("text".to_string(), None::<String>, false, 3usize);
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| usage.to_string());
        match a.as_str() {
            "--model" => model = val()?.into(),
            "--in" => input = val()?.into(),
            "--out" => out = val()?.into(),
            "--field" => field = val()?,
            "--title-field" => title = Some(val()?),
            "--query" => query = true,
            "--threads" => threads = val()?.parse().map_err(|_| usage.to_string())?,
            _ => return Err(usage.to_string()),
        }
    }
    if model.as_os_str().is_empty() || input.as_os_str().is_empty() || out.as_os_str().is_empty() {
        return Err(usage.to_string());
    }
    let model = if model.is_relative() {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(model)
    } else {
        model
    };
    let cfg = EmbedConfig {
        model_dir: Some(model),
        query_threads: threads,
        background_threads: threads,
        max_batch: 32,
        ..Default::default()
    };
    let e = GraniteEmbedder::load(&cfg).map_err(|e| e.0)?;
    let rows = jsonl(&input)?;
    let texts: Vec<String> = rows
        .iter()
        .map(|r| {
            let t = r.get(&field).and_then(Value::as_str).unwrap_or("").to_string();
            match &title {
                Some(tf) => format!("{} {t}", r.get(tf).and_then(Value::as_str).unwrap_or("")),
                None => t,
            }
        })
        .collect();
    let have = std::fs::metadata(&out).map(|m| m.len() as usize / (DIMS * 4)).unwrap_or(0);
    // A torn last row from an interrupted run is cut off.
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&out) {
        let _ = f.set_len((have * DIMS * 4) as u64);
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&out)
        .map_err(|e| e.to_string())?;
    let purpose = if query { Purpose::Query } else { Purpose::Document };
    let t0 = Instant::now();
    let total = texts.len();
    let mut done = have;
    eprintln!("corpus-embed: {total} rows, {have} already done, {threads} threads");
    // Texts of similar length batch together: sort the remaining rows within windows of 4,096.
    for window in (have..total).step_by(4096) {
        let end = (window + 4096).min(total);
        let mut order: Vec<usize> = (window..end).collect();
        order.sort_by_key(|i| texts[*i].len());
        let mut vecs: HashMap<usize, Vec<f32>> = HashMap::with_capacity(order.len());
        for chunk in order.chunks(32) {
            let batch: Vec<&str> = chunk.iter().map(|i| texts[*i].as_str()).collect();
            let v = e.embed(purpose, &batch).map_err(|e| e.0)?;
            for (i, x) in chunk.iter().zip(v) {
                vecs.insert(*i, x);
            }
        }
        for i in window..end {
            let v = vecs.remove(&i).ok_or("a row was not embedded")?;
            for x in v {
                f.write_all(&x.to_le_bytes()).map_err(|e| e.to_string())?;
            }
        }
        f.flush().map_err(|e| e.to_string())?;
        done = end;
        eprintln!(
            "corpus-embed: {done}/{total} ({:.0} rows/s since start)",
            (done - have) as f64 / t0.elapsed().as_secs_f64().max(0.001)
        );
    }
    drop(f);
    println!("{} rows={done} (pin its sha256 in the manifest: sha256sum)", out.display());
    Ok(())
}

pub(crate) fn read_f32(p: &Path) -> Result<Vec<Vec<f32>>, String> {
    let b = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
    if b.len() % (DIMS * 4) != 0 {
        return Err(format!("{}: not a whole number of {DIMS}-dim rows", p.display()));
    }
    Ok(b.as_chunks::<{ DIMS * 4 }>()
        .0
        .iter()
        .map(|r| {
            r.as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect()
        })
        .collect())
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// The `k` highest-scoring rows, best first (ties by row).
fn top_k(scores: impl Iterator<Item = (usize, f32)>, k: usize) -> Vec<usize> {
    let mut v: Vec<(usize, f32)> = scores.collect();
    let nth = k.min(v.len().saturating_sub(1));
    v.select_nth_unstable_by(nth, |a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(k);
    v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    v.into_iter().map(|x| x.0).collect()
}

pub(crate) struct CodeRecall {
    pub mean: f64,
    pub worst5: f64,
    pub queries: usize,
}

/// Recall@50 of the engine's code path (centred codes, `k' = mult x k`, exact rerank) against the
/// exact top 50, for each query.
pub(crate) fn code_recall(corpus: &[Vec<f32>], queries: &[Vec<f32>], ix: &CodeIndex, k: usize, mult: usize) -> CodeRecall {
    let per: Vec<f64> = std::thread::scope(|s| {
        let chunks: Vec<_> = queries.chunks(queries.len().div_ceil(4).max(1)).collect();
        let hs: Vec<_> = chunks
            .into_iter()
            .map(|qs| {
                s.spawn(move || {
                    qs.iter()
                        .map(|q| {
                            let exact = top_k(corpus.iter().enumerate().map(|(i, v)| (i, dot(v, q))), k);
                            let cands = ix.candidates(q, k * mult, |_| true);
                            // The candidates' rids are 1-based rows; the rerank is exact cosine.
                            let rows: Vec<usize> = cands.iter().map(|r| r.0 as usize - 1).collect();
                            let reranked = top_k(rows.iter().map(|i| (*i, dot(&corpus[*i], q))), k);
                            let truth: std::collections::HashSet<_> = exact.iter().collect();
                            reranked.iter().filter(|i| truth.contains(i)).count() as f64 / k as f64
                        })
                        .collect::<Vec<f64>>()
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    let mean = per.iter().sum::<f64>() / per.len().max(1) as f64;
    let mut sorted = per.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let n5 = (sorted.len() / 20).max(1);
    CodeRecall {
        mean,
        worst5: sorted.iter().take(n5).sum::<f64>() / n5 as f64,
        queries: per.len(),
    }
}

fn codes_part(dir: &Path, out: &mut String) -> Result<bool, String> {
    let corpus = read_f32(&dir.join("wiki/c100k.f32"))?;
    let wq = read_f32(&dir.join("wiki/queries.f32"))?;
    let nq: Vec<Vec<f32>> = read_f32(&dir.join("nq/queries.f32"))?.into_iter().take(1000).collect();
    let centre = GRANITE_R2.centre();
    let space = EmbeddingSpace {
        id: 1,
        name: "bench".into(),
        model: GRANITE_R2.model.into(),
        weights_hash: String::new(),
        dims: DIMS as u32,
        pooling: "cls".into(),
        query_prefix: String::new(),
        doc_prefix: String::new(),
        max_tokens: 512,
        code_center: centre.clone(),
        center_hash: String::new(),
        state: SpaceState::Active,
        created_at: 0,
    };
    let flags = code_flags(Tier::Hot, Status::Active, false);
    let rows = |c: &[f32]| -> Vec<CodeRow> {
        let _ = c;
        corpus
            .iter()
            .enumerate()
            .map(|(i, v)| CodeRow {
                rid: VecRid(i as u64 + 1),
                code: centred_code(v, &centre),
                flags,
            })
            .collect()
    };
    let t = Instant::now();
    let ix = CodeIndex::build(&space, rows(&centre));
    let mut pass = true;
    out.push_str(&format!(
        "## A1a-8: binary-code recall@50 at {} real embeddings (model {}, centred codes)\n\nbuilt the index in {:.1} s\n\n| queries | k' | mean recall@50 | worst 5 % | verdict |\n| --- | ---: | ---: | ---: | --- |\n",
        corpus.len(),
        GRANITE_R2.model,
        t.elapsed().as_secs_f64()
    ));
    for (name, qs) in [("held-out sentences", &wq), ("NQ questions", &nq)] {
        for mult in [CODE_CANDIDATES, 64] {
            let r = code_recall(&corpus, qs, &ix, 50, mult);
            let ok = r.mean >= 0.95;
            if mult == CODE_CANDIDATES {
                pass &= ok;
            }
            out.push_str(&format!(
                "| {name} ({}) | {}k = {} | {:.4} | {:.4} | {} |\n",
                r.queries,
                mult,
                mult * 50,
                r.mean,
                r.worst5,
                if mult == CODE_CANDIDATES {
                    if ok {
                        ">= 0.95: pass"
                    } else {
                        ">= 0.95: FAIL"
                    }
                } else {
                    "(the fallback, reported)"
                }
            ));
        }
    }
    out.push('\n');
    Ok(pass)
}

fn ndcg10(ranked: &[u64], rel: &HashMap<u64, u32>) -> f64 {
    let dcg: f64 = ranked
        .iter()
        .take(10)
        .enumerate()
        .map(|(i, r)| f64::from(rel.get(r).copied().unwrap_or(0)) / ((i + 2) as f64).log2())
        .sum();
    let mut grades: Vec<u32> = rel.values().copied().collect();
    grades.sort_unstable_by(|a, b| b.cmp(a));
    let idcg: f64 = grades
        .iter()
        .take(10)
        .enumerate()
        .map(|(i, g)| f64::from(*g) / ((i + 2) as f64).log2())
        .sum();
    if idcg == 0.0 {
        0.0
    } else {
        dcg / idcg
    }
}

/// The judged passages of each NQ question, by grade.
fn qrels(dir: &Path) -> Result<HashMap<String, HashMap<u64, u32>>, String> {
    let mut qrels: HashMap<String, HashMap<u64, u32>> = HashMap::new();
    for l in std::fs::read_to_string(dir.join("nq/qrels.tsv"))
        .map_err(|e| e.to_string())?
        .lines()
    {
        let p: Vec<&str> = l.split('\t').collect();
        if let [q, rid, s] = p.as_slice() {
            qrels
                .entry((*q).to_string())
                .or_default()
                .insert(rid.parse().map_err(|_| "qrels rid")?, s.parse().map_err(|_| "qrels grade")?);
        }
    }
    Ok(qrels)
}

fn lexical_part(dir: &Path, work: &Path, limit: u32, out: &mut String) -> Result<bool, String> {
    let corpus = jsonl(&dir.join("nq/corpus.jsonl"))?;
    let queries = jsonl(&dir.join("nq/queries.jsonl"))?;
    let qrels = qrels(dir)?;
    // A SQLite store of the passages: text = passage, search_extra = title (recall §3.1), in rid
    // order, so a hit's row id is the passage's rid.
    let _ = work;
    let inst = BackendKind::SqliteNormal.make()?;
    let b = &inst.backend;
    let id = b
        .create(&NewStore {
            store_id: "bench-nq".into(),
            agent: "agt_nq".into(),
            display_name: "nq".into(),
            settings: vec![],
            created_at: 0,
        })
        .map_err(|e| e.to_string())?;
    let store = b.open(&id).map_err(|e| e.to_string())?;
    let ids = SeqIds::new(7);
    let t = Instant::now();
    for (c, chunk) in corpus.chunks(1000).enumerate() {
        let mut w = store.write(WriteOpts::default()).map_err(|e| e.to_string())?;
        let batch: Vec<_> = chunk
            .iter()
            .enumerate()
            .map(|(i, r)| {
                // A memory's gist is at most 2,000 characters (`memories.text`): the few longer
                // passages are cut there, as the engine's own store would take them.
                // The corpus has 17 empty passages; a gist cannot be empty, so one is stored as its title.
                let raw = r.get("text").and_then(Value::as_str).unwrap_or("");
                let raw = if raw.trim().is_empty() {
                    r.get("title").and_then(Value::as_str).unwrap_or("-")
                } else {
                    raw
                };
                let text: String = raw.chars().take(2000).collect();
                let mut m = mem(&ids, &text, agent_memory_core::model::enums::Kind::Fact, (c * 1000 + i) as i64);
                m.memory.search_extra = r.get("title").and_then(Value::as_str).unwrap_or("").to_string();
                m
            })
            .collect();
        w.insert_memories(&batch).map_err(|e| e.to_string())?;
        // C7a: indexed as the pipeline's round would (the store queues new memories).
        w.index_pending(u32::MAX).map_err(|e| e.to_string())?;
        w.commit().map_err(|e| e.to_string())?;
    }
    let ingest = t.elapsed();
    let filter = MemoryFilter::current(corpus.len() as i64 + 1);
    out.push_str(&format!(
        "## A1a-3 (pending part): frequent-term lexical shape vs unwindowed, BEIR NQ subset\n\n{} passages ingested in {:.0} s, {} queries with judgements, the generator asked for {limit} (recall asks for 50), scored at 10\n\n| Shape | NDCG@10 | Recall@10 | seconds |\n| --- | ---: | ---: | ---: |\n",
        corpus.len(),
        ingest.as_secs_f64(),
        queries.len()
    ));
    let mut results = Vec::new();
    for (name, cfg) in [
        ("frequent-term shape (the default)", LexConfig::default()),
        (
            "unwindowed BM25",
            LexConfig {
                unwindowed: true,
                ..LexConfig::default()
            },
        ),
    ] {
        let t = Instant::now();
        let (mut nd, mut rc, mut n) = (0.0, 0.0, 0usize);
        for q in &queries {
            let (Some(qid), Some(text)) = (q.get("qid").and_then(Value::as_str), q.get("text").and_then(Value::as_str)) else {
                continue;
            };
            let Some(rel) = qrels.get(qid) else { continue };
            let txn = store.read().map_err(|e| e.to_string())?;
            let r = search(txn.as_ref(), &filter, text, limit, &cfg).map_err(|e| e.to_string())?;
            let ranked: Vec<u64> = r.hits.iter().map(|(m, _)| m.rid.0).collect();
            nd += ndcg10(&ranked, rel);
            let found = ranked.iter().take(10).filter(|x| rel.contains_key(x)).count();
            rc += found as f64 / rel.len().max(1) as f64;
            n += 1;
        }
        let (nd, rc) = (nd / n as f64, rc / n as f64);
        out.push_str(&format!("| {name} | {:.4} | {:.4} | {:.0} |\n", nd, rc, t.elapsed().as_secs_f64()));
        results.push(nd);
    }
    let delta = (results[0] - results[1]) * 100.0;
    let ok = delta >= -1.0;
    out.push_str(&format!(
        "\nNDCG@10 of the frequent-term shape against unwindowed: {delta:+.2} points (gate: within 1 point): {}\n\n",
        if ok { "pass" } else { "FAIL" }
    ));
    Ok(ok)
}

/// The search of captured messages on the same passages, each one message: NDCG@10 against the
/// judgements and the time per question. A build that ranks every match in FTS5 is the reference;
/// run it on both to compare.
fn messages_part(dir: &Path, out: &mut String) -> Result<(), String> {
    let corpus = jsonl(&dir.join("nq/corpus.jsonl"))?;
    let queries = jsonl(&dir.join("nq/queries.jsonl"))?;
    let qrels = qrels(dir)?;
    let inst = BackendKind::SqliteNormal.make()?;
    let new = NewStore {
        store_id: "bench-messages".into(),
        agent: "agt_messages".into(),
        display_name: "messages".into(),
        settings: vec![],
        created_at: 0,
    };
    let id = inst.backend.create(&new).map_err(|e| e.to_string())?;
    let store = inst.backend.open(&id).map_err(|e| e.to_string())?;
    let texts: Vec<String> = corpus
        .iter()
        .map(|r| r.get("text").and_then(Value::as_str).unwrap_or("").to_string())
        .collect();
    crate::scale_use::put_messages(store.as_ref(), &texts)?;
    let (mut nd, mut times) = (0.0, Vec::new());
    for q in &queries {
        let (Some(qid), Some(text)) = (q.get("qid").and_then(Value::as_str), q.get("text").and_then(Value::as_str)) else {
            continue;
        };
        let Some(rel) = qrels.get(qid) else { continue };
        let txn = store.read().map_err(|e| e.to_string())?;
        let ask = LexQuery {
            index: LexIndex::Memories,
            terms: agent_memory_core::read::lexical::query_terms(text)
                .into_iter()
                .map(|t| t.token)
                .collect(),
            shape: LexShape::Ranked,
            exclude_rules: true,
        };
        let t = Instant::now();
        let hits = txn.lexical_episodes(&ask, &[], 10).map_err(|e| e.to_string())?;
        times.push(t.elapsed().as_secs_f64() * 1000.0);
        // Ten messages per episode, in corpus order: the passage's rid is its place in the corpus.
        let ranked: Vec<u64> = hits
            .iter()
            .map(|h| (h.episode.0 - 1) * crate::scale_use::PER_EPISODE as u64 + u64::from(h.seq) + 1)
            .collect();
        nd += ndcg10(&ranked, rel);
    }
    let n = times.len();
    let (p50, p95, p99) = crate::scale::stats(times);
    out.push_str(&format!(
        "## Captured messages: {} passages, {n} questions\n\n| NDCG@10 | p50 ms | p95 ms | p99 ms |\n| ---: | ---: | ---: | ---: |\n| {:.4} | {p50:.1} | {p95:.1} | {p99:.1} |\n",
        corpus.len(),
        nd / n.max(1) as f64
    ));
    Ok(())
}

/// `s3-real --corpora <dir> [--part codes|lexical|messages|all] [--out <file>]`.
pub fn s3_real(mut it: std::slice::Iter<'_, String>, usage: &str) -> Result<(), String> {
    let mut dir = PathBuf::from("/home/user/bench-data/corpora");
    let (mut part, mut out_file, mut limit) = ("all".to_string(), None::<PathBuf>, 50u32);
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| usage.to_string());
        match a.as_str() {
            "--corpora" => dir = val()?.into(),
            "--part" => part = val()?,
            "--limit" => limit = val()?.parse().map_err(|_| usage.to_string())?,
            "--out" => out_file = Some(val()?.into()),
            _ => return Err(usage.to_string()),
        }
    }
    let mut report = String::from("# S3 on the pinned real corpora (plan A12)\n\n");
    let mut ok = true;
    if part == "codes" || part == "all" {
        ok &= codes_part(&dir, &mut report)?;
        print!("{report}");
    }
    if part == "lexical" || part == "all" {
        let before = report.len();
        ok &= lexical_part(&dir, &dir, limit, &mut report)?;
        print!("{}", &report[before..]);
    }
    if part == "messages" {
        let before = report.len();
        messages_part(&dir, &mut report)?;
        print!("{}", &report[before..]);
    }
    if let Some(p) = out_file {
        std::fs::write(p, &report).map_err(|e| e.to_string())?;
    }
    if ok {
        Ok(())
    } else {
        Err("a gate failed".into())
    }
}
