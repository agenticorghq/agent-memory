//! Memora long-term memory benchmark adapter (ACL 2026, arXiv:2604.20006, Apache-2.0).
//!
//! Protocol:
//! - One isolated SQLite agent store per `(period, persona)` (`memora-<period>-<persona>`).
//! - Every `user_agent` turn from every session is ingested in chronological session order via
//!   `Remember` (`MemoryKind::Fact` or `MemoryKind::Event`) on a monotonic `VirtualClock` using
//!   `session.date`, chunked to <= 2,000 bytes and tagged with an opaque blake3 session tag
//!   (`mems:<16 letters>`) so BM25 cannot leak ground-truth session IDs.
//! - After settling embeddings and FTS5, each evaluation question (`remembering`, `reasoning`,
//!   `recommending`) is queried in two modes:
//!   1. **Default Recall** (`k = 20`, `max_tokens = 1,000`, verifier on when configured).
//!   2. **Reader Recall** (`k = 50`, `max_tokens = 8,000`, verifier on or unverified `k = 200`).
//! - Computes retrieval-level **MPA** (memory presence accuracy), **FAA** (forgetting absence
//!   accuracy), and **Retrieval FAMA** (`max(0, MPA - lambda * (1 - FAA))` per paper §4.2, scaled
//!   to `[0, 100]`) directly from each question's ground-truth `memory_evidence` and
//!   `forgetting_evidence` (zero paid LLM API calls). Retrieval FAMA is reported separately from
//!   Memora Table 3's end-to-end LLM-judged QA FAMA.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::{distill, PipelineControl};
use agent_memory_core::ports::{Embedder, MemoryCurator, SeqIds, Verifier, VirtualClock};
use agent_memory_core::proto::time::ms_timestamp;
use agent_memory_core::proto::v1::{
    capture_event, AgentCreateInput, AgentCreateRequest, CaptureEvent, CaptureInput, CaptureRequest, CapturedMessage,
    EpisodeEvent, MemoryKind, RecallInput, RecallRequest, RecallResponse, RememberInput, RememberRequest, RequestMeta,
    Session as WireSession, Trust,
};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_embed::curator::{LocalSlmCurator, DEFAULT_MAX_NEW_TOKENS};
use agent_memory_embed::managed_verifier::ManagedVerifier;
use agent_memory_embed::quant::WeightQuant;
use agent_memory_embed::{EmbedConfig, GraniteEmbedder};
use agent_memory_store_sqlite::{Durability, SqliteBackend, SqliteConfig};
use prost::Message;
use serde_json::{Value, json};

pub mod dataset;
pub use dataset::{
    fama_formula, load_personas, score_retrieval_fama, EvidenceItem, MemoraQuestion, MemoraTurn, PersonaRun,
};
use dataset::{ndcg_at_u64, percentiles, sess_tag, split_utf8};

const MAX_CHUNK_BYTES: usize = 2_000;
const SETTLE_DEADLINE: Duration = Duration::from_secs(1_800);

/// How sessions are ingested into `agent-memory` before querying.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IngestMode {
    /// Main mode: `Capture` full sessions and run background learning (`curator` distillation)
    /// plus background comparison (`verifier` + `curator` consolidation), waiting until all
    /// background work finishes before querying.
    Learn,
    /// Secondary baseline: save raw user turns directly via `Remember`.
    Raw,
}

impl IngestMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Learn => "learn",
            Self::Raw => "raw",
        }
    }
}

/// CLI options for `agent-memory-bench memora`.
#[derive(Debug, Clone)]
pub struct Options {
    pub data: PathBuf,
    pub out: PathBuf,
    pub periods: Vec<String>,
    pub model_dir: PathBuf,
    pub verifier_dir: Option<PathBuf>,
    pub deep_verifier_dir: Option<PathBuf>,
    pub curator_dir: Option<PathBuf>,
    pub curator_threads: usize,
    pub mode: IngestMode,
    pub compare_on_ingest: bool,
    pub limit_personas: Option<usize>,
    pub workers: usize,
    pub embed_threads: usize,
    pub reuse: bool,
    pub default_k: u32,
    pub default_max_tokens: u32,
    pub reader_k: u32,
    pub reader_max_tokens: u32,
}

