//! BEAM long-term memory benchmark adapter (arXiv:2510.27246, ICLR 2026).
//!
//! Licence note: BEAM's code is MIT; its dataset (`Mohammadta/BEAM`, `Mohammadta/BEAM-10M`) is
//! CC BY-SA 4.0 (Share-Alike). This adapter reads a local checkout only for evaluation; no
//! dataset text is stored in this repository or used for training.
//!
//! Protocol:
//! - One isolated SQLite agent store per chat (`beam-<tier>-<chat_id>`).
//! - Every message (`user` and `assistant`, since BEAM's `source_chat_ids` reference both) is
//!   written via `Remember` (`MemoryKind::Event`) on a monotonic `VirtualClock` using its
//!   `time_anchor`, chunked to <= 2,000 bytes and tagged with an opaque blake3 tag
//!   (`beamm:<16 letters>`) so BM25 cannot leak ground-truth IDs.
//! - After settling embeddings and FTS5, each probing question is queried in two modes:
//!   1. **Default Recall** (`k = 20`, `max_tokens = 1,000`, verifier on when configured): measures
//!      what an agent receives out of the box, including `answer_status` abstention and conflict
//!      detection.
//!   2. **Reader Recall** (`k = 200`, `max_tokens = 32,000`, unverified full rank list): measures
//!      evidence coverage (`Any@k`, `All@k`, `NDCG@10`) available to a downstream reader.
//! - Retrieval metrics are reported separately from end-to-end LLM-judged QA (zero paid API calls).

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
use serde_json::json;

pub mod dataset;
mod stats;
pub use dataset::{load_chats, parse_time_anchor, BeamChat, ChatMessage, ProbingQuestion};
use dataset::{all_in, any_in, exch_tag, msg_tag, ndcg_at, percentiles, split_utf8};
use stats::{BucketStats, ChatRunResult};

/// How BEAM conversations are ingested before querying.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IngestMode {
    /// Background learning via `Capture` + `curator` distillation + `verifier`/`curator` comparison.
    Learn,
    /// Raw `Remember` saving of all message chunks.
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

const MAX_CHUNK_BYTES: usize = 2_000;
const SETTLE_DEADLINE: Duration = Duration::from_secs(1_800);

/// CLI options for `agent-memory-bench beam`.
#[derive(Debug, Clone)]
pub struct Options {
    pub data: PathBuf,
    pub out: PathBuf,
    pub tiers: Vec<String>,
    pub model_dir: PathBuf,
    pub verifier_dir: Option<PathBuf>,
    pub deep_verifier_dir: Option<PathBuf>,
    pub curator_dir: Option<PathBuf>,
    pub curator_threads: usize,
    pub mode: IngestMode,
    pub compare_on_ingest: bool,
    pub limit_chats: Option<usize>,
    pub workers: usize,
    pub embed_threads: usize,
    pub reuse: bool,
    pub default_k: u32,
    pub default_max_tokens: u32,
    pub reader_k: u32,
    pub reader_max_tokens: u32,
}

