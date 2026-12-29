//! `agent-memory-bench scale` (P2 C7b, A2-5): the engine at 1M memories and 100k entities on the
//! pinned scale set (Simple English Wikipedia sentences, real embeddings, `corpora.sh embed-1m`).
//!
//! It builds a SQLite store once (NORMAL commits; the marker file lets `--reuse` skip it): every
//! sentence a consolidated memory with its real vector and centred code, indexed lexically as the
//! pipeline's rounds would, and the most frequent capitalised names of the corpus as `entities`
//! nodes, mentioned by the memories that hold them. Then it measures, each against its budget of
//! [storage §10.3](../../../docs/agent-memory-storage.md#103-search-at-1m-memories-frequent-terms-and-binary-codes-s-3):
//!
//! - **cold code index**: the store's `memory_codes` read and the resident index built after the
//!   file was dropped from the OS page cache (≤ 1 s);
//! - **recall@50** of the code path (centred codes, `k' = 32k`, exact rerank) against exact cosine,
//!   for held-out sentences and NQ questions (≥ 0.95);
//! - **H16**: the lexical generator for NQ questions (mixed, ≤ 70 ms p95) and the same questions cut
//!   to their frequent terms (frequent-only, ≤ 25 ms p95);
//! - **recall** through `Engine::handle` on NQ questions, warm: lexical and graph (no embedder,
//!   ≤ 80 ms p95) and full with the real query embedding (≤ 100 ms p95); these rows leave captured
//!   messages out, so they compare with runs from before `--messages`;
//! - with **`--messages <n>`**, that many captured messages added: recall with and without the answer
//!   check, by one client and by several at once (`--clients 4,8`), saving, a fresh process's start and memory
//!   use ([`crate::scale_use`]).
//!
//! **Numbers from the shared VM are provisional** (owner decision D2).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::model::enums::{Kind, Stage, Status, Tier, Trust};
use agent_memory_core::model::vectors::{center_hash, centred_code, EmbeddingSpace, SpaceState};
use agent_memory_core::ports::{Embedder, IdSource, SeqIds, SystemClock};
use agent_memory_core::proto::v1::MentionRole;
use agent_memory_core::read::lexical::{query_terms, search, LexConfig};
use agent_memory_core::runtime::codes::{CodeIndex, CODE_CANDIDATES};
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::conformance::mem;
use serde_json::Value;

use crate::corpus::{code_recall, jsonl, read_f32};
use crate::e2e::pct;

pub(crate) const AGENT: &str = "agt_scale";
pub(crate) const BATCH: usize = 5_000;

pub(crate) struct Options {
    pub corpora: PathBuf,
    pub root: PathBuf,
    rows: usize,
    entities: usize,
    queries: usize,
    reuse: bool,
    out: Option<PathBuf>,
    /// Extra full-recall rows at these (max_tokens, k) budgets, rendered as text.
    budgets: Vec<(usize, usize)>,
    /// Captured messages added after the memory-only rows; then recall, saving, startup and memory
    /// use are measured on the full store (0: leave that part out).
    pub messages: usize,
    /// Leaves out recall@50 against exact cosine (about two minutes): it depends on the vectors only.
    pub latency_only: bool,
    /// Where each row's answers go, to compare two builds on one store.
    pub answers: Option<PathBuf>,
    /// Only the rows of recall with the captured messages, on a store that is built.
    pub recall_only: bool,
    /// `recall.deadline_ms` for these rows. A long one leaves no answer unchecked, so that two builds can be compared.
    pub deadline_ms: Option<u64>,
    /// With `messages`: how many clients ask at once, a row for each.
    pub clients: Vec<usize>,
}

