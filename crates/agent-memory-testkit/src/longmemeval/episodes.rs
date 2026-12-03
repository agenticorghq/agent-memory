//! Sessions as episodes (improvement cycle I2): each LongMemEval session is captured as one
//! episode (every turn, user and assistant, at the session's date), next to the raw user-turn
//! memories the retrieval runs already write. `extract_sessions` extracts a set of unique
//! sessions in a scratch store so the outputs are recorded once per session and replayed by every
//! question that has it.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::time::ms_timestamp;
use agent_memory_core::proto::v1::{
    capture_event, AgentCreateInput, AgentCreateRequest, CaptureEvent, CaptureInput, CaptureRequest, CapturedMessage, EpisodeEvent,
    RequestMeta, Session as WireSession, Trust,
};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_extract::{Extractor, Worker};
use prost::Message;
use serde_json::{json, Value};

use super::agent::session_tag;
use super::data::{Question, Session};

/// The episode of a session: the whole conversation at the session's date.
pub fn capture_request(agent: &str, s: &Session) -> CaptureRequest {
    CaptureRequest {
        meta: Some(RequestMeta {
            agent: agent.into(),
            session: Some(WireSession {
                id: format!("lme-{}", &session_tag(&s.id)[5..]),
                ..Default::default()
            }),
            content_trust: Some(Trust::Person as i32),
            ..Default::default()
        }),
        input: Some(CaptureInput {
            events: vec![CaptureEvent {
                at: Some(ms_timestamp(s.date_ms)),
                event: Some(capture_event::Event::Episode(EpisodeEvent {
                    messages: s
                        .messages
                        .iter()
                        .take(200)
                        .map(|m| CapturedMessage {
                            role: m.role.clone(),
                            text: m.text.clone(),
                            ..Default::default()
                        })
                        .collect(),
                })),
            }],
            hook: None,
        }),
    }
}

/// Captures a session's episode; `Err` names the failure.
pub fn capture_session(engine: &Engine, caller: &Caller, agent: &str, s: &Session) -> Result<(), String> {
    let r = engine.handle(caller, "Capture", &capture_request(agent, s).encode_to_vec());
    if r.ok() {
        Ok(())
    } else {
        let e = r.raw().error.unwrap_or_default();
        Err(format!("{agent}: capture of a session failed: {} {}", e.code, e.message))
    }
}

/// A session's identity across questions: its id, date and the hash of its turns.
fn session_key(s: &Session) -> String {
    let mut h = blake3::Hasher::new();
    h.update(s.id.as_bytes());
    h.update(&s.date_ms.to_be_bytes());
    for m in &s.messages {
        h.update(&(m.text.len() as u64).to_be_bytes());
        h.update(m.role.as_bytes());
        h.update(m.text.as_bytes());
    }
    h.finalize().to_hex().to_string()
}

/// Every unique session of the questions, in the order first seen.
pub fn unique_sessions(questions: &[&Question]) -> Vec<Session> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for q in questions {
        for s in &q.sessions {
            if seen.insert(session_key(s)) {
                out.push(s.clone());
            }
        }
    }
    out
}

/// A deterministic sample: `evidence` sessions (`answer_...`, one per question, questions taken
/// round-robin over the question types) and `other` sessions (the first distractor of further
/// questions).
pub fn pick_sessions(questions: &[&Question], evidence: usize, other: usize) -> Vec<Session> {
    let mut by_type: BTreeMap<&str, Vec<&Question>> = BTreeMap::new();
    for q in questions {
        by_type.entry(q.qtype.as_str()).or_default().push(q);
    }
    let mut order: Vec<&Question> = Vec::new();
    let mut i = 0;
    loop {
        let mut any = false;
        for v in by_type.values() {
            if let Some(q) = v.get(i) {
                order.push(q);
                any = true;
            }
        }
        if !any {
            break;
        }
        i += 1;
    }
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    for q in &order {
        if out.len() >= evidence {
            break;
        }
        if let Some(s) = q.sessions.iter().find(|s| s.id.contains("answer")) {
            if seen.insert(session_key(s)) {
                out.push(s.clone());
            }
        }
    }
    let mut n = 0;
    for q in order.iter().rev() {
        if n >= other {
            break;
        }
        if let Some(s) = q.sessions.iter().find(|s| !s.id.contains("answer")) {
            if seen.insert(session_key(s)) {
                out.push(s.clone());
                n += 1;
            }
        }
    }
    out
}