#[derive(Debug, Default, Clone)]
struct TaskStats {
    questions: usize,
    def_fama_sum: f64,
    def_mpa_sum: f64,
    def_faa_sum: f64,
    def_faa_n: usize,
    def_abstained: usize,
    rdr_fama_sum: f64,
    rdr_mpa_sum: f64,
    rdr_faa_sum: f64,
    rdr_faa_n: usize,
    rdr_ndcg10_sum: f64,
    rdr_ndcg_n: usize,
}

impl TaskStats {
    fn merge(&mut self, o: &TaskStats) {
        self.questions += o.questions;
        self.def_fama_sum += o.def_fama_sum;
        self.def_mpa_sum += o.def_mpa_sum;
        self.def_faa_sum += o.def_faa_sum;
        self.def_faa_n += o.def_faa_n;
        self.def_abstained += o.def_abstained;
        self.rdr_fama_sum += o.rdr_fama_sum;
        self.rdr_mpa_sum += o.rdr_mpa_sum;
        self.rdr_faa_sum += o.rdr_faa_sum;
        self.rdr_faa_n += o.rdr_faa_n;
        self.rdr_ndcg10_sum += o.rdr_ndcg10_sum;
        self.rdr_ndcg_n += o.rdr_ndcg_n;
    }

    fn to_json(&self) -> Value {
        let pct = |s: f64, n: usize| if n == 0 { 0.0 } else { s * 100.0 / n as f64 };
        json!({
            "questions": self.questions,
            "default_recall": {
                "retrieval_fama": pct(self.def_fama_sum, self.questions),
                "mpa_pct": pct(self.def_mpa_sum, self.questions),
                "faa_pct": pct(self.def_faa_sum, self.def_faa_n),
                "abstain_pct": pct(self.def_abstained as f64, self.questions),
            },
            "reader_recall": {
                "retrieval_fama": pct(self.rdr_fama_sum, self.questions),
                "mpa_pct": pct(self.rdr_mpa_sum, self.questions),
                "faa_pct": pct(self.rdr_faa_sum, self.rdr_faa_n),
                "ndcg10": if self.rdr_ndcg_n == 0 { 0.0 } else { self.rdr_ndcg10_sum / self.rdr_ndcg_n as f64 },
            }
        })
    }
}

struct PersonaResult {
    period: String,
    persona: String,
    sessions: usize,
    turns: usize,
    remembers: usize,
    ingest_ms: f64,
    settle_ms: f64,
    def_lat_ms: Vec<f64>,
    rdr_lat_ms: Vec<f64>,
    by_task: BTreeMap<String, TaskStats>,
    per_q_lines: Vec<String>,
}