fn options(mut it: std::slice::Iter<'_, String>, usage: &str) -> Result<Options, String> {
    let mut o = Options {
        corpora: "/home/user/bench-data/corpora".into(),
        root: "/home/user/bench-data/scale".into(),
        rows: 1_000_000,
        entities: 100_000,
        queries: 300,
        reuse: false,
        out: None,
        budgets: Vec::new(),
        messages: 0,
        latency_only: false,
        answers: None,
        recall_only: false,
        deadline_ms: None,
        clients: Vec::new(),
    };
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| usage.to_string());
        let num = |v: String| v.parse::<usize>().map_err(|_| usage.to_string());
        match a.as_str() {
            "--corpora" => o.corpora = val()?.into(),
            "--root" => o.root = val()?.into(),
            "--rows" => o.rows = num(val()?)?,
            "--entities" => o.entities = num(val()?)?,
            "--queries" => o.queries = num(val()?)?,
            "--reuse" => o.reuse = true,
            "--out" => o.out = Some(val()?.into()),
            "--latency-only" => o.latency_only = true,
            "--recall-only" => o.recall_only = true,
            "--deadline-ms" => o.deadline_ms = Some(num(val()?)? as u64),
            "--messages" => o.messages = num(val()?)?,
            "--answers" => o.answers = Some(val()?.into()),
            "--clients" => o.clients = val()?.split(',').map(|n| num(n.into())).collect::<Result<_, _>>()?,
            "--budgets" => o.budgets = budgets(&val()?).ok_or_else(|| usage.to_string())?,
            _ => return Err(usage.to_string()),
        }
    }
    Ok(o)
}

/// `1000:20,12000:200` as (max_tokens, k) pairs.
fn budgets(text: &str) -> Option<Vec<(usize, usize)>> {
    text.split(',')
        .map(|p| {
            let (t, k) = p.split_once(':')?;
            Some((t.trim().parse().ok()?, k.trim().parse().ok()?))
        })
        .collect()
}

/// Runs of capitalised words (at most three) that do not open the sentence, 4 bytes or more: the
/// corpus's proper names, the scale set's entities.
fn names(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut run: Vec<&str> = Vec::new();
    let words: Vec<&str> = text.split_whitespace().collect();
    for (i, w) in words.iter().enumerate() {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric());
        let cap = i > 0 && w.chars().next().is_some_and(char::is_uppercase) && w.chars().count() > 1;
        if cap && run.len() < 3 {
            run.push(w);
            continue;
        }
        if !run.is_empty() {
            out.push(run.join(" "));
            run.clear();
        }
        if cap {
            run.push(w);
        }
    }
    if !run.is_empty() {
        out.push(run.join(" "));
    }
    out.retain(|n| n.len() >= 4);
    out.sort();
    out.dedup();
    out
}

pub(crate) fn engine(root: &Path, embedder: Option<Arc<dyn Embedder>>) -> Result<Engine, String> {
    engine_with(root, embedder, EngineConfig::default())
}

pub(crate) fn engine_with(root: &Path, embedder: Option<Arc<dyn Embedder>>, config: EngineConfig) -> Result<Engine, String> {
    let mut cfg = agent_memory_store_sqlite::SqliteConfig::new(root.to_path_buf());
    cfg.durability = agent_memory_store_sqlite::Durability::Normal;
    let backend = agent_memory_store_sqlite::SqliteBackend::open(cfg).map_err(|e| e.to_string())?;
    let e = Engine::open(config, Arc::new(backend), Arc::new(SystemClock), Arc::new(SeqIds::new(13)));
    Ok(match embedder {
        Some(m) => e.with_embedder(m),
        None => e,
    })
}

fn space_of(embedder: &dyn Embedder) -> EmbeddingSpace {
    let spec = embedder.space().clone();
    EmbeddingSpace {
        id: 0,
        name: spec.space_name(),
        model: spec.model.clone(),
        weights_hash: spec.weights_hash.clone(),
        dims: spec.dims,
        pooling: spec.pooling.clone(),
        query_prefix: spec.query_prefix.clone(),
        doc_prefix: spec.doc_prefix.clone(),
        max_tokens: spec.max_tokens,
        code_center: spec.code_center.clone(),
        center_hash: center_hash(&spec.code_center),
        state: SpaceState::Active,
        created_at: 0,
    }
}

