//! One question through `Engine::handle`: its own agent store (official retrieval is per
//! question), every user turn written with `remember` at its session's date on the virtual clock,
//! the pipeline settled, then `recall` with the question under each condition and each grid
//! setting, every returned memory mapped back to its turn through its tags.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{Clock, Embedder, SeqIds, VirtualClock};
use agent_memory_core::proto::time::ms_timestamp;
use agent_memory_core::proto::v1::{
    AgentCreateInput, AgentCreateRequest, MemoryKind, RecallInput, RecallRequest, RecallResponse, RememberInput, RememberRequest,
    RememberResponse, RequestMeta, Session as WireSession, Trust,
};
use agent_memory_core::read::lexical::LexConfig;
use agent_memory_core::read::recall::rank::{FusionConfig, E1_FUSION};
use agent_memory_core::read::recall::tuning::{Diversity, RecallTuning};
use agent_memory_core::read::recall::Generators;
use agent_memory_core::storage::Backend;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_memory::MemoryBackend;
use agent_memory_store_sqlite::{Durability, SqliteBackend, SqliteConfig};
use prost::Message;
use serde_json::{json, Value};

use super::data::{self, Question};
use super::metrics::{self, QMetrics};
use crate::BackendKind;

/// `recall`'s `k` and token budget for every question (longmemeval.md §2.3: k = 50, 8,000 tokens).
pub const K: u32 = 50;
pub const MAX_TOKENS: u32 = 8_000;
/// The settle barrier's deadline per agent.
pub const SETTLE_DEADLINE: Duration = Duration::from_secs(1_800);

/// One way of running `recall`: the generators, and the lexical shape and fusion weights
/// (`None`: the engine's).
#[derive(Debug, Clone)]
pub struct Condition {
    pub name: String,
    pub generators: Generators,
    pub lexical: Option<LexConfig>,
    pub fusion: Option<FusionConfig>,
    /// The I1 recall levers (`None`: the engine's, all off by default).
    pub tuning: Option<RecallTuning>,
}

const fn gens(lexical: bool, vector: bool, graph: bool) -> Generators {
    Generators { lexical, vector, graph }
}

/// The conditions every run reports; `hybrid` (the engine as configured) comes first and again
/// last (`hybrid_repeat`: warm timing and a determinism check).
// SPEC: longmemeval.md §3.1 asks for lexical-only and vector-only baselines, but `RecallInput` has
// no generator choice; the ablations use the engine's bench-only switch (`set_recall_generators`,
// as S3's ablations do), never a wire field.
pub fn conditions() -> Vec<Condition> {
    let no_floor = LexConfig {
        floor: 0,
        ..LexConfig::default()
    };
    let c = |name: &str, g: Generators, lexical: Option<LexConfig>| Condition {
        name: name.into(),
        generators: g,
        lexical,
        fusion: None,
        tuning: None,
    };
    vec![
        c("hybrid", Generators::ALL, None),
        c("lexical", gens(true, false, false), None),
        c("vector", gens(false, true, false), None),
        c("graph", gens(false, false, true), None),
        c("lexical+vector", gens(true, true, false), None),
        // The 2 % frequent-term rule without its 500-row floor: the spike's "as designed" shape.
        c("lexical_no_floor", gens(true, false, false), Some(no_floor)),
        c("hybrid_no_floor", Generators::ALL, Some(no_floor)),
        // The weights E1 shipped, before the first calibration (E2-3).
        Condition {
            name: "hybrid_e1_weights".into(),
            generators: Generators::ALL,
            lexical: None,
            fusion: Some(E1_FUSION),
            tuning: None,
        },
        c("hybrid_repeat", Generators::ALL, None),
    ]
}

/// The calibration grid of evaluation §4.2: every weight in {0.5, 0.75, 1, 1.5, 2}, `k` in
/// {20, 60}, and E1's weights (the calibration's baseline; `w_G` = 0.8 is not a grid value) as the
/// last setting.
pub fn grid() -> Vec<FusionConfig> {
    const W: [f64; 5] = [0.5, 0.75, 1.0, 1.5, 2.0];
    let mut out = Vec::new();
    for k in [20.0, 60.0] {
        for wl in W {
            for wv in W {
                for wg in W {
                    out.push(FusionConfig {
                        k,
                        w_lexical: wl,
                        w_vector: wv,
                        w_graph: wg,
                    });
                }
            }
        }
    }
    if !out.contains(&E1_FUSION) {
        out.push(E1_FUSION);
    }
    out
}