/// Runs the BEAM retrieval & verifier evaluation and writes `summary.json`, `per_question.jsonl`,
/// and `report.md` into `o.out`.
pub fn run(o: &Options) -> Result<String, String> {
    if o.mode == IngestMode::Learn && o.curator_dir.is_none() {
        return Err("beam --mode learn requires --curator <dir> for background learning".into());
    }
    std::fs::create_dir_all(&o.out).map_err(|e| format!("{}: {e}", o.out.display()))?;
    let chats = load_chats(&o.data, &o.tiers, o.limit_chats)?;
    if chats.is_empty() {
        return Err(format!("no BEAM chats found under {} for tiers {:?}", o.data.display(), o.tiers));
    }
    let compare_on_ingest = o.mode == IngestMode::Learn || o.compare_on_ingest;
    eprintln!("beam: loaded {} chats across tiers {:?} (mode={}, compare_on_ingest={})", chats.len(), o.tiers, o.mode.as_str(), compare_on_ingest);
    let embedder = load_embedder(&o.model_dir, o.embed_threads)?;
    let curator = load_curator(o)?;
    let stores = o.out.join("stores");
    let ckpt_dir = o.out.join("results");
    std::fs::create_dir_all(&ckpt_dir).map_err(|e| format!("{}: {e}", ckpt_dir.display()))?;
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<Result<ChatRunResult, String>>>> = Mutex::new((0..chats.len()).map(|_| None).collect());
    let wall = Instant::now();

    std::thread::scope(|scope| {
        for _ in 0..o.workers.max(1) {
            scope.spawn(|| {
                let verifier = match load_verifier(o) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("beam: verifier load failed: {e}");
                        return;
                    }
                };
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= chats.len() {
                        break;
                    }
                    let c = &chats[i];
                    let ckpt = ckpt_dir.join(format!("{}_{}_{}.json", o.mode.as_str(), c.tier, c.chat_id));
                    let res = if ckpt.is_file() {
                        eprintln!("beam: [{}/{}] {}/{} loaded from checkpoint", i + 1, chats.len(), c.tier, c.chat_id);
                        ChatRunResult::load(&ckpt)
                    } else {
                        let r = run_chat(c, o, &stores, embedder.clone(), verifier.clone(), curator.clone());
                        if let Ok(ref ok) = r {
                            if let Err(e) = ok.save(&ckpt) {
                                eprintln!("beam: checkpoint save failed: {e}");
                            }
                        }
                        r
                    };
                    if let Ok(ref r) = res {
                        eprintln!(
                            "beam: [{}/{}] {}/{} msgs={} rem={} ingest={:.1}s settle={:.1}s",
                            i + 1,
                            chats.len(),
                            r.tier,
                            r.chat_id,
                            r.messages,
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
    let mut done = Vec::with_capacity(chats.len());
    for (i, slot) in results.into_inner().unwrap().into_iter().enumerate() {
        match slot {
            Some(Ok(r)) => done.push(r),
            Some(Err(e)) => return Err(format!("beam chat {}: {e}", chats[i].chat_id)),
            None => return Err(format!("beam chat {} did not run (worker exited early)", chats[i].chat_id)),
        }
    }

    let mut per_q = std::fs::File::create(o.out.join("per_question.jsonl")).map_err(|e| format!("per_question.jsonl: {e}"))?;
    let mut by_tier: BTreeMap<String, BTreeMap<String, BucketStats>> = BTreeMap::new();
    let mut tier_meta: BTreeMap<String, (usize, usize, f64, f64, Vec<f64>, Vec<f64>)> = BTreeMap::new();
    for r in &done {
        for line in &r.per_q_lines {
            writeln!(per_q, "{line}").map_err(|e| format!("write per_question.jsonl: {e}"))?;
        }
        let cats = by_tier.entry(r.tier.clone()).or_default();
        for (cat, st) in &r.by_cat {
            cats.entry(cat.clone()).or_default().merge(st);
        }
        let m = tier_meta.entry(r.tier.clone()).or_default();
        m.0 += 1;
        m.1 += r.messages;
        m.2 += r.ingest_ms;
        m.3 += r.settle_ms;
        m.4.extend_from_slice(&r.def_lat_ms);
        m.5.extend_from_slice(&r.rdr_lat_ms);
    }

    let mut tiers_json = serde_json::Map::new();
    let mut md = String::new();
    md.push_str("# BEAM Retrieval & Verifier Evaluation\n\n");
    md.push_str(&format!(
        "- Wall time: {:.1} s | Chats: {} | Default Recall: k={}, max_tokens={} | Reader Recall: k={}, max_tokens={}\n",
        wall_s,
        done.len(),
        o.default_k,
        o.default_max_tokens,
        o.reader_k,
        o.reader_max_tokens
    ));
    md.push_str(&format!(
        "- Mode: `{}` (compare_on_ingest={}) | Verifier: {} | Deep Verifier: {} | Curator: {}\n\n",
        o.mode.as_str(),
        compare_on_ingest,
        o.verifier_dir.as_ref().map_or("off".to_string(), |p| p.display().to_string()),
        o.deep_verifier_dir.as_ref().map_or("off".to_string(), |p| p.display().to_string()),
        o.curator_dir.as_ref().map_or("off".to_string(), |p| p.display().to_string())
    ));

    for (tier, cats) in &by_tier {
        let mut answerable = BucketStats::default();
        let mut abstention = BucketStats::default();
        let mut cats_json = serde_json::Map::new();
        for (cat, st) in cats {
            cats_json.insert(cat.clone(), st.to_json());
            if cat == "abstention" {
                abstention.merge(st);
            } else {
                answerable.merge(st);
            }
        }
        let (n_chats, n_msgs, ing_ms, set_ms, def_l, rdr_l) = &tier_meta[tier];
        let (def_p50, def_p95) = percentiles(def_l);
        let (rdr_p50, rdr_p95) = percentiles(rdr_l);
        tiers_json.insert(
            tier.clone(),
            json!({
                "chats": n_chats,
                "messages": n_msgs,
                "ingest_total_s": ing_ms / 1e3,
                "settle_total_s": set_ms / 1e3,
                "default_recall_p50_ms": def_p50,
                "default_recall_p95_ms": def_p95,
                "reader_recall_p50_ms": rdr_p50,
                "reader_recall_p95_ms": rdr_p95,
                "answerable": answerable.to_json(),
                "abstention": abstention.to_json(),
                "by_category": cats_json,
            }),
        );

        let pct = |n: usize, d: usize| if d == 0 { 0.0 } else { (n as f64) * 100.0 / (d as f64) };
        md.push_str(&format!(
            "## Tier `{tier}` ({n_chats} chats, {n_msgs} messages, ingest {:.1}s, settle {:.1}s)\n\n",
            ing_ms / 1e3,
            set_ms / 1e3
        ));
        md.push_str(&format!(
            "- **Default Recall (verified):** Any-Evidence **{:.1}%**, All-Evidence **{:.1}%**, NDCG@10 **{:.3}**, Answerable Answered **{:.1}%**, True Abstention **{:.1}%** ({}/{}), Latency p50/p95 **{:.1} / {:.1} ms**\n",
            pct(answerable.def_any, answerable.with_evidence),
            pct(answerable.def_all, answerable.with_evidence),
            if answerable.with_evidence == 0 { 0.0 } else { answerable.def_ndcg10_sum / answerable.with_evidence as f64 },
            pct(answerable.def_answered, answerable.total),
            pct(abstention.def_abstained, abstention.total),
            abstention.def_abstained,
            abstention.total,
            def_p50,
            def_p95,
        ));
        md.push_str(&format!(
            "- **Reader Recall (k={}, unverified):** Any@10 **{:.1}%**, Any@50 **{:.1}%**, Any@200 **{:.1}%**, All@10 **{:.1}%**, All@200 **{:.1}%**, NDCG@10 **{:.3}**, Latency p50/p95 **{:.1} / {:.1} ms**\n\n",
            o.reader_k,
            pct(answerable.rdr_any_10, answerable.with_evidence),
            pct(answerable.rdr_any_50, answerable.with_evidence),
            pct(answerable.rdr_any_200, answerable.with_evidence),
            pct(answerable.rdr_all_10, answerable.with_evidence),
            pct(answerable.rdr_all_200, answerable.with_evidence),
            if answerable.with_evidence == 0 { 0.0 } else { answerable.rdr_ndcg10_sum / answerable.with_evidence as f64 },
            rdr_p50,
            rdr_p95,
        ));
        md.push_str("| Category | Qs | Def Any% | Def All% | Def Abstain% | Rdr Any@10% | Rdr All@10% | Rdr All@200% | Rdr NDCG@10 |\n");
        md.push_str("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n");
        for (cat, st) in cats {
            let ndcg = if st.with_evidence == 0 { 0.0 } else { st.rdr_ndcg10_sum / st.with_evidence as f64 };
            md.push_str(&format!(
                "| {cat} | {} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {:.3} |\n",
                st.total,
                pct(st.def_any, st.with_evidence),
                pct(st.def_all, st.with_evidence),
                pct(st.def_abstained, st.total),
                pct(st.rdr_any_10, st.with_evidence),
                pct(st.rdr_all_10, st.with_evidence),
                pct(st.rdr_all_200, st.with_evidence),
                ndcg,
            ));
        }
        md.push('\n');
    }

    let summary = json!({
        "benchmark": "BEAM",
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
        "tiers": tiers_json,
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

fn run_chat(
    chat: &BeamChat,
    o: &Options,
    stores: &Path,
    embedder: Arc<dyn Embedder>,
    verifier: Option<Arc<dyn Verifier>>,
    curator: Option<Arc<dyn MemoryCurator>>,
) -> Result<ChatRunResult, String> {
    let compare_on_ingest = o.mode == IngestMode::Learn || o.compare_on_ingest;
    let agent = format!("beam-{}-{}-{}", o.mode.as_str(), chat.tier.to_lowercase(), chat.chat_id);
    let root = stores.join(o.mode.as_str()).join(&chat.tier).join(&chat.chat_id);
    let marker = root.join(".ingested");
    let reused = o.reuse && marker.is_file();
    if !reused && root.exists() {
        std::fs::remove_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    }
    let mut scfg = SqliteConfig::new(root.clone());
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
    let admin = Caller::admin("adm_beam");
    let mut tag_to_ids: HashMap<String, Vec<i64>> = HashMap::new();
    for m in &chat.messages {
        tag_to_ids.insert(msg_tag(m.id), vec![m.id]);
    }

    let mut last_at = 1_704_067_200_000i64; // 2024-01-01T00:00:00Z
    let mut remembers = 0usize;
    let (mut ingest_ms, mut settle_ms) = (0.0, 0.0);
    // Group messages into 1-2 turn exchanges for Learn mode so provenance maps tightly to message IDs.
    let mut exchanges: Vec<(String, Vec<&ChatMessage>)> = Vec::new();
    let mut idx = 0;
    while idx < chat.messages.len() {
        let mut group = vec![&chat.messages[idx]];
        idx += 1;
        if group[0].role == "user" && idx < chat.messages.len() && chat.messages[idx].role != "user" {
            group.push(&chat.messages[idx]);
            idx += 1;
        }
        let ids: Vec<i64> = group.iter().map(|m| m.id).collect();
        let tag = exch_tag(ids[0], *ids.last().unwrap());
        tag_to_ids.insert(tag.clone(), ids);
        exchanges.push((tag, group));
    }

    if !reused {
        let t0 = Instant::now();
        let create = AgentCreateRequest {
            meta: Some(RequestMeta::default()),
            input: Some(AgentCreateInput {
                agent_id: Some(agent.clone()),
                display_name: format!("BEAM {} {}", chat.tier, chat.chat_id),
                ..Default::default()
            }),
        };
        let r = engine.handle(&admin, "AgentCreate", &create.encode_to_vec());
        if !r.ok() {
            return Err(format!("{agent}: AgentCreate failed: {:?}", r.raw().error));
        }
        match o.mode {
            IngestMode::Learn => {
                for (tag, group) in &exchanges {
                    let at = group.iter().map(|m| m.time_anchor_ms).max().unwrap_or(last_at).max(last_at + 1);
                    last_at = at;
                    clock.set(at)?;
                    let msgs = group.iter().map(|m| CapturedMessage {
                        role: m.role.clone(),
                        text: m.content.trim().to_string(),
                        ..Default::default()
                    }).collect();
                    let req = CaptureRequest {
                        meta: Some(RequestMeta {
                            agent: agent.clone(),
                            session: Some(WireSession { id: tag.clone(), ..Default::default() }),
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
                    let reply = engine.handle(&admin, "Capture", &req.encode_to_vec());
                    if !reply.ok() {
                        return Err(format!("{agent}: Capture failed: {:?}", reply.raw().error));
                    }
                    remembers += 1;
                    let ts = Instant::now();
                    while distill::distill_pending(&engine, &agent).map_err(|e| format!("{agent}: distill: {e}"))? > 0 {}
                    let rep = engine.drain(Some(&agent), Instant::now() + SETTLE_DEADLINE).map_err(|e| format!("{agent}: settle: {e}"))?;
                    settle_ms += ts.elapsed().as_secs_f64() * 1e3;
                    if !rep.pending.is_empty() {
                        return Err(format!("{agent}: pending after settle: {:?}", rep.pending));
                    }
                }
                ingest_ms = (t0.elapsed().as_secs_f64() * 1e3 - settle_ms).max(0.0);
                last_at += 3_600_000;
                clock.set(last_at)?;
                let ts = Instant::now();
                while distill::distill_pending(&engine, &agent).map_err(|e| format!("{agent}: final distill: {e}"))? > 0 {}
                let rep = engine.drain(Some(&agent), Instant::now() + SETTLE_DEADLINE).map_err(|e| format!("{agent}: final settle: {e}"))?;
                settle_ms += ts.elapsed().as_secs_f64() * 1e3;
                if !rep.pending.is_empty() {
                    return Err(format!("{agent}: pending after final settle: {:?}", rep.pending));
                }
            }
            IngestMode::Raw => {
                for m in &chat.messages {
                    let text = format!("{}: {}", m.role, m.content.trim());
                    let chunks = split_utf8(&text, MAX_CHUNK_BYTES);
                    let tag = msg_tag(m.id);
                    for chunk in chunks {
                        if chunk.len() < 8 {
                            continue;
                        }
                        let at = m.time_anchor_ms.max(last_at + 1);
                        last_at = at;
                        clock.set(at)?;
                        let req = RememberRequest {
                            meta: Some(RequestMeta {
                                agent: agent.clone(),
                                session: Some(WireSession {
                                    id: format!("beam-s-{}", m.id / 20),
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
    } else if let Some(last) = chat.messages.last() {
        last_at = last.time_anchor_ms.max(last_at);
    }

    if !compare_on_ingest {
        if let Some(v) = verifier {
            engine = engine.with_verifier(v);
        }
    }
    clock.set(last_at + 86_400_000)?;
    let user = Caller::agent(agent.clone(), format!("dev_{agent}"));

    let mut by_cat: BTreeMap<String, BucketStats> = BTreeMap::new();
    let mut def_lat_ms = Vec::with_capacity(chat.questions.len());
    let mut rdr_lat_ms = Vec::with_capacity(chat.questions.len());
    let mut per_q_lines = Vec::with_capacity(chat.questions.len());

    for q in &chat.questions {
        let (def_ids, def_status, def_ms) = do_recall(&engine, &user, &agent, &q.question, o.default_k, o.default_max_tokens, &tag_to_ids)?;
        let (rdr_ids, _rdr_status, rdr_ms) = do_recall(&engine, &user, &agent, &q.question, o.reader_k, o.reader_max_tokens, &tag_to_ids)?;
        def_lat_ms.push(def_ms);
        rdr_lat_ms.push(rdr_ms);

        let st = by_cat.entry(q.category.clone()).or_default();
        st.total += 1;
        let is_abstain = def_status.as_deref() == Some("abstain") || def_ids.is_empty();
        let is_conflict = def_status.as_deref() == Some("conflict");
        if is_abstain {
            st.def_abstained += 1;
        } else {
            st.def_answered += 1;
        }
        if is_conflict {
            st.def_conflict += 1;
        }

        let src: HashSet<i64> = q.source_chat_ids.iter().copied().collect();
        let (mut def_any, mut def_all, mut def_ndcg) = (false, false, 0.0);
        let (mut rdr_any10, mut rdr_all10, mut rdr_all200, mut rdr_ndcg) = (false, false, false, 0.0);
        if !q.is_abstention && !src.is_empty() {
            st.with_evidence += 1;
            def_any = any_in(&def_ids, &src, def_ids.len());
            def_all = all_in(&def_ids, &src, def_ids.len());
            def_ndcg = ndcg_at(&def_ids, &src, 10);
            if def_any {
                st.def_any += 1;
            }
            if def_all {
                st.def_all += 1;
            }
            st.def_ndcg10_sum += def_ndcg;

            if any_in(&rdr_ids, &src, 5) {
                st.rdr_any_5 += 1;
            }
            rdr_any10 = any_in(&rdr_ids, &src, 10);
            if rdr_any10 {
                st.rdr_any_10 += 1;
            }
            if any_in(&rdr_ids, &src, 20) {
                st.rdr_any_20 += 1;
            }
            if any_in(&rdr_ids, &src, 50) {
                st.rdr_any_50 += 1;
            }
            if any_in(&rdr_ids, &src, 200) {
                st.rdr_any_200 += 1;
            }
            rdr_all10 = all_in(&rdr_ids, &src, 10);
            if rdr_all10 {
                st.rdr_all_10 += 1;
            }
            if all_in(&rdr_ids, &src, 20) {
                st.rdr_all_20 += 1;
            }
            if all_in(&rdr_ids, &src, 50) {
                st.rdr_all_50 += 1;
            }
            rdr_all200 = all_in(&rdr_ids, &src, 200);
            if rdr_all200 {
                st.rdr_all_200 += 1;
            }
            rdr_ndcg = ndcg_at(&rdr_ids, &src, 10);
            st.rdr_ndcg10_sum += rdr_ndcg;
        }

        per_q_lines.push(
            json!({
                "tier": chat.tier,
                "chat_id": chat.chat_id,
                "category": q.category,
                "q_index": q.index,
                "n_source_ids": src.len(),
                "def_status": def_status,
                "def_hits": def_ids.len(),
                "def_any": def_any,
                "def_all": def_all,
                "def_ndcg10": def_ndcg,
                "def_ms": def_ms,
                "rdr_hits": rdr_ids.len(),
                "rdr_any10": rdr_any10,
                "rdr_all10": rdr_all10,
                "rdr_all200": rdr_all200,
                "rdr_ndcg10": rdr_ndcg,
                "rdr_ms": rdr_ms,
            })
            .to_string(),
        );
    }

    drop(engine);
    if !o.reuse {
        let _ = std::fs::remove_dir_all(&root);
    }

    Ok(ChatRunResult {
        tier: chat.tier.clone(),
        chat_id: chat.chat_id.clone(),
        messages: chat.messages.len(),
        remembers,
        ingest_ms,
        settle_ms,
        def_lat_ms,
        rdr_lat_ms,
        by_cat,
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
    tag_to_ids: &HashMap<String, Vec<i64>>,
) -> Result<(Vec<i64>, Option<String>, f64), String> {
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
    for mem in &data.memories {
        if let Some(sess) = &mem.session {
            if let Some(ids) = tag_to_ids.get(sess) {
                for &id in ids {
                    if seen.insert(id) {
                        ranked.push(id);
                    }
                }
            }
        }
        for tag in &mem.tags {
            if let Some(ids) = tag_to_ids.get(tag) {
                for &id in ids {
                    if seen.insert(id) {
                        ranked.push(id);
                    }
                }
            }
        }
    }
    Ok((ranked, data.answer_status, ms))
}