/// Builds the store: memories with vectors and codes, then the entities and their mentions.
fn build(o: &Options, texts: &[String], vecs: &[Vec<f32>], embedder: &dyn Embedder, log: &mut String) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(&o.root);
    std::fs::create_dir_all(&o.root).map_err(|e| e.to_string())?;
    let eng = engine(&o.root, None)?;
    let made = eng.handle_json(
        &Caller::admin("adm_bench"),
        "AgentCreate",
        &format!("{{\"meta\":{{}},\"input\":{{\"agent_id\":\"{AGENT}\",\"display_name\":\"scale\"}}}}"),
    );
    if !made.ok() {
        return Err(format!("agent create: {:?}", made.raw().error));
    }
    let store = eng.store(AGENT).map_err(|e| e.to_string())?.ok_or("no store")?;
    let space = space_of(embedder);
    let ids = SeqIds::new(5);
    let t = Instant::now();
    let mut rids = Vec::with_capacity(texts.len());
    for (b, chunk) in texts.chunks(BATCH).enumerate() {
        let mut w = store.write(WriteOpts { background: true }).map_err(|e| e.to_string())?;
        let sp = w.put_space(&space).map_err(|e| e.to_string())?;
        let rows: Vec<_> = chunk
            .iter()
            .enumerate()
            .map(|(i, text)| {
                let mut m = mem(&ids, text, Kind::Fact, 1_000 + (b * BATCH + i) as i64);
                m.memory.stage = Stage::Consolidated;
                m
            })
            .collect();
        let got = w.insert_memories(&rows).map_err(|e| e.to_string())?;
        w.index_pending(u32::MAX).map_err(|e| e.to_string())?;
        let vw: Vec<VectorWrite> = got
            .iter()
            .enumerate()
            .map(|(i, rid)| {
                let v = vecs[b * BATCH + i].clone();
                let code = centred_code(&v, &space.code_center);
                VectorWrite {
                    memory: *rid,
                    vec: v,
                    code,
                }
            })
            .collect();
        w.put_vectors(sp, &vw).map_err(|e| e.to_string())?;
        w.commit().map_err(|e| e.to_string())?;
        rids.extend(got);
        if b % 20 == 19 {
            eprintln!("  {} memories, {:.0} s", rids.len(), t.elapsed().as_secs_f64());
        }
    }
    log.push_str(&format!(
        "- {} memories with vectors in {:.0} s\n",
        rids.len(),
        t.elapsed().as_secs_f64()
    ));
    // Entities: the most frequent names, each a node; every memory mentions the names it holds.
    let t = Instant::now();
    let per: Vec<Vec<String>> = texts.iter().map(|t| names(t)).collect();
    let mut counts: HashMap<&str, u32> = HashMap::new();
    for n in per.iter().flatten() {
        *counts.entry(n.as_str()).or_default() += 1;
    }
    let mut top: Vec<(&str, u32)> = counts.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    top.truncate(o.entities);
    let mut node_of: HashMap<String, NodeRid> = HashMap::with_capacity(top.len());
    for chunk in top.chunks(BATCH) {
        let mut w = store.write(WriteOpts { background: true }).map_err(|e| e.to_string())?;
        let nodes: Vec<NewNode> = chunk
            .iter()
            .map(|(name, _)| {
                let id = ids.uuid_v7(1_000);
                Node {
                    rid: NodeRid(0),
                    id,
                    r#ref: format!("n-{}", id.tail10()),
                    name: (*name).to_string(),
                    name_key: agent_memory_core::text::name_key(name),
                    disambig: String::new(),
                    kind: "concept".into(),
                    is_self: false,
                    aliases: vec![],
                    identities: vec![],
                    summary: None,
                    trust: Trust::Agent,
                    created_at: 1_000,
                    updated_at: 1_000,
                }
            })
            .collect();
        let got = w.put_nodes(&nodes).map_err(|e| e.to_string())?;
        w.commit().map_err(|e| e.to_string())?;
        for ((name, _), rid) in chunk.iter().zip(got) {
            node_of.insert((*name).to_string(), rid);
        }
    }
    let mut mentions = 0usize;
    for (b, chunk) in per.chunks(BATCH).enumerate() {
        let ms: Vec<MentionWrite> = chunk
            .iter()
            .enumerate()
            .flat_map(|(i, ns)| {
                let memory = rids[b * BATCH + i];
                let node_of = &node_of;
                ns.iter().filter_map(move |n| node_of.get(n)).take(3).map(move |node| Mention {
                    node: *node,
                    memory,
                    role: MentionRole::Mention as i32,
                    at: 1_000 + (b * BATCH + i) as i64,
                })
            })
            .collect();
        mentions += ms.len();
        let mut w = store.write(WriteOpts { background: true }).map_err(|e| e.to_string())?;
        w.put_mentions(&ms).map_err(|e| e.to_string())?;
        w.commit().map_err(|e| e.to_string())?;
    }
    log.push_str(&format!(
        "- {} entities (the most frequent capitalised names; the last appears {} times), {mentions} mentions, in {:.0} s\n",
        node_of.len(),
        top.last().map_or(0, |x| x.1),
        t.elapsed().as_secs_f64()
    ));
    drop(eng);
    std::fs::write(o.root.join(format!("built-{}-{}", texts.len(), o.entities)), "ok").map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// p50 / p95 / p99 of the durations, in ms.