/// What an extraction run over sessions produced.
pub struct Run {
    pub stats: agent_memory_extract::WorkerStats,
    pub reports: Vec<agent_memory_extract::worker::JobReport>,
    pub sessions: usize,
    pub wall_s: f64,
}

/// Captures `sessions` as episodes in a scratch in-memory store and extracts them with
/// `extractor` (a recording one writes the cache). The outputs are applied to the scratch store
/// too, so the validator's verdict is measured exactly as in a real store.
pub fn extract_sessions(sessions: &[Session], extractor: Arc<dyn Extractor>, threads: usize) -> Result<(Run, Engine), String> {
    let cfg = EngineConfig {
        extract_jobs: true,
        commit_threads: 2,
        ..EngineConfig::default()
    };
    let backend = Arc::new(agent_memory_store_memory::MemoryBackend::new());
    let clock = Arc::new(VirtualClock::new(0));
    let engine = Engine::open(cfg, backend, clock.clone(), Arc::new(SeqIds::new(0x1_2e57)));
    let admin = Caller::admin("adm_extract");
    let agent = "lme-extract";
    let create = AgentCreateRequest {
        meta: Some(RequestMeta::default()),
        input: Some(AgentCreateInput {
            agent_id: Some(agent.into()),
            display_name: "LongMemEval extraction".into(),
            ..Default::default()
        }),
    };
    if !engine.handle(&admin, "AgentCreate", &create.encode_to_vec()).ok() {
        return Err("agent create failed".into());
    }
    // One clock instant per session keeps ids and order deterministic; the clock never goes back.
    let mut order: Vec<&Session> = sessions.iter().collect();
    order.sort_by_key(|s| s.date_ms);
    for s in order {
        clock.set(clock.now_ms_or(s.date_ms))?;
        capture_session(&engine, &admin, agent, s)?;
    }
    let t0 = Instant::now();
    let worker = Worker::new(&engine, extractor.as_ref(), "bench");
    let (stats, reports) = worker.run(threads, &[agent.to_string()]);
    Ok((
        Run {
            stats,
            reports,
            sessions: sessions.len(),
            wall_s: t0.elapsed().as_secs_f64(),
        },
        engine,
    ))
}

trait ClockExt {
    fn now_ms_or(&self, ms: i64) -> i64;
}

impl ClockExt for VirtualClock {
    fn now_ms_or(&self, ms: i64) -> i64 {
        use agent_memory_core::ports::Clock;
        self.now_ms().max(ms)
    }
}

/// A JSON summary of a run (no dataset text).
pub fn summary(run: &Run) -> Value {
    let s = &run.stats;
    let mut reasons: BTreeMap<String, u64> = BTreeMap::new();
    for r in &run.reports {
        for (_, why) in &r.rejected {
            let key: String = why.split(':').next().unwrap_or("").chars().take(24).collect();
            *reasons.entry(key).or_default() += 1;
        }
    }
    json!({
        "sessions": run.sessions, "jobs": s.jobs, "submitted": s.submitted, "failed": s.failed,
        "invalid_payloads": s.invalid_payloads, "memories": s.memories, "entities": s.entities,
        "superseded": s.superseded, "rejected": s.rejected, "rejected_by_rule": reasons,
        "input_tokens": s.usage.input_tokens, "output_tokens": s.usage.output_tokens, "wall_s": run.wall_s,
    })
}

/// Writes `value` pretty-printed.
pub fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    std::fs::write(path, text + "\n").map_err(|e| format!("{}: {e}", path.display()))
}