/// The I1 conditions: `hybrid` and one condition per `--tune` spec.
pub fn tuned_conditions(specs: &[String]) -> Result<Vec<Condition>, String> {
    let mut out = vec![Condition {
        name: "hybrid".into(),
        generators: Generators::ALL,
        lexical: None,
        fusion: None,
        tuning: None,
    }];
    for s in specs {
        let (name, t) = parse_tuning(s)?;
        out.push(Condition {
            name,
            generators: Generators::ALL,
            lexical: None,
            fusion: None,
            tuning: Some(t),
        });
    }
    Ok(out)
}

/// `name:key=value,...` with keys `cap=N` / `decay=X` (session diversity), `tw=X` (time-window
/// boost), `to=X` (ordering weight), `av=X` / `al=X` (advice: vector / lexical scale), `nb=N@X`
/// (neighbours of the top N hits at X times their score), `ni=1` / `nr=1` (rank without the
/// salience factor `I` / the activation factor `R`), `rr=N` (the cross-encoder reorders the top N;
/// needs `--rerank`), `vd=N` (the vector generator's depth when `k` is above 50; 0: always 50), `vx=X` (a deep call's second
/// vector share; 0: none).
pub fn parse_tuning(spec: &str) -> Result<(String, RecallTuning), String> {
    let (name, rest) = spec
        .split_once(':')
        .ok_or_else(|| format!("--tune {spec}: expected name:key=value,..."))?;
    // From the engine's defaults (round 25: the advice weight is on), so `ni=1` changes only `I`;
    // `av=1` gives the I1-I3 baseline.
    let mut t: RecallTuning = agent_memory_core::engine::EngineConfig::default().tuning;
    for kv in rest.split(',').filter(|x| !x.is_empty()) {
        let (k, v) = kv.split_once('=').ok_or_else(|| format!("--tune {spec}: {kv}"))?;
        let f = |v: &str| v.parse::<f64>().map_err(|e| format!("--tune {spec}: {kv}: {e}"));
        match k {
            "cap" => t.diversity = Diversity::SessionCap { cap: f(v)? as usize },
            "decay" => t.diversity = Diversity::SessionDecay { decay: f(v)? },
            "tw" => t.temporal.window = f(v)?,
            "to" => t.temporal.order = f(v)?,
            "av" => t.advice.vector_scale = f(v)?,
            "al" => t.advice.lexical_scale = f(v)?,
            "fg" => t.facts.generator_size = f(v)? as usize,
            "rr" => t.rerank_top = Some(f(v)? as usize),
            "vd" => t.vector_depth = f(v)? as usize,
            "vx" => t.vector_extra = f(v)?,
            "ni" => t.factors.no_salience = f(v)? != 0.0,
            "nr" => t.factors.no_activation = f(v)? != 0.0,
            "nb" => {
                let (n, d) = v.split_once('@').ok_or_else(|| format!("--tune {spec}: nb=N@X"))?;
                t.neighbours.top = f(n)? as usize;
                t.neighbours.decay = f(d)?;
            }
            _ => return Err(format!("--tune {spec}: unknown key {k}")),
        }
    }
    Ok((name.to_string(), t))
}

pub fn fusion_name(f: &FusionConfig) -> String {
    format!("wL={} wV={} wG={} k={}", f.w_lexical, f.w_vector, f.w_graph, f.k)
}

/// 16 lower-case letters from a hash: tags carry no digits, so the redactor's phone and key rules
/// can never touch them, and no query term can match them.
fn letters(input: &[u8]) -> String {
    blake3::hash(input).as_bytes()[..16]
        .iter()
        .map(|b| char::from(b'a' + b % 26))
        .collect()
}