pub(crate) fn stats(mut v: Vec<f64>) -> (f64, f64, f64) {
    v.sort_by(f64::total_cmp);
    (pct(&v, 0.50), pct(&v, 0.95), pct(&v, 0.99))
}

/// Where recall's time went, per branch, as (name, milliseconds per call).
type Branches = Vec<(&'static str, Vec<f64>)>;

/// The `recall` calls of one row.
pub(crate) struct Timed {
    /// Milliseconds per call.
    pub ms: Vec<f64>,
    /// Calls that left the vector branch out (`vector_late`).
    pub late: usize,
    /// Calls that skipped the answer check for lack of time (`verifier_late`).
    pub unchecked: usize,
    pub branches: Branches,
    /// The answer of each call: its status, then the refs it returned, in order.
    pub answers: Vec<String>,
    /// Processor time of all calls together, in milliseconds.
    pub cpu: f64,
}

impl Timed {
    /// Table rows: the whole call, then where its time went.
    pub fn rows(&self, name: &str) -> String {
        let (p50, p95, p99) = stats(self.ms.clone());
        let mut out = format!(
            "| {name} | {} | {p50:.1} | {p95:.1} | {p99:.1} | {} | {} | {:.0} |\n",
            self.ms.len(),
            self.late,
            self.unchecked,
            self.cpu / self.ms.len().max(1) as f64
        );
        for (b, v) in &self.branches {
            if v.iter().any(|x| *x > 0.0) {
                let (b50, b95, b99) = stats(v.clone());
                out.push_str(&format!("| &nbsp;&nbsp;{b} | | {b50:.1} | {b95:.1} | {b99:.1} | | | |\n"));
            }
        }
        out
    }

    /// Appends each call's answer under the row's name.
    pub fn keep_answers(&self, name: &str, to: &mut String) {
        for (i, a) in self.answers.iter().enumerate() {
            to.push_str(&format!("{name} #{i}: {a}\n"));
        }
    }
}

/// The questions that every row asks.
pub(crate) fn questions(o: &Options) -> Result<Vec<String>, String> {
    let rows = jsonl(&o.corpora.join("nq/queries.jsonl"))?;
    let texts = rows.iter().filter_map(|q| q.get("text").and_then(Value::as_str));
    Ok(texts.map(str::to_string).take(o.queries).collect())
}

/// Processor time of this process so far, in milliseconds.
pub(crate) fn cpu_ms() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let after = stat.rsplit(')').next().unwrap_or_default();
    // Fields 14 and 15 of the line, in hundredths of a second.
    after
        .split_whitespace()
        .skip(11)
        .take(2)
        .filter_map(|t| t.parse::<f64>().ok())
        .sum::<f64>()
        * 10.0
}

/// The default configuration without the answer check, as every run before v2.1 measured recall.
pub(crate) fn unchecked() -> EngineConfig {
    let mut config = EngineConfig::default();
    config.recall.verify_on_read = false;
    config
}

pub(crate) const RECALL_HEAD: &str =
    "| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped | processor ms |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n";

/// Warm `recall` calls with the per-branch timing of each.
pub(crate) fn recalls(eng: &Engine, qs: &[String], extra: &serde_json::Value) -> Result<Timed, String> {
    eng.set_recall_trace(true);
    let r = traced(eng, qs, extra);
    eng.set_recall_trace(false);
    r
}

