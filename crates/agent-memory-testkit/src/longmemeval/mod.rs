//! The LongMemEval adapter (fixtures/external/longmemeval.md, plan E2): LongMemEval-S retrieval
//! through `Engine::handle`, in its P1a form. One agent store per question; every user turn (the
//! official retrieval unit) written with `remember` at its session's date on the virtual clock,
//! long turns split into memories of at most 2,000 bytes; the pipeline settled; then `recall` with
//! the question (`k` = 50) under the engine's configuration and the generator ablations, scored
//! with the official metrics at turn and session level. The fusion-weight calibration of
//! evaluation §4.2 (E2-3) sweeps its grid on the same stores.
//!
//! Embeddings come from a caching embedder ([`cache`]): the spike's precomputed granite vectors
//! (`spikes/lme-baseline`), checked against the real embedder first, and the real embedder for
//! every text the spike did not embed (chunks of long turns, redacted turns).

pub mod agent;
pub mod cache;
pub mod data;
pub mod episodes;
pub mod metrics;
pub mod report;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use agent_memory_core::ports::{Embedder, Purpose};

use crate::BackendKind;

/// What the bench's `longmemeval` subcommand runs.
#[derive(Debug, Clone)]
pub struct Options {
    /// The spike's data directory: `raw/lme/` (the dataset), `work/` and `emb/` (the cache).
    pub data: PathBuf,
    pub out: PathBuf,
    pub backend: BackendKind,
    pub model_dir: PathBuf,
    /// Use the spike's embeddings (else every text goes to the real embedder).
    pub cache: bool,
    /// At most this many questions (in dataset order), for smoke runs.
    pub limit: Option<usize>,
    /// Only these question ids.
    pub only: Vec<String>,
    pub workers: usize,
    /// SQLite: reuse stores a previous run settled (`<out>/stores/<id>/.ingested`).
    pub reuse: bool,
    /// Run the calibration grid (evaluation §4.2).
    pub grid: bool,
    /// The seed of the fit / confirm split.
    pub split_seed: u64,
    /// Threads of the real embedder's background pool (cache misses).
    pub embed_threads: usize,
    /// Extra table sources: stems of `<stem>.jsonl` / `<stem>.f32` written by an earlier run
    /// (`embedding_misses`), computed by the same real embedder.
    pub extra_emb: Vec<PathBuf>,
    /// Tag memories (`--no-tags`: the ablation that measures what the tags' tokens do to BM25).
    pub tags: bool,
    /// I1 recall levers: when non-empty the run is `hybrid` plus one condition per spec
    /// ([`agent::parse_tuning`]) and no grid.
    pub tune: Vec<String>,
    /// Capture every session as an episode (I2).
    pub episodes: bool,
    /// Replay extraction outputs recorded here (needs `episodes`).
    pub extract_cache: Option<PathBuf>,
    /// The prompt profile of those outputs.
    pub profile: agent_memory_extract::prompt::Profile,
    /// I3 levers of the engine, on by default (`--no-date-events`, `--no-supersede-extracted` give I2).
    pub date_events: bool,
    pub supersede_extracted: bool,
    /// `recall`'s `k` and token budget (50 and 8,000 in I1).
    pub k: u32,
    pub max_tokens: u32,
    /// The cross-encoder's directory (recall §3.7, round 28), for `--tune name:rr=N` conditions.
    pub rerank: Option<PathBuf>,
    /// Index aside keys (recall §3.1, round 31; `--no-aside-keys` turns them off).
    pub aside_keys: bool,
    /// The best cross-encoder's directory: with a bench deadline of 10 s it is the one used.
    pub rerank_best: Option<PathBuf>,
    /// The verifier's directory: recall then checks its answers (`recall.verify_on_read`), as a server
    /// with a verifier installed does. Without it the option is off.
    pub verifier: Option<PathBuf>,
}

/// The seed of the calibration split (E2-3), recorded with the run.
pub const SPLIT_SEED: u64 = 20_261_203;

/// The minimum cosine between the table's vectors and the real embedder's on the samples.
pub const PARITY_MIN: f64 = 0.9999;

/// The embedder a run uses, the cache when there is one, and what the report records about them.
type Loaded = (Arc<dyn Embedder>, Option<Arc<cache::CachingEmbedder>>, serde_json::Value);