/// Runs the Memora retrieval-level FAMA evaluation and writes `summary.json`,
/// `per_question.jsonl`, and `report.md` into `o.out`.
pub fn run(o: &Options) -> Result<String, String> {
    if o.mode == IngestMode::Learn && o.curator_dir.is_none() {
        return Err("memora --mode learn requires --curator <dir> for background learning".into());
    }
    std::fs::create_dir_all(&o.out).map_err(|e| format!("{}: {e}", o.out.display()))?;
    let runs = load_personas(&o.data, &o.periods, o.limit_personas)?;
    if runs.is_empty() {
        return Err(format!("no Memora personas found under {} for {:?}", o.data.display(), o.periods));
    }
    eprintln!(
        "memora: loaded {} persona-period runs across {:?} (mode={}, compare_on_ingest={})",
        runs.len(),
        o.periods,
        o.mode.as_str(),
        o.mode == IngestMode::Learn || o.compare_on_ingest
    );
    let embedder = load_embedder(&o.model_dir, o.embed_threads)?;
    let curator = load_curator(o)?;
    let stores = o.out.join("stores");
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<Result<PersonaResult, String>>>> = Mutex::new((0..runs.len()).map(|_| None).collect());
    let wall = Instant::now();

    std::thread::scope(|scope| {
        for _ in 0..o.workers.max(1) {
            scope.spawn(|| {
                let verifier = match load_verifier(o) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("memora: verifier load failed: {e}");
                        return;
                    }
                };
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= runs.len() {
                        break;
                    }
                    let pr = &runs[i];
                    let res = run_persona(pr, o, &stores, embedder.clone(), verifier.clone(), curator.clone());
                    if let Ok(ref r) = res {
                        eprintln!(
                            "memora: [{}/{}] {}/{} sess={} turns={} rem={} ingest={:.1}s settle={:.1}s",
                            i + 1,
                            runs.len(),
                            r.period,
                            r.persona,
                            r.sessions,
                            r.turns,
                            r.remembers,
                            r.ingest_ms / 1e3,
                            r.settle_ms / 1e3,
                        );
                    }
                    results.lock().unwrap()[i] = Some(res);
                }
            });
        }
    });

    let wall_s = wall.elapsed().as_secs_f64();
    let mut done = Vec::with_capacity(runs.len());
    for (i, slot) in results.into_inner().unwrap().into_iter().enumerate() {
        match slot {
            Some(Ok(r)) => done.push(r),
            Some(Err(e)) => return Err(format!("memora {}/{}: {e}", runs[i].period, runs[i].persona)),
            None => return Err(format!("memora {}/{} did not run", runs[i].period, runs[i].persona)),
        }
    }

    let mut per_q = std::fs::File::create(o.out.join("per_question.jsonl")).map_err(|e| format!("per_question.jsonl: {e}"))?;
    let mut by_period: BTreeMap<String, BTreeMap<String, TaskStats>> = BTreeMap::new();
    let mut period_meta: BTreeMap<String, (usize, usize, usize, f64, f64, Vec<f64>, Vec<f64>)> = BTreeMap::new();
    for r in &done {
        for line in &r.per_q_lines {
            writeln!(per_q, "{line}").map_err(|e| format!("write per_question.jsonl: {e}"))?;
        }
        let tasks = by_period.entry(r.period.clone()).or_default();
        for (tt, st) in &r.by_task {
            tasks.entry(tt.clone()).or_default().merge(st);
        }
        let m = period_meta.entry(r.period.clone()).or_default();
        m.0 += 1;
        m.1 += r.sessions;
        m.2 += r.turns;
        m.3 += r.ingest_ms;
        m.4 += r.settle_ms;
        m.5.extend_from_slice(&r.def_lat_ms);
        m.6.extend_from_slice(&r.rdr_lat_ms);
    }

    let mut periods_json = serde_json::Map::new();
    let mut md = String::new();
    md.push_str("# Memora Retrieval-Level FAMA Evaluation\n\n");
    md.push_str(&format!(
        "- Wall time: {:.1} s | Runs: {} | Default Recall: k={}, max_tokens={} | Reader Recall: k={}, max_tokens={}\n",
        wall_s,
        done.len(),
        o.default_k,
        o.default_max_tokens,
        o.reader_k,
        o.reader_max_tokens
    ));
    let compare_on_ingest = o.mode == IngestMode::Learn || o.compare_on_ingest;
    md.push_str(&format!(
        "- Mode: `{}` (compare_on_ingest={}) | Verifier: {} | Deep Verifier: {} | Curator: {}\n\n",
        o.mode.as_str(),
        compare_on_ingest,
        o.verifier_dir.as_ref().map_or("off".to_string(), |p| p.display().to_string()),
        o.deep_verifier_dir.as_ref().map_or("off".to_string(), |p| p.display().to_string()),
        o.curator_dir.as_ref().map_or("off".to_string(), |p| p.display().to_string())
    ));

    for (period, tasks) in &by_period {
        let (n_p, n_s, n_t, ing_ms, set_ms, def_l, rdr_l) = &period_meta[period];
        let (def_p50, def_p95) = percentiles(def_l);
        let (rdr_p50, rdr_p95) = percentiles(rdr_l);
        let mut tasks_json = serde_json::Map::new();
        for (tt, st) in tasks {
            tasks_json.insert(tt.clone(), st.to_json());
        }
        periods_json.insert(
            period.clone(),
            json!({
                "personas": n_p,
                "sessions": n_s,
                "user_turns": n_t,
                "ingest_total_s": ing_ms / 1e3,
                "settle_total_s": set_ms / 1e3,
                "default_recall_p50_ms": def_p50,
                "default_recall_p95_ms": def_p95,
                "reader_recall_p50_ms": rdr_p50,
                "reader_recall_p95_ms": rdr_p95,
                "by_task": tasks_json,
            }),
        );

        let pct = |s: f64, n: usize| if n == 0 { 0.0 } else { s * 100.0 / n as f64 };
        md.push_str(&format!(
            "## Period `{period}` ({n_p} personas, {n_s} sessions, {n_t} user turns, ingest {:.1}s, settle {:.1}s)\n",
            ing_ms / 1e3,
            set_ms / 1e3
        ));
        md.push_str(&format!(
            "- Latency p50/p95: Default **{:.1} / {:.1} ms** | Reader **{:.1} / {:.1} ms**\n\n",
            def_p50, def_p95, rdr_p50, rdr_p95
        ));
        md.push_str("| Task | Qs | Def FAMA | Def MPA% | Def FAA% | Def Abstain% | Rdr FAMA | Rdr MPA% | Rdr FAA% | Rdr NDCG@10 |\n");
        md.push_str("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n");
        for tt in ["remembering", "recommending", "reasoning"] {
            if let Some(st) = tasks.get(tt) {
                let ndcg = if st.rdr_ndcg_n == 0 { 0.0 } else { st.rdr_ndcg10_sum / st.rdr_ndcg_n as f64 };
                md.push_str(&format!(
                    "| {tt} | {} | {:.2} | {:.1} | {:.1} | {:.1} | {:.2} | {:.1} | {:.1} | {:.3} |\n",
                    st.questions,
                    pct(st.def_fama_sum, st.questions),
                    pct(st.def_mpa_sum, st.questions),
                    pct(st.def_faa_sum, st.def_faa_n),
                    pct(st.def_abstained as f64, st.questions),
                    pct(st.rdr_fama_sum, st.questions),
                    pct(st.rdr_mpa_sum, st.questions),
                    pct(st.rdr_faa_sum, st.rdr_faa_n),
                    ndcg,
                ));
            }
        }
        md.push('\n');
    }

    let summary = json!({
        "benchmark": "Memora",
        "mode": o.mode.as_str(),
        "compare_on_ingest": compare_on_ingest,
        "wall_s": wall_s,
        "default_k": o.default_k,
        "default_max_tokens": o.default_max_tokens,
        "reader_k": o.reader_k,
        "reader_max_tokens": o.reader_max_tokens,
        "verifier": o.verifier_dir.as_ref().map(|p| p.display().to_string()),
        "deep_verifier": o.deep_verifier_dir.as_ref().map(|p| p.display().to_string()),
        "curator": o.curator_dir.as_ref().map(|p| p.display().to_string()),
        "periods": periods_json,
    });
    std::fs::write(
        o.out.join("summary.json"),
        serde_json::to_string_pretty(&summary).unwrap_or_default() + "\n",
    )
    .map_err(|e| format!("summary.json: {e}"))?;
    std::fs::write(o.out.join("report.md"), &md).map_err(|e| format!("report.md: {e}"))?;
    Ok(md)
}