/// The tags of a turn.
// SPEC: longmemeval.md §2.1 tags memories `lme:s:<session_id>` and `lme:t:<session_id>_<turn>`,
// but tags are indexed lexically (`search_extra`, weight 0.6), and LongMemEval's session ids carry
// the ground truth (`answer_...` for evidence sessions, `..._abs_...`), so those tags would leak
// labels into BM25; `lme:` would also add the tokens `s` and `t`, which match "what's" and
// "don't". The adapter tags `lmes:<16 letters>` and `lmet:<16 letters>` (blake3 of the session id,
// and of the session id and turn index) and keeps the map from tag to turn itself; `meta.session`
// is `lme-<the session's 16 letters>` for the same reason.
pub fn session_tag(sid: &str) -> String {
    format!("lmes:{}", letters(sid.as_bytes()))
}

pub fn turn_tag(sid: &str, index: u32) -> String {
    format!("lmet:{}", letters(format!("{sid}\u{0}{index}").as_bytes()))
}

/// One `remember` the adapter plans for a question: the session and turn (indices into
/// `Question::sessions` and its `user_turns`), the chunk's text and the clock time of the call.
pub struct Planned {
    pub session: usize,
    pub turn: usize,
    pub chunk: usize,
    pub text: String,
    pub at: i64,
}

/// Every `remember` of a question in order, on a clock that never goes back: each call at
/// `session date + j s` for the `j`-th call of the session, or 1 ms after the previous call.
pub fn plan(q: &Question) -> (Vec<Planned>, usize) {
    let mut out = Vec::new();
    let mut dropped = 0;
    let mut last = i64::MIN;
    for (si, s) in q.sessions.iter().enumerate() {
        let mut j = 0i64;
        for (ti, t) in s.user_turns.iter().enumerate() {
            let (chunks, d) = data::chunks(&t.text);
            dropped += d;
            for (ci, text) in chunks.into_iter().enumerate() {
                let at = (s.date_ms + j * 1_000).max(last + 1);
                last = at;
                j += 1;
                out.push(Planned {
                    session: si,
                    turn: ti,
                    chunk: ci,
                    text,
                    at,
                });
            }
        }
    }
    (out, dropped)
}

/// The agent id of a question (longmemeval.md §2: `lme-<split>-<question_id>`).
pub fn agent_id(q: &Question) -> String {
    format!("lme-s-{}", q.id)
}

/// What one question produced.
pub struct QResult {
    pub record: Value,
    /// Per condition: the ranked official turn ids (corpus order indices mapped to ids).
    pub rankings: Vec<Vec<String>>,
    /// Per condition: the extracted facts among the hits, best first (episodes only): text, the
    /// date it carries, the haystack position of its session and the official ids of the user
    /// turns that evidence it. The mixed ranking above leads with raw turns and the evidence
    /// turns of facts in hit order.
    pub facts: Vec<Vec<Value>>,
    pub metrics: Vec<QMetrics>,
    pub grid: Vec<QMetrics>,
    pub recall_ms: Vec<f64>,
    pub grid_ms: Vec<f64>,
    pub ingest_ms: f64,
    pub settle_ms: f64,
    pub remembers: usize,
}

/// A fresh backend for one question: memory, or SQLite in `<stores>/<question_id>` (kept, so a
/// later run can reuse it).
fn backend(kind: BackendKind, stores: &Path, q: &Question, reuse: bool) -> Result<(Arc<dyn Backend>, bool), String> {
    match kind {
        BackendKind::Memory => Ok((Arc::new(MemoryBackend::new()), false)),
        BackendKind::Sqlite | BackendKind::SqliteNormal | BackendKind::SqliteStage => {
            let root: PathBuf = stores.join(&q.id);
            let done = root.join(".ingested");
            let reused = reuse && done.is_file();
            if !reused && root.exists() {
                std::fs::remove_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
            }
            let mut cfg = SqliteConfig::new(root);
            if kind == BackendKind::SqliteNormal {
                cfg.durability = Durability::Normal;
            }
            if kind == BackendKind::SqliteStage {
                cfg.design = agent_memory_store_sqlite::Design::B(agent_memory_store_sqlite::SyncMode::Files);
            }
            Ok((Arc::new(SqliteBackend::open(cfg).map_err(|e| e.to_string())?), reused))
        }
    }
}

fn admin() -> Caller {
    Caller::admin("adm_lme")
}

fn meta(agent: &str) -> RequestMeta {
    RequestMeta {
        agent: agent.into(),
        ..Default::default()
    }
}