/// Loads the embedder: the real one, wrapped by the cache when asked; checks parity first.
fn embedder(o: &Options) -> Result<Loaded, String> {
    let cfg = agent_memory_embed::EmbedConfig {
        model_dir: Some(o.model_dir.clone()),
        background_threads: o.embed_threads.max(1),
        ..Default::default()
    };
    let real: Arc<dyn Embedder> = Arc::new(agent_memory_embed::GraniteEmbedder::load(&cfg).map_err(|e| e.to_string())?);
    if !o.cache {
        return Ok((real, None, serde_json::json!({"cache": "off"})));
    }
    let w = |p: &str| o.data.join(p);
    let (tj, tf, qj, qf) = (
        w("work/turns.jsonl"),
        w("emb/turns.f32"),
        w("work/queries.jsonl"),
        w("emb/queries.f32"),
    );
    let dims = real.space().dims as usize;
    let extra: Vec<(PathBuf, PathBuf)> = o
        .extra_emb
        .iter()
        .map(|s| (s.with_extension("jsonl"), s.with_extension("f32")))
        .collect();
    let mut sources: Vec<(&Path, &Path)> = vec![(&tj, &tf), (&qj, &qf)];
    sources.extend(extra.iter().map(|(a, b)| (a.as_path(), b.as_path())));
    let table = cache::EmbeddingTable::load(&sources, dims)?;
    // Parity samples: every 499th turn row (about 200), the 64 longest turns within 2,000 bytes
    // (closest to the 512-token truncation), and every 10th question.
    let read = |p: &Path| -> Result<Vec<String>, String> {
        let text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                serde_json::from_str::<serde_json::Value>(l)
                    .map_err(|e| e.to_string())
                    .map(|v| v["text"].as_str().unwrap_or_default().to_string())
            })
            .collect()
    };
    let turns = read(&tj)?;
    let queries = read(&qj)?;
    let mut long: Vec<&String> = turns.iter().filter(|t| t.len() <= data::CHUNK_MAX).collect();
    long.sort_by_key(|t| std::cmp::Reverse(t.len()));
    let mut samples: Vec<(&str, Purpose)> = turns.iter().step_by(499).map(|t| (t.as_str(), Purpose::Document)).collect();
    samples.extend(long.iter().take(64).map(|t| (t.as_str(), Purpose::Document)));
    samples.extend(queries.iter().step_by(10).map(|t| (t.as_str(), Purpose::Query)));
    let t0 = Instant::now();
    let p = cache::parity(real.as_ref(), &table, &samples)?;
    eprintln!(
        "longmemeval: parity of the spike's vectors with the real embedder: n={} min cos {:.7} mean {:.7} ({:.1} s)",
        p.n,
        p.min_cos,
        p.mean_cos,
        t0.elapsed().as_secs_f64()
    );
    if p.min_cos < PARITY_MIN {
        return Err(format!(
            "the spike's embeddings differ from the real embedder (min cosine {:.6} < {PARITY_MIN} over {} samples, worst text {} bytes): \
             pooling or truncation mismatch; not mixing two spaces",
            p.min_cos, p.n, p.worst_bytes
        ));
    }
    let c = Arc::new(cache::CachingEmbedder::new(real, table));
    Ok((
        c.clone(),
        Some(c),
        serde_json::json!({"cache": "on", "parity": p.to_json(), "parity_min_required": PARITY_MIN}),
    ))
}

fn load_verifier(dir: &Path) -> Result<Arc<dyn agent_memory_core::ports::Verifier>, String> {
    let quant = agent_memory_embed::WeightQuant::VERIFIER.or_env();
    let v = agent_memory_embed::verifier::BertVerifier::load(dir, 160, 1, quant).map_err(|e| e.to_string())?;
    Ok(Arc::new(v))
}

/// The calibration's split (evaluation §4.2), stratified by question type: within each type the
/// sorted ids are shuffled by [`split`]'s generator (restarted from the seed) and the first half
/// (rounded down) fits, so every subset of the macro objective is in both halves.
// SPEC: evaluation §4.2 asks for "a seeded half" without saying whether it is stratified; the plain
// seeded half (seed 20261203) put all five scored single-session-assistant questions in the
// confirming half, so the fit objective would miss a subset. The adapter stratifies by type and
// reports the plain half next to it.
pub fn split_by_type(scored: &[(String, String)], seed: u64) -> (Vec<String>, Vec<String>) {
    let mut types: Vec<&str> = scored.iter().map(|(_, t)| t.as_str()).collect();
    types.sort_unstable();
    types.dedup();
    let (mut fit, mut confirm) = (Vec::new(), Vec::new());
    for t in types {
        let ids: Vec<String> = scored.iter().filter(|(_, x)| x == t).map(|(i, _)| i.clone()).collect();
        let (f, c) = split(&ids, seed);
        fit.extend(f);
        confirm.extend(c);
    }
    (fit, confirm)
}