fn load_embedder(model_dir: &Path, threads: usize) -> Result<Arc<dyn Embedder>, String> {
    let cfg = EmbedConfig {
        model_dir: Some(model_dir.to_path_buf()),
        query_threads: threads,
        background_threads: threads,
        ..EmbedConfig::default()
    };
    let emb = GraniteEmbedder::load(&cfg).map_err(|e| format!("load embedder {}: {e}", model_dir.display()))?;
    Ok(Arc::new(emb))
}

fn load_verifier(o: &Options) -> Result<Option<Arc<dyn Verifier>>, String> {
    let Some(dir) = &o.verifier_dir else {
        return Ok(None);
    };
    let mut mv = ManagedVerifier::open(dir.clone(), 160, 2, WeightQuant::default(), Duration::ZERO)
        .map_err(|e| format!("load verifier {}: {e}", dir.display()))?;
    if let Some(deep_dir) = &o.deep_verifier_dir {
        let deep = ManagedVerifier::open_deep(deep_dir.clone(), o.model_dir.clone(), 2, WeightQuant::default(), Duration::ZERO)
            .map_err(|e| format!("load deep verifier {}: {e}", deep_dir.display()))?;
        mv = mv.with_second(deep);
    }
    Ok(Some(Arc::new(mv)))
}

fn load_curator(o: &Options) -> Result<Option<Arc<dyn MemoryCurator>>, String> {
    let Some(dir) = &o.curator_dir else {
        return Ok(None);
    };
    let c = LocalSlmCurator::load(dir, DEFAULT_MAX_NEW_TOKENS, o.curator_threads.max(1))
        .map_err(|e| format!("load curator {}: {e}", dir.display()))?;
    Ok(Some(Arc::new(c)))
}