/// Settings of one question's run.
pub struct Settings<'a> {
    pub backend: BackendKind,
    pub stores: &'a Path,
    pub reuse: bool,
    pub embedder: Arc<dyn Embedder>,
    pub conditions: &'a [Condition],
    pub grid: &'a [FusionConfig],
    /// Tag memories with their session and turn (off: the tag ablation; turns are then mapped
    /// through the refs `remember` returned).
    pub tags: bool,
    /// Capture every session as an episode (I2), next to the raw user-turn memories.
    pub episodes: bool,
    /// Extract the episodes by replaying the outputs recorded in this directory (the worker loop
    /// with a `RecordedExtractor`); needs `episodes`.
    pub extract_cache: Option<&'a Path>,
    /// The prompt profile the recorded outputs were made with.
    pub profile: agent_memory_extract::prompt::Profile,
    pub date_events: bool,
    pub supersede_extracted: bool,
    /// `recall`'s `k` and token budget.
    pub k: u32,
    pub max_tokens: u32,
    /// The cross-encoder the `rr=N` conditions use.
    pub reranker: Option<Arc<dyn agent_memory_core::ports::Reranker>>,
    pub reranker_best: Option<Arc<dyn agent_memory_core::ports::Reranker>>,
    pub aside_keys: bool,
    /// The answer checker, and `recall.verify_on_read` with it (`None`: no verifier, as before v2.1).
    pub verifier: Option<Arc<dyn agent_memory_core::ports::Verifier>>,
}