/// One `recall` as [`Timed`] counts it: milliseconds, vector late, check skipped, the answer. `extra` holds
/// `render` and recall input fields beside the query, such as `max_tokens` and `k`.
pub(crate) fn ask(eng: &Engine, q: &str, extra: &Value) -> Result<(f64, bool, bool, String), String> {
    let render = extra.get("render").cloned().unwrap_or_else(|| "none".into());
    let t = Instant::now();
    let mut input = serde_json::json!({"query": q});
    if let (Some(i), Some(e)) = (input.as_object_mut(), extra.as_object()) {
        i.extend(e.iter().filter(|(k, _)| *k != "render").map(|(k, v)| (k.clone(), v.clone())));
    }
    let body = serde_json::json!({"meta": {"agent": AGENT, "render": render}, "input": input}).to_string();
    let r = eng.handle_json(&Caller::agent(AGENT, "dev_scale"), "Recall", &body);
    let took = ms(t.elapsed());
    if !r.ok() {
        return Err(format!("recall: {:?}", r.raw().error));
    }
    let degraded = r.raw().meta.unwrap_or_default().degraded;
    let has = |word: &str| degraded.iter().any(|d| d == word);
    Ok((took, has("vector_late"), has("verifier_late"), answer(&r)))
}

fn traced(eng: &Engine, qs: &[String], extra: &serde_json::Value) -> Result<Timed, String> {
    for q in qs.iter().take(5) {
        ask(eng, q, extra)?;
    }
    let _ = eng.take_recall_trace();
    let mut out = Timed {
        ms: Vec::with_capacity(qs.len()),
        late: 0,
        unchecked: 0,
        branches: Vec::new(),
        answers: Vec::with_capacity(qs.len()),
        cpu: 0.0,
    };
    let cpu = cpu_ms();
    let mut br: Branches = [
        "before embedding",
        "  spotting",
        "  rules walk",
        "lexical",
        "graph",
        "vector search",
        "wait",
        "fuse and pack",
        "  messages",
        "  answer check",
    ]
    .into_iter()
    .map(|n| (n, Vec::with_capacity(qs.len())))
    .collect();
    for q in qs {
        let (d, late, unchecked, said) = ask(eng, q, extra)?;
        out.ms.push(d);
        out.late += usize::from(late);
        out.unchecked += usize::from(unchecked);
        out.answers.push(said);
        if let Some(t) = eng.take_recall_trace() {
            let v = [
                t.pre_embed_us,
                t.spot_us,
                t.walk_us,
                t.lexical_us,
                t.graph_us,
                t.v_search_us,
                t.wait_us,
                t.fuse_pack_us,
                t.episodes_us,
                t.evidence.verification_us,
            ];
            for (b, x) in br.iter_mut().zip(v) {
                b.1.push(x as f64 / 1000.0);
            }
        }
    }
    out.branches = br;
    out.cpu = cpu_ms() - cpu;
    Ok(out)
}

/// What a reply says, short enough to compare between two builds: its status, then the memories and
/// the messages it returned, in order.
fn answer(r: &agent_memory_core::Reply) -> String {
    let v = r.to_amp_json().to_value();
    let data = &v["data"];
    let list = |name: &str, keys: &[&str]| -> String {
        let items = data[name].as_array().map(Vec::as_slice).unwrap_or_default();
        let one = |m: &Value| keys.iter().map(|k| m[*k].to_string()).collect::<Vec<_>>().join("#");
        items.iter().map(one).collect::<Vec<_>>().join(" ")
    };
    format!(
        "{} | {} | {}",
        data["answer_status"],
        list("memories", &["ref"]),
        list("evidence", &["episode", "seq"])
    )
}