fn run_persona(
    pr: &PersonaRun,
    o: &Options,
    stores: &Path,
    embedder: Arc<dyn Embedder>,
    verifier: Option<Arc<dyn Verifier>>,
    curator: Option<Arc<dyn MemoryCurator>>,
) -> Result<PersonaResult, String> {
    let compare_on_ingest = o.mode == IngestMode::Learn || o.compare_on_ingest;
    let agent = format!("memora-{}-{}-{}", o.mode.as_str(), pr.period, pr.persona);
    let root = stores.join(o.mode.as_str()).join(&pr.period).join(&pr.persona);
    let marker = root.join(".ingested");
    let reused = o.reuse && marker.is_file();
    if !reused && root.exists() {
        std::fs::remove_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    }
    let mut scfg = SqliteConfig::new(root);
    scfg.durability = Durability::Normal;
    let backend = Arc::new(SqliteBackend::open(scfg).map_err(|e| e.to_string())?);
    let clock = Arc::new(VirtualClock::new(0));
    let seed = agent
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    let cfg = EngineConfig {
        commit_threads: 2,
        max_open_stores: 4,
        extract_jobs: o.mode == IngestMode::Learn,
        check_saved_facts: o.mode == IngestMode::Raw && o.compare_on_ingest && curator.is_some(),
        recall: agent_memory_core::config::RecallConfig {
            deadline_ms: 10_000,
            verify_on_read: verifier.is_some(),
            ..Default::default()
        },
        ..EngineConfig::default()
    };
    let mut engine = Engine::open(cfg, backend, clock.clone(), Arc::new(SeqIds::new(seed))).with_embedder(embedder);
    if compare_on_ingest {
        if let Some(v) = verifier.clone() {
            engine = engine.with_verifier(v);
        }
        if let Some(c) = curator.clone() {
            engine = engine.with_curator(c);
        }
    }
    let admin = Caller::admin("adm_memora");
    let user = Caller::agent(agent.clone(), format!("dev_{agent}"));
    let mut tag_to_sid: HashMap<String, u64> = HashMap::new();
    for t in &pr.turns {
        tag_to_sid.insert(sess_tag(t.session_id), t.session_id);
    }

    let mut last_at = 1_748_736_000_000i64; // 2025-06-01T00:00:00Z
    let mut remembers = 0usize;
    let (mut ingest_ms, mut settle_ms) = (0.0, 0.0);
    if !reused {
        let t0 = Instant::now();
        let create = AgentCreateRequest {
            meta: Some(RequestMeta::default()),
            input: Some(AgentCreateInput {
                agent_id: Some(agent.clone()),
                display_name: format!("Memora {} {}", pr.period, pr.persona),
                ..Default::default()
            }),
        };
        let r = engine.handle(&admin, "AgentCreate", &create.encode_to_vec());
        if !r.ok() {
            return Err(format!("{agent}: AgentCreate failed: {:?}", r.raw().error));
        }
        match o.mode {
            IngestMode::Learn => {
                let mut idx = 0;
                while idx < pr.turns.len() {
                    let sid = pr.turns[idx].session_id;
                    let date_ms = pr.turns[idx].date_ms;
                    let mut msgs = Vec::new();
                    while idx < pr.turns.len() && pr.turns[idx].session_id == sid {
                        let t = &pr.turns[idx];
                        if msgs.len() < 200 {
                            msgs.push(CapturedMessage {
                                role: t.role.clone(),
                                text: t.text.clone(),
                                ..Default::default()
                            });
                        }
                        idx += 1;
                    }
                    if msgs.is_empty() {
                        continue;
                    }
                    let at = date_ms.max(last_at + 1);
                    last_at = at;
                    clock.set(at)?;
                    let req = CaptureRequest {
                        meta: Some(RequestMeta {
                            agent: agent.clone(),
                            session: Some(WireSession {
                                id: sess_tag(sid),
                                ..Default::default()
                            }),
                            content_trust: Some(Trust::Person as i32),
                            ..Default::default()
                        }),
                        input: Some(CaptureInput {
                            events: vec![CaptureEvent {
                                at: Some(ms_timestamp(at)),
                                event: Some(capture_event::Event::Episode(EpisodeEvent { messages: msgs })),
                            }],
                            hook: None,
                        }),
                    };
                    let reply = engine.handle(&user, "Capture", &req.encode_to_vec());
                    if !reply.ok() {
                        return Err(format!("{agent}: Capture session {sid} failed: {:?}", reply.raw().error));
                    }
                    remembers += 1;
                    let ts = Instant::now();
                    while distill::distill_pending(&engine, &agent).map_err(|e| format!("{agent}: distill: {e}"))? > 0 {}
                    let rep = engine
                        .drain(Some(&agent), Instant::now() + SETTLE_DEADLINE)
                        .map_err(|e| format!("{agent}: settle: {e}"))?;
                    settle_ms += ts.elapsed().as_secs_f64() * 1e3;
                    if !rep.pending.is_empty() {
                        return Err(format!("{agent}: pending after session {sid} settle: {:?}", rep.pending));
                    }
                }
                ingest_ms = (t0.elapsed().as_secs_f64() * 1e3 - settle_ms).max(0.0);
                // Advance past FEW_WORDS_WAIT_MS (1h) so any deferred short episodes also finish.
                last_at += 3_600_000;
                clock.set(last_at)?;
                let ts = Instant::now();
                while distill::distill_pending(&engine, &agent).map_err(|e| format!("{agent}: final distill: {e}"))? > 0 {}
                let rep = engine
                    .drain(Some(&agent), Instant::now() + SETTLE_DEADLINE)
                    .map_err(|e| format!("{agent}: final settle: {e}"))?;
                settle_ms += ts.elapsed().as_secs_f64() * 1e3;
                if !rep.pending.is_empty() {
                    return Err(format!("{agent}: pending after final settle: {:?}", rep.pending));
                }
            }
            IngestMode::Raw => {
                for t in &pr.turns {
                    if t.role != "user" {
                        continue;
                    }
                    let chunks = split_utf8(t.text.trim(), MAX_CHUNK_BYTES);
                    let tag = sess_tag(t.session_id);
                    for chunk in chunks {
                        if chunk.len() < 8 {
                            continue;
                        }
                        let at = (t.date_ms + (t.turn_num as i64) * 1_000).max(last_at + 1);
                        last_at = at;
                        clock.set(at)?;
                        let req = RememberRequest {
                            meta: Some(RequestMeta {
                                agent: agent.clone(),
                                session: Some(WireSession {
                                    id: format!("memora-s-{}", t.session_id),
                                    ..Default::default()
                                }),
                                content_trust: Some(Trust::Person as i32),
                                ..Default::default()
                            }),
                            input: Some(RememberInput {
                                text: chunk,
                                kind: Some(MemoryKind::Event as i32),
                                valid_from: Some(ms_timestamp(at)),
                                tags: vec![tag.clone()],
                                ..Default::default()
                            }),
                        };
                        let reply = engine.handle(&admin, "Remember", &req.encode_to_vec());
                        if reply.ok() {
                            remembers += 1;
                        }
                    }
                }
                ingest_ms = t0.elapsed().as_secs_f64() * 1e3;
                let t1 = Instant::now();
                let rep = engine
                    .drain(Some(&agent), Instant::now() + SETTLE_DEADLINE)
                    .map_err(|e| format!("{agent}: settle: {e}"))?;
                settle_ms = t1.elapsed().as_secs_f64() * 1e3;
                if !rep.pending.is_empty() {
                    return Err(format!("{agent}: pending after settle: {:?}", rep.pending));
                }
            }
        }
        std::fs::write(&marker, format!("{remembers}\n")).map_err(|e| format!("{}: {e}", marker.display()))?;
    } else if let Some(last) = pr.turns.last() {
        last_at = last.date_ms.max(last_at);
    }

    if !compare_on_ingest {
        if let Some(v) = verifier {
            engine = engine.with_verifier(v);
        }
    }
    let mut by_task: BTreeMap<String, TaskStats> = BTreeMap::new();
    let mut def_lat_ms = Vec::with_capacity(pr.questions.len());
    let mut rdr_lat_ms = Vec::with_capacity(pr.questions.len());
    let mut per_q_lines = Vec::with_capacity(pr.questions.len());

    for q in &pr.questions {
        let now = q.question_date_ms.max(last_at + 1);
        clock.set(now)?;
        let (def_sids, def_text, def_status, def_ms) =
            do_recall(&engine, &user, &agent, &q.question, o.default_k, o.default_max_tokens, &tag_to_sid)?;
        let (rdr_sids, rdr_text, _rdr_status, rdr_ms) =
            do_recall(&engine, &user, &agent, &q.question, o.reader_k, o.reader_max_tokens, &tag_to_sid)?;
        def_lat_ms.push(def_ms);
        rdr_lat_ms.push(rdr_ms);

        let (def_mpa, def_faa, def_fama) = score_retrieval_fama(&q.mem_items, &q.fgt_items, &def_sids, &def_text);
        let (rdr_mpa, rdr_faa, rdr_fama) = score_retrieval_fama(&q.mem_items, &q.fgt_items, &rdr_sids, &rdr_text);
        let truth_sids: HashSet<u64> = q.mem_items.iter().filter_map(|i| i.session_id).collect();
        let rdr_ndcg = if truth_sids.is_empty() {
            None
        } else {
            Some(ndcg_at_u64(&rdr_sids, &truth_sids, 10))
        };

        let st = by_task.entry(q.task_type.clone()).or_default();
        st.questions += 1;
        st.def_fama_sum += def_fama;
        st.def_mpa_sum += def_mpa;
        if let Some(faa) = def_faa {
            st.def_faa_sum += faa;
            st.def_faa_n += 1;
        }
        if def_status.as_deref() == Some("abstain") || def_sids.is_empty() {
            st.def_abstained += 1;
        }
        st.rdr_fama_sum += rdr_fama;
        st.rdr_mpa_sum += rdr_mpa;
        if let Some(faa) = rdr_faa {
            st.rdr_faa_sum += faa;
            st.rdr_faa_n += 1;
        }
        if let Some(ndcg) = rdr_ndcg {
            st.rdr_ndcg10_sum += ndcg;
            st.rdr_ndcg_n += 1;
        }

        per_q_lines.push(
            json!({
                "period": pr.period,
                "persona": pr.persona,
                "task_type": q.task_type,
                "question_id": q.question_id,
                "mem_items": q.mem_items.len(),
                "fgt_items": q.fgt_items.len(),
                "def_status": def_status,
                "def_hits": def_sids.len(),
                "def_mpa": def_mpa,
                "def_faa": def_faa,
                "def_fama": def_fama,
                "def_ms": def_ms,
                "rdr_hits": rdr_sids.len(),
                "rdr_mpa": rdr_mpa,
                "rdr_faa": rdr_faa,
                "rdr_fama": rdr_fama,
                "rdr_ndcg10": rdr_ndcg,
                "rdr_ms": rdr_ms,
            })
            .to_string(),
        );
    }

    Ok(PersonaResult {
        period: pr.period.clone(),
        persona: pr.persona.clone(),
        sessions: pr.sessions,
        turns: pr.turns.len(),
        remembers,
        ingest_ms,
        settle_ms,
        def_lat_ms,
        rdr_lat_ms,
        by_task,
        per_q_lines,
    })
}