/// Runs one question end to end.
pub fn run(q: &Question, s: &Settings) -> Result<QResult, String> {
    let agent = agent_id(q);
    let (backend, reused) = backend(s.backend, s.stores, q, s.reuse)?;
    let backend_handle = backend.clone();
    if reused && !s.tags {
        return Err("--no-tags needs fresh stores: turns are then mapped through the refs remember returns".into());
    }
    let clock = Arc::new(VirtualClock::new(0));
    let seed =
        q.id.bytes()
            .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    let cfg = EngineConfig {
        commit_threads: 2,
        max_open_stores: 4,
        recall: agent_memory_core::config::RecallConfig {
            graph_waits_for_vector: true,
            deadline_ms: 10_000,
            verify_on_read: s.verifier.is_some(),
            ..Default::default()
        },
        extract_jobs: s.episodes && s.extract_cache.is_some(),
        date_events: s.date_events,
        supersede_extracted: s.supersede_extracted,
        aside_keys: s.aside_keys,
        ..EngineConfig::default()
    };
    let mut engine = Engine::open(cfg, backend, clock.clone(), Arc::new(SeqIds::new(seed))).with_embedder(s.embedder.clone());
    if let Some(r) = &s.reranker {
        engine = engine.with_reranker(r.clone());
    }
    if let Some(r) = &s.reranker_best {
        engine = engine.with_reranker_best(r.clone());
    }
    let corpus = q.corpus();
    let ids: Vec<String> = corpus.iter().map(|c| c.2.clone()).collect();
    let mut by_tag: HashMap<String, usize> = HashMap::new();
    for (i, (si, ti, _)) in corpus.iter().enumerate() {
        let sess = &q.sessions[*si];
        by_tag.insert(turn_tag(&sess.id, sess.user_turns[*ti].index), i);
    }
    // (session index, 1-based turn index) -> corpus index, and each session's first user turn by
    // haystack position (the stand-in for a fact whose evidence is no user turn).
    let mut by_turn: HashMap<(usize, u32), usize> = HashMap::new();
    let mut by_turn_first: HashMap<usize, usize> = HashMap::new();
    for (i, (si, ti, _)) in corpus.iter().enumerate() {
        let sess = &q.sessions[*si];
        by_turn.insert((*si, sess.user_turns[*ti].index), i);
        by_turn_first.entry(sess.pos).or_insert(i);
    }
    let (planned, dropped_pieces) = plan(q);
    let last_at = planned.last().map_or(0, |p| p.at);
    let mut by_ref: HashMap<String, usize> = HashMap::new();
    let (mut refused, mut codes): (usize, HashMap<String, usize>) = (0, HashMap::new());
    let (mut ingest_ms, mut settle_ms, mut jobs) = (0.0, 0.0, 0u64);
    let mut extraction = Value::Null;
    if !reused {
        let t0 = Instant::now();
        let create = AgentCreateRequest {
            meta: Some(RequestMeta::default()),
            input: Some(AgentCreateInput {
                agent_id: Some(agent.clone()),
                display_name: format!("LongMemEval-S {}", q.id),
                ..Default::default()
            }),
        };
        let r = engine.handle(&admin(), "AgentCreate", &create.encode_to_vec());
        if !r.ok() {
            return Err(format!("{agent}: agent create failed: {:?}", r.raw().error));
        }
        for p in &planned {
            let sess = &q.sessions[p.session];
            let turn = &sess.user_turns[p.turn];
            clock.set(p.at)?;
            let req = RememberRequest {
                meta: Some(RequestMeta {
                    session: Some(WireSession {
                        id: format!("lme-{}", &session_tag(&sess.id)[5..]),
                        ..Default::default()
                    }),
                    // The user is a person whose words the host relays (longmemeval.md §2.1).
                    content_trust: Some(Trust::Person as i32),
                    ..meta(&agent)
                }),
                input: Some(RememberInput {
                    text: p.text.clone(),
                    kind: Some(MemoryKind::Event as i32),
                    valid_from: Some(ms_timestamp(sess.date_ms)),
                    tags: if s.tags {
                        vec![session_tag(&sess.id), turn_tag(&sess.id, turn.index)]
                    } else {
                        vec![]
                    },
                    ..Default::default()
                }),
            };
            let reply = engine.handle(&admin(), "Remember", &req.encode_to_vec());
            if reply.ok() {
                let resp = RememberResponse::decode(reply.response.as_slice()).map_err(|e| e.to_string())?;
                if let Some(w) = resp.data.and_then(|d| d.written.into_iter().next()) {
                    let idx = by_tag[&turn_tag(&sess.id, turn.index)];
                    by_ref.insert(w.r#ref, idx);
                }
            } else {
                // SPEC: the official corpus keeps every user turn, but `remember` refuses a text
                // under 8 bytes (interfaces §8.1): 466 S turn references ("hi", "7", "more"), none
                // of them evidence. They are refused through the engine, counted, and never ranked.
                refused += 1;
                let code = reply.code.map(|c| c.as_str_name().to_string()).unwrap_or_default();
                *codes.entry(code).or_default() += 1;
            }
        }
        if s.episodes {
            for sess in &q.sessions {
                super::episodes::capture_session(&engine, &admin(), &agent, sess)?;
            }
        }
        if let (true, Some(dir)) = (s.episodes, s.extract_cache) {
            let rec = agent_memory_extract::RecordedExtractor::replay(dir);
            let mut worker = agent_memory_extract::Worker::new(&engine, &rec, "lme");
            worker.profile = s.profile;
            let (stats, reports) = worker.run(1, std::slice::from_ref(&agent));
            if let Some(e) = reports.iter().find_map(|r| r.error.as_ref()) {
                return Err(format!(
                    "{agent}: extraction replay failed ({} of {} jobs): {e}",
                    stats.failed, stats.jobs
                ));
            }
            extraction = json!({"jobs": stats.jobs, "memories": stats.memories, "rejected": stats.rejected,
                "invalid_payloads": stats.invalid_payloads, "superseded": stats.superseded});
        }
        ingest_ms = t0.elapsed().as_secs_f64() * 1e3;
        let t1 = Instant::now();
        let rep = engine
            .drain(Some(&agent), Instant::now() + SETTLE_DEADLINE)
            .map_err(|e| format!("{agent}: settle: {e}"))?;
        settle_ms = t1.elapsed().as_secs_f64() * 1e3;
        jobs = rep.jobs_run;
        if !rep.pending.is_empty() {
            return Err(format!("{agent}: memories still pending after the settle: {:?}", rep.pending));
        }
        if s.backend != BackendKind::Memory {
            let marker = s.stores.join(&q.id).join(".ingested");
            std::fs::write(&marker, format!("{}\n", planned.len())).map_err(|e| format!("{}: {e}", marker.display()))?;
        }
    }
    // The verifier joins once the store has settled, so it checks recall and nothing else. The
    // background comparison of every turn with its neighbours would take over a minute per question,
    // and it never closes an event, which is what every turn is.
    if let Some(v) = &s.verifier {
        engine = engine.with_verifier(v.clone());
    }
    // SPEC: longmemeval.md §2.3 asks at `question_date` without `as_of`; recall §3.1 turns the
    // vector generator off with `as_of`, so the clock is set to the question date and `recall`
    // reads the current state. 76 of the 500 S questions are dated before their last session
    // (the dataset's quirk); the clock never goes back, so those are asked right after the last
    // write, and every memory of the history is current, as in the official protocol, which ranks
    // the whole history.
    let now = q.question_date_ms.max(last_at.max(clock.now_ms()));
    clock.set(now)?;
    let user = Caller::agent(agent.clone(), format!("dev_{agent}"));
    let store = if s.episodes {
        let rec = backend_handle.registry().store_by_agent(&agent).map_err(|e| e.to_string())?;
        match rec {
            Some(r) => Some(backend_handle.open(&r.id).map_err(|e| e.to_string())?),
            None => None,
        }
    } else {
        None
    };
    let mut out = QResult {
        record: Value::Null,
        rankings: vec![],
        facts: vec![],
        metrics: vec![],
        grid: vec![],
        recall_ms: vec![],
        grid_ms: vec![],
        ingest_ms,
        settle_ms,
        remembers: if reused { 0 } else { planned.len() },
    };
    let mut cond_records = Vec::new();
    let mut tag_misses = 0usize;
    let mut ref_mismatch = 0usize;
    let mut recall = |engine: &Engine| -> Result<(Vec<usize>, Vec<Value>, Value, f64), String> {
        // The hit list under the budget, then (episodes) a second list of facts, preferences and
        // lessons alone: raw turns are events, so this one is extracted facts only, and the facts
        // item of a context is not limited to the few that fit the first list beside the turns.
        let passes: Vec<Vec<i32>> = if s.episodes {
            vec![
                vec![],
                vec![MemoryKind::Fact as i32, MemoryKind::Preference as i32, MemoryKind::Lesson as i32],
            ]
        } else {
            vec![vec![]]
        };
        let (mut mems, mut m, mut ms, mut status) = (Vec::new(), Default::default(), 0.0, None);
        for (pass, kinds) in passes.into_iter().enumerate() {
            let req = RecallRequest {
                meta: Some(meta(&agent)),
                input: Some(RecallInput {
                    query: Some(q.question.clone()),
                    k: Some(s.k),
                    max_tokens: Some(s.max_tokens),
                    kinds,
                    ..Default::default()
                }),
            };
            let bytes = req.encode_to_vec();
            let t = Instant::now();
            let reply = engine.handle(&user, "Recall", &bytes);
            ms += t.elapsed().as_secs_f64() * 1e3;
            let resp = RecallResponse::decode(reply.response.as_slice()).map_err(|e| e.to_string())?;
            if let Some(e) = resp.error {
                return Err(format!("{agent}: recall failed: {} {}", e.code, e.message));
            }
            if pass == 0 {
                m = resp.meta.unwrap_or_default();
            }
            let data = resp.data.unwrap_or_default();
            if pass == 0 {
                status = data.answer_status;
            }
            for mem in data.memories {
                if !mems.iter().any(|x: &agent_memory_core::proto::v1::Memory| x.r#ref == mem.r#ref) {
                    mems.push(mem);
                }
            }
        }
        let mut ranked: Vec<usize> = Vec::new();
        let mut facts: Vec<Value> = Vec::new();
        for mem in &mems {
            if mem.created_by.starts_with("extractor:") {
                // An extracted fact: its evidence, through the store (evidence rows by episode and
                // message; episodes were captured in `q.sessions` order).
                let Some(store) = &store else { continue };
                let r = store.read().map_err(|e| e.to_string())?;
                let rid = r.by_ref(&mem.r#ref).map_err(|e| e.to_string())?.into_iter().next();
                let Some(rid) = rid else { continue };
                let mut turns: Vec<usize> = Vec::new();
                let (mut seqs, mut pos) = (Vec::new(), None);
                for e in r.evidence_of(&[rid]).map_err(|e| e.to_string())? {
                    let si = (e.episode.0 as usize).saturating_sub(1);
                    pos = q.sessions.get(si).map(|x| x.pos).or(pos);
                    match by_turn.get(&(si, e.seq + 1)) {
                        Some(&idx) => turns.push(idx),
                        None => seqs.push(e.seq),
                    }
                }
                let proxy = by_turn_first.get(&(pos.unwrap_or(usize::MAX))).copied();
                for idx in turns.iter().copied().chain(if turns.is_empty() { proxy } else { None }) {
                    if !ranked.contains(&idx) {
                        ranked.push(idx);
                    }
                }
                facts.push(json!({
                    "rank": facts.len() + 1, "text": mem.text, "valid_from": mem.valid_from.as_ref().map(agent_memory_core::proto::time::timestamp_ms),
                    "pos": pos, "turns": turns.iter().map(|&i| ids[i].clone()).collect::<Vec<_>>(), "assistant_seqs": seqs,
                    "ref": mem.r#ref, "kind": mem.kind,
                    "triple": mem.triple.as_ref().map(|t| json!([t.subject, t.predicate, t.object])),
                    "valid_to": mem.valid_to.as_ref().map(agent_memory_core::proto::time::timestamp_ms),
                }));
                continue;
            }
            let idx = mem
                .tags
                .iter()
                .find_map(|t| by_tag.get(t).copied())
                .or_else(|| by_ref.get(&mem.r#ref).copied());
            let Some(idx) = idx else {
                tag_misses += 1;
                continue;
            };
            if let Some(r) = by_ref.get(&mem.r#ref) {
                if *r != idx {
                    ref_mismatch += 1;
                }
            }
            if !ranked.contains(&idx) {
                ranked.push(idx);
            }
        }
        let rec = json!({
            "memories": mems.len(), "turns": ranked.len(), "facts": facts.len(), "truncated": m.truncated, "dropped": m.dropped,
            "degraded": m.degraded, "warnings": m.warnings, "tokens": m.tokens, "status": status,
        });
        Ok((ranked, facts, rec, ms))
    };
    for c in s.conditions {
        engine.set_recall_generators(c.generators);
        engine.set_lexical_config(c.lexical);
        engine.set_fusion_config(c.fusion);
        engine.set_recall_tuning(c.tuning);
        let (ranked, facts, rec, ms) = recall(&engine)?;
        out.facts.push(facts);
        out.metrics.push(metrics::metrics_for(&ranked, &ids));
        out.rankings.push(ranked.iter().map(|&i| ids[i].clone()).collect());
        out.recall_ms.push(ms);
        cond_records.push(json!({"condition": c.name, "ms": ms, "result": rec}));
    }
    engine.set_recall_generators(Generators::ALL);
    engine.set_lexical_config(None);
    engine.set_recall_tuning(None);
    for f in s.grid {
        engine.set_fusion_config(Some(*f));
        let (ranked, _, _, ms) = recall(&engine)?;
        out.grid.push(metrics::metrics_for(&ranked, &ids));
        out.grid_ms.push(ms);
    }
    engine.set_fusion_config(None);
    let evidence: Vec<usize> = ids
        .iter()
        .enumerate()
        .filter(|(_, d)| d.contains("answer"))
        .map(|(i, _)| i)
        .collect();
    let chunked = q
        .sessions
        .iter()
        .flat_map(|s| &s.user_turns)
        .filter(|t| t.text.len() > data::CHUNK_MAX)
        .count();
    out.record = json!({
        "question_id": q.id, "question_type": q.qtype, "scored": q.scored(), "agent": agent,
        "sessions": q.sessions.len(), "user_turns": ids.len(), "evidence_turns": evidence.len(),
        "remembers": planned.len(), "chunked_turns": chunked, "dropped_pieces": dropped_pieces,
        "refused": refused, "refused_codes": codes, "reused_store": reused,
        "ingest_ms": ingest_ms, "settle_ms": settle_ms, "settle_jobs": jobs,
        "question_before_last_session": q.question_date_ms < last_at,
        "tag_misses": tag_misses, "ref_mismatches": ref_mismatch,
        "conditions": cond_records, "episodes": s.episodes, "extraction": extraction,
    });
    Ok(out)
}