/// The seeded fit / confirm split of the scored questions (evaluation §4.2): the sorted ids
/// shuffled by a splitmix64 Fisher-Yates; the first half (rounded down) fits.
pub fn split(scored_ids: &[String], seed: u64) -> (Vec<String>, Vec<String>) {
    let mut ids = scored_ids.to_vec();
    ids.sort();
    let mut state = seed;
    let mut next = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    for i in (1..ids.len()).rev() {
        let j = (next() % (i as u64 + 1)) as usize;
        ids.swap(i, j);
    }
    let half = ids.len() / 2;
    let confirm = ids.split_off(half);
    (ids, confirm)
}

/// Runs the adapter; writes the rankings, the per-question records and the report under `out`.
pub fn run(o: &Options) -> Result<report::Summary, String> {
    std::fs::create_dir_all(&o.out).map_err(|e| format!("{}: {e}", o.out.display()))?;
    let t0 = Instant::now();
    let (mut questions, check) = data::load(&o.data)?;
    eprintln!(
        "longmemeval: {} questions loaded in {:.1} s ({} bytes, blake3 {}, pinned: {})",
        questions.len(),
        t0.elapsed().as_secs_f64(),
        check.bytes,
        &check.blake3[..16],
        check.pinned
    );
    if !o.only.is_empty() {
        questions.retain(|q| o.only.contains(&q.id));
    }
    if let Some(n) = o.limit {
        questions.truncate(n);
    }
    let (emb, cache, emb_info) = embedder(o)?;
    let reranker: Option<Arc<dyn agent_memory_core::ports::Reranker>> = match &o.rerank {
        Some(d) => Some(Arc::new(
            agent_memory_embed::rerank::BertReranker::load(d, 256, 2).map_err(|e| e.to_string())?,
        )),
        None => None,
    };
    let reranker_best: Option<Arc<dyn agent_memory_core::ports::Reranker>> = match &o.rerank_best {
        Some(d) => Some(Arc::new(
            agent_memory_embed::rerank::BertReranker::load(d, 256, 2).map_err(|e| e.to_string())?,
        )),
        None => None,
    };
    let conditions = if o.tune.is_empty() {
        agent::conditions()
    } else {
        agent::tuned_conditions(&o.tune)?
    };
    let grid = if o.grid { agent::grid() } else { vec![] };
    let stores = o.out.join("stores");
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<Result<agent::QResult, String>>>> = Mutex::new((0..questions.len()).map(|_| None).collect());
    let progress = Mutex::new((0usize, Instant::now()));
    let log = Mutex::new(std::fs::File::create(o.out.join("per_question.jsonl")).map_err(|e| format!("per_question.jsonl: {e}"))?);
    let wall = Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..o.workers.max(1) {
            scope.spawn(|| {
                // One verifier per worker: a verifier answers one call at a time, and a recall that
                // would have to wait for it goes on without it.
                let verifier = match o.verifier.as_deref().map(load_verifier).transpose() {
                    Ok(v) => v,
                    Err(e) => return eprintln!("longmemeval: {e}"),
                };
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= questions.len() {
                        break;
                    }
                    let settings = agent::Settings {
                        backend: o.backend,
                        stores: &stores,
                        reuse: o.reuse,
                        embedder: emb.clone(),
                        conditions: &conditions,
                        grid: &grid,
                        tags: o.tags,
                        episodes: o.episodes,
                        extract_cache: o.extract_cache.as_deref(),
                        profile: o.profile,
                        date_events: o.date_events,
                        supersede_extracted: o.supersede_extracted,
                        k: o.k,
                        max_tokens: o.max_tokens,
                        reranker: reranker.clone(),
                        reranker_best: reranker_best.clone(),
                        aside_keys: o.aside_keys,
                        verifier: verifier.clone(),
                    };
                    let r = agent::run(&questions[i], &settings);
                    if let Ok(r) = &r {
                        if let Ok(mut f) = log.lock() {
                            use std::io::Write;
                            let _ = writeln!(f, "{}", r.record);
                        }
                    }
                    if let Err(e) = &r {
                        eprintln!("longmemeval: {e}");
                    }
                    if let Ok(mut res) = results.lock() {
                        res[i] = Some(r);
                    }
                    if let Ok(mut p) = progress.lock() {
                        p.0 += 1;
                        if p.0 % 25 == 0 || p.0 == questions.len() {
                            eprintln!(
                                "longmemeval: {}/{} questions, {:.0} s",
                                p.0,
                                questions.len(),
                                p.1.elapsed().as_secs_f64()
                            );
                        }
                    }
                }
            });
        }
    });
    let wall_s = wall.elapsed().as_secs_f64();
    let results: Vec<Result<agent::QResult, String>> = results
        .into_inner()
        .map_err(|_| "a worker panicked")?
        .into_iter()
        .map(|r| r.unwrap_or_else(|| Err("not run".into())))
        .collect();
    let failed: Vec<String> = results.iter().filter_map(|r| r.as_ref().err().cloned()).collect();
    if !failed.is_empty() {
        return Err(format!("{} questions failed; first: {}", failed.len(), failed[0]));
    }
    let results: Vec<agent::QResult> = results.into_iter().collect::<Result<_, _>>()?;
    if let Some(c) = &cache {
        let n = c.save_misses(&o.out.join("embedding_misses"))?;
        eprintln!("longmemeval: {n} texts embedded by the real embedder saved to embedding_misses.jsonl/.f32");
    }
    let ctx = report::Context {
        options: o,
        questions: &questions,
        results: &results,
        conditions: &conditions,
        grid: &grid,
        check: &check,
        embedder: emb_info,
        cache_stats: cache.as_ref().map(|c| c.stats_json()),
        wall_s,
    };
    report::write(&ctx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_split_is_seeded_and_halves_the_ids() {
        let ids: Vec<String> = (0..419).map(|i| format!("q{i:03}")).collect();
        let (fit, confirm) = split(&ids, SPLIT_SEED);
        assert_eq!((fit.len(), confirm.len()), (209, 210));
        let mut all: Vec<String> = fit.iter().chain(&confirm).cloned().collect();
        all.sort();
        assert_eq!(all, ids);
        let mut shuffled = ids.clone();
        shuffled.reverse();
        assert_eq!(split(&shuffled, SPLIT_SEED).0, fit, "the order of the input does not matter");
        assert_ne!(split(&ids, SPLIT_SEED + 1).0, fit);
        let typed: Vec<(String, String)> = ids.iter().enumerate().map(|(i, id)| (id.clone(), format!("t{}", i % 3))).collect();
        let (f, c) = split_by_type(&typed, SPLIT_SEED);
        assert_eq!(f.len() + c.len(), 419);
        for t in ["t0", "t1", "t2"] {
            let n = typed.iter().filter(|x| x.1 == t).count();
            let nf = typed.iter().filter(|x| x.1 == t && f.contains(&x.0)).count();
            assert_eq!(nf, n / 2, "every type is halved");
        }
    }

    #[test]
    fn tuning_specs_parse() {
        let (n, t) = agent::parse_tuning("best:tw=1.5,av=2,nb=3@0.5,cap=2").unwrap();
        assert_eq!(n, "best");
        assert_eq!((t.temporal.window, t.advice.vector_scale, t.neighbours.top), (1.5, 2.0, 3));
        assert_eq!(
            t.diversity,
            agent_memory_core::read::recall::tuning::Diversity::SessionCap { cap: 2 }
        );
        assert!(agent::parse_tuning("x:bogus=1").is_err());
        // An empty spec is the engine's defaults (round 25: the advice weight on; round 47: the time
        // window and the deep vector list); `av=1,tw=0,vd=0,vx=0` turns them all off.
        assert_eq!(
            agent::parse_tuning("dflt:").unwrap().1,
            agent_memory_core::engine::EngineConfig::default().tuning
        );
        assert_eq!(agent::parse_tuning("off:av=1,tw=0,vd=0,vx=0").unwrap().1, Default::default());
        assert_eq!(agent::parse_tuning("vd:vd=120").unwrap().1.vector_depth, 120);
    }

    #[test]
    fn the_grid_has_250_settings_and_e1s_weights() {
        let g = agent::grid();
        assert_eq!(g.len(), 251);
        assert_eq!(g.last(), Some(&agent_memory_core::read::recall::rank::E1_FUSION));
        assert!(
            g.contains(&agent_memory_core::read::recall::rank::FusionConfig::default()),
            "the calibrated defaults are a grid point"
        );
    }
}