fn do_recall(
    engine: &Engine,
    user: &Caller,
    agent: &str,
    query: &str,
    k: u32,
    max_tokens: u32,
    tag_to_sid: &HashMap<String, u64>,
) -> Result<(Vec<u64>, String, Option<String>, f64), String> {
    let req = RecallRequest {
        meta: Some(RequestMeta {
            agent: agent.to_string(),
            ..Default::default()
        }),
        input: Some(RecallInput {
            query: Some(query.to_string()),
            k: Some(k),
            max_tokens: Some(max_tokens),
            ..Default::default()
        }),
    };
    let bytes = req.encode_to_vec();
    let t = Instant::now();
    let reply = engine.handle(user, "Recall", &bytes);
    let ms = t.elapsed().as_secs_f64() * 1e3;
    let resp = RecallResponse::decode(reply.response.as_slice()).map_err(|e| e.to_string())?;
    if let Some(e) = resp.error {
        return Err(format!("{agent}: recall failed: {} {}", e.code, e.message));
    }
    let data = resp.data.unwrap_or_default();
    let mut ranked = Vec::new();
    let mut seen = HashSet::new();
    let mut text_buf = String::new();
    for mem in &data.memories {
        text_buf.push_str(&mem.text.to_ascii_lowercase());
        text_buf.push('\n');
        if let Some(sess) = &mem.session {
            if let Some(&sid) = tag_to_sid.get(sess) {
                if seen.insert(sid) {
                    ranked.push(sid);
                }
            }
        }
        for tag in &mem.tags {
            if let Some(&sid) = tag_to_sid.get(tag) {
                if seen.insert(sid) {
                    ranked.push(sid);
                }
            }
        }
    }
    Ok((ranked, text_buf, data.answer_status, ms))
}