/// `scale [--corpora <dir>] [--root <dir>] [--rows <n>] [--entities <n>] [--queries <n>] [--reuse] [--out <file>]`.
pub fn run(it: std::slice::Iter<'_, String>, usage: &str) -> Result<(), String> {
    let o = options(it, usage)?;
    if o.recall_only {
        return crate::scale_use::recall_only(&o);
    }
    let wiki = o.corpora.join("wiki");
    let (corpus, vec_file) = if o.rows > 100_000 {
        (wiki.join("corpus.jsonl"), wiki.join("c1m.f32"))
    } else {
        (wiki.join("corpus_100k.jsonl"), wiki.join("c100k.f32"))
    };
    let texts: Vec<String> = jsonl(&corpus)?
        .iter()
        .take(o.rows)
        .map(|r| r.get("text").and_then(Value::as_str).unwrap_or("-").to_string())
        .collect();
    let vecs = read_f32(&vec_file)?;
    if vecs.len() < texts.len() {
        return Err(format!("{}: {} vectors for {} rows", vec_file.display(), vecs.len(), texts.len()));
    }
    let vecs: Vec<Vec<f32>> = vecs.into_iter().take(texts.len()).collect();
    let embedder = agent_memory_testkit::load_embedder()?.ok_or("the model is required (AGENT_MEMORY_MODEL_DIR)")?;
    let mut out = format!(
        "# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)\n\n{} memories (Simple English Wikipedia sentences, real embeddings), load at start {}\n\n",
        texts.len(),
        crate::e2e::load_avg()
    );
    let marker = o.root.join(format!("built-{}-{}", texts.len(), o.entities));
    if !(o.reuse && marker.exists()) {
        build(&o, &texts, &vecs, embedder.as_ref(), &mut out)?;
    } else {
        out.push_str("- store reused from an earlier build\n");
    }
    let mut gates: Vec<(String, String, bool)> = Vec::new();

    // Cold code index: the store closed once (which writes its code snapshot, round 45), its files
    // dropped from the OS page cache, then a fresh backend; measured from the table (snapshot set
    // aside) and from the snapshot.
    {
        let eng = engine(&o.root, None)?;
        let store = eng.store(AGENT).map_err(|e| e.to_string())?.ok_or("no store")?;
        store.close().map_err(|e| e.to_string())?;
    }
    let files: Vec<PathBuf> = walk(&o.root);
    let snaps: Vec<PathBuf> = files
        .iter()
        .filter(|f| f.file_name().is_some_and(|n| n.to_string_lossy().starts_with("codes-")))
        .cloned()
        .collect();
    let cold = || -> Result<(Duration, usize, (usize, usize)), String> {
        let now = walk(&o.root);
        let dropped = (now.iter().filter(|f| agent_memory_platform::fadvise_dontneed(f)).count(), now.len());
        let eng = engine(&o.root, None)?;
        let store = eng.store(AGENT).map_err(|e| e.to_string())?.ok_or("no store")?;
        let t = Instant::now();
        let txn = store.read().map_err(|e| e.to_string())?;
        let space = txn.spaces().map_err(|e| e.to_string())?.into_iter().next().ok_or("no space")?;
        let ix = CodeIndex::load(&space, txn.as_ref()).map_err(|e| e.to_string())?;
        Ok((t.elapsed(), ix.len(), dropped))
    };
    let aside = |from: &PathBuf, to: &PathBuf| std::fs::rename(from, to).map_err(|e| e.to_string());
    for f in &snaps {
        aside(f, &f.with_extension("off"))?;
    }
    let from_table = cold();
    // The engine is gone (its closes done): a close may have written the file again, the same rows.
    for f in &snaps {
        if f.exists() {
            std::fs::remove_file(f.with_extension("off")).map_err(|e| e.to_string())?;
        } else {
            aside(&f.with_extension("off"), f)?;
        }
    }
    let (table_t, _, _) = from_table?;
    // The snapshot step must read the file: checked, not assumed.
    let db = files.iter().find(|f| f.ends_with("memory.db")).ok_or("no memory.db")?;
    let served = snaps.iter().any(|f| {
        let id = f.file_stem().and_then(|n| n.to_string_lossy().strip_prefix("codes-")?.parse().ok());
        id.is_some_and(|id| agent_memory_store_sqlite::code_snapshot::serves(db, id).unwrap_or(false))
    });
    let (built, n_codes, dropped) = cold()?;
    out.push_str(&format!(
        "- cold code index: {n_codes} codes read and indexed in {:.0} ms from the code snapshot (file used: {}), {:.0} ms from the table ({} of {} files dropped from the page cache first)\n",
        ms(built),
        if served { "yes" } else { "no" },
        ms(table_t),
        dropped.0,
        dropped.1
    ));
    gates.push((
        "code index after a cold open".into(),
        format!("{:.0} ms (<= 1,000)", ms(built)),
        ms(built) <= 1_000.0,
    ));
    let eng = engine(&o.root, None)?;
    let store = eng.store(AGENT).map_err(|e| e.to_string())?.ok_or("no store")?;

    // Recall@50 of the code path against exact cosine.
    let centre = embedder.space().code_center.clone();
    let space = space_of(embedder.as_ref());
    let flags = agent_memory_core::model::vectors::code_flags(Tier::Hot, Status::Active, false);
    let ix = CodeIndex::build(
        &space,
        vecs.iter()
            .enumerate()
            .map(|(i, v)| CodeRow {
                rid: VecRid(i as u64 + 1),
                code: centred_code(v, &centre),
                flags,
            })
            .collect(),
    );
    out.push_str("\n| recall@50 queries | k' | mean | worst 5 % |\n| --- | ---: | ---: | ---: |\n");
    let wq = read_f32(&wiki.join("queries.f32"))?;
    let nqv: Vec<Vec<f32>> = read_f32(&o.corpora.join("nq/queries.f32"))?.into_iter().take(1000).collect();
    for (name, qs) in [("held-out sentences", &wq), ("NQ questions", &nqv)] {
        if o.latency_only {
            break;
        }
        let r = code_recall(&vecs, qs, &ix, 50, CODE_CANDIDATES);
        out.push_str(&format!(
            "| {name} ({}) | {} | {:.4} | {:.4} |\n",
            r.queries,
            CODE_CANDIDATES * 50,
            r.mean,
            r.worst5
        ));
        gates.push((format!("recall@50, {name}"), format!("{:.4} (>= 0.95)", r.mean), r.mean >= 0.95));
    }
    drop(ix);

    // H16: the lexical generator, mixed and frequent-only questions.
    let nq = questions(&o)?;
    let f = MemoryFilter::current(i64::MAX / 4);
    let txn = store.read().map_err(|e| e.to_string())?;
    let st = txn.lexical_stats(LexIndex::Memories).map_err(|e| e.to_string())?;
    let threshold = ((0.02 * st.rows as f64) as u64).max(500);
    let mut frequent_only = Vec::new();
    for q in &nq {
        let terms = query_terms(q);
        let stems: Vec<String> = terms.iter().map(|t| t.stem.clone()).collect();
        let docs = txn.term_docs(LexIndex::Memories, &stems).map_err(|e| e.to_string())?;
        let kept: Vec<&str> = terms
            .iter()
            .zip(&docs)
            .filter(|(_, d)| **d > threshold)
            .map(|(t, _)| t.token.as_str())
            .collect();
        if !kept.is_empty() {
            frequent_only.push(kept.join(" "));
        }
    }
    out.push_str("\n| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |\n| --- | ---: | ---: | ---: | ---: |\n");
    for (name, qs, budget) in [
        ("mixed (NQ questions)", &nq, 70.0),
        ("frequent-only (their frequent terms)", &frequent_only, 25.0),
    ] {
        for q in qs.iter().take(5) {
            search(txn.as_ref(), &f, q, 50, &LexConfig::default()).map_err(|e| e.to_string())?;
        }
        let mut ds = Vec::with_capacity(qs.len());
        for q in qs.iter() {
            let t = Instant::now();
            search(txn.as_ref(), &f, q, 50, &LexConfig::default()).map_err(|e| e.to_string())?;
            ds.push(ms(t.elapsed()));
        }
        let (p50, p95, p99) = stats(ds);
        out.push_str(&format!("| {name} | {} | {p50:.1} | {p95:.1} | {p99:.1} |\n", qs.len()));
        gates.push((format!("H16 {name}"), format!("p95 {p95:.1} ms (<= {budget})"), p95 <= budget));
    }
    drop(txn);
    drop(store);
    drop(eng);

    // Recall through the engine: lexical and graph (no embedder), then full. "Warm" is a store in
    // use: its files are read once into the page cache first (the cold-index step above dropped
    // them), and the corpus's vectors leave the bench's memory.
    drop(vecs);
    let t = Instant::now();
    let mut warmed = 0u64;
    for f in &files {
        if let Ok(mut h) = std::fs::File::open(f) {
            warmed += std::io::copy(&mut h, &mut std::io::sink()).unwrap_or(0);
        }
    }
    out.push_str(&format!(
        "\n- warm-up: the store's files ({:.1} GB) read once in {:.0} s\n",
        warmed as f64 / 1e9,
        t.elapsed().as_secs_f64()
    ));
    out.push_str(&format!("\n{RECALL_HEAD}"));
    let mut answers = String::new();
    for (name, emb, budget) in [
        ("lexical + graph", None, 80.0),
        ("full (query embedded)", Some(embedder.clone()), 100.0),
    ] {
        let eng = engine_with(&o.root, emb, unchecked())?;
        // Memories only, also when an earlier run added the captured messages.
        let t = recalls(&eng, &nq, &serde_json::json!({"include": {"episodes": false}}))?;
        out.push_str(&t.rows(name));
        t.keep_answers(name, &mut answers);
        let p95 = stats(t.ms).1;
        gates.push((format!("recall, {name}"), format!("p95 {p95:.1} ms (<= {budget})"), p95 <= budget));
    }
    if o.messages > 0 {
        crate::scale_use::measure(&o, &texts, &nq, &embedder, &mut out, &mut gates, &mut answers)?;
    }
    if let Some(p) = &o.answers {
        std::fs::write(p, &answers).map_err(|e| e.to_string())?;
    }
    if !o.budgets.is_empty() {
        // Larger reader budgets (no gate): full recall rendered as text, with the context's size.
        out.push_str(
            "\n| full recall, render text | calls | p50 ms | p95 ms | p99 ms | mean reply bytes |\n| --- | ---: | ---: | ---: | ---: | ---: |\n",
        );
        for &(max_tokens, k) in &o.budgets {
            // A fresh engine per row, so no row finds the questions' vectors in the query cache.
            let eng = engine_with(&o.root, Some(embedder.clone()), unchecked())?;
            let extra = serde_json::json!({"render": "text", "max_tokens": max_tokens, "k": k});
            let ds = recalls(&eng, &nq, &extra)?.ms;
            let bytes = reply_bytes(&eng, &nq, &extra)?;
            let n = ds.len();
            let (p50, p95, p99) = stats(ds);
            out.push_str(&format!(
                "| {max_tokens} tokens, k {k} | {n} | {p50:.1} | {p95:.1} | {p99:.1} | {bytes:.0} |\n"
            ));
        }
    }
    out.push_str("\n| gate | measured | verdict |\n| --- | --- | --- |\n");
    for (g, m, ok) in &gates {
        out.push_str(&format!("| {g} | {m} | {} |\n", if *ok { "pass" } else { "FAIL (provisional)" }));
    }
    out.push_str(&format!("\nload at the end {}\n", crate::e2e::load_avg()));
    print!("{out}");
    if let Some(p) = &o.out {
        std::fs::write(p, &out).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Mean size in bytes of the recall reply (rendered context included) over the first 50 questions.
fn reply_bytes(eng: &Engine, qs: &[String], extra: &serde_json::Value) -> Result<f64, String> {
    let caller = Caller::agent(AGENT, "dev_scale");
    let mut input = extra.clone();
    let render = input
        .as_object_mut()
        .and_then(|m| m.remove("render"))
        .unwrap_or_else(|| "text".into());
    let mut total = 0usize;
    let qs = &qs[..qs.len().min(50)];
    for q in qs {
        input["query"] = q.as_str().into();
        let body = serde_json::json!({"meta": {"agent": AGENT, "render": render}, "input": input}).to_string();
        let r = eng.handle_json(&caller, "Recall", &body);
        if !r.ok() {
            return Err(format!("recall: {:?}", r.raw().error));
        }
        total += r.raw().data.as_ref().map_or(0, Vec::len);
    }
    Ok(total as f64 / qs.len().max(1) as f64)
}

/// Every file below `dir`.
pub(crate) fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_are_runs_of_capitalised_words_after_the_first() {
        assert_eq!(
            super::names("The Battle of Hastings was fought in East Sussex by William the Conqueror."),
            ["Battle", "Conqueror", "East Sussex", "Hastings", "William"]
        );
        assert_eq!(super::names("Paris is in France."), ["France"]);
    }
}
