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

/// Every session id once (the first date it appears with): the dataset's sessions of one id are
/// the same conversation under different dates, and the recorded layer rebases the output.
pub fn unique_by_id(questions: &[&Question]) -> Vec<Session> {
    let mut seen = HashSet::new();
    questions
        .iter()
        .flat_map(|q| q.sessions.iter())
        .filter(|s| seen.insert(s.id.clone()))
        .cloned()
        .collect()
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
    /// The quality metrics of the run (see [`metrics`]).
    pub metrics: Value,
}

/// Captures `sessions` as episodes in a scratch in-memory store and extracts them with
/// `extractor` (a recording one writes the cache). The outputs are applied to the scratch store
/// too, so the validator's verdict is measured exactly as in a real store.
pub fn extract_sessions(
    sessions: &[Session],
    extractor: Arc<dyn Extractor>,
    threads: usize,
    profile: agent_memory_extract::prompt::Profile,
    date_events: bool,
) -> Result<(Run, Engine), String> {
    let cfg = EngineConfig {
        extract_jobs: true,
        date_events,
        commit_threads: 2,
        recall: agent_memory_core::config::RecallConfig {
            graph_waits_for_vector: true,
            deadline_ms: 10_000,
            ..Default::default()
        },
        ..EngineConfig::default()
    };
    let backend = Arc::new(agent_memory_store_memory::MemoryBackend::new());
    let handle = backend.clone();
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
    let captured: Vec<Session> = order.iter().map(|s| (*s).clone()).collect();
    for s in order {
        clock.set(clock.now_ms_or(s.date_ms))?;
        capture_session(&engine, &admin, agent, s)?;
    }
    let t0 = Instant::now();
    let mut worker = Worker::new(&engine, extractor.as_ref(), "bench");
    worker.profile = profile;
    let (stats, reports) = worker.run(threads, &[agent.to_string()]);
    let m = metrics(handle.as_ref(), agent, &captured, &reports, &stats)?;
    Ok((
        Run {
            stats,
            reports,
            sessions: sessions.len(),
            wall_s: t0.elapsed().as_secs_f64(),
            metrics: m,
        },
        engine,
    ))
}

/// The quality of an extraction run, from what the store holds (episodes are captured in date
/// order, so the n-th episode is the n-th session of `captured`).
///
/// - `evidence_turn_capture`: of the dataset's evidence turns (the user's `has_answer` turns), the
///   share cited by at least one applied memory; `sessions_any_captured` the same per session.
/// - `dated_events`: the share of event memories whose `valid_from` is not the session time.
/// - `entities_per_session`, `memories_per_session`, `assistant_only` (memories citing only
///   assistant messages), `validator_pass` (applied over proposed), tokens per session.
pub fn metrics(
    backend: &agent_memory_store_memory::MemoryBackend,
    agent: &str,
    captured: &[Session],
    reports: &[agent_memory_extract::worker::JobReport],
    stats: &agent_memory_extract::WorkerStats,
) -> Result<Value, String> {
    use agent_memory_core::model::enums::Kind;
    use agent_memory_core::storage::{Backend, EpisodeRid};
    let e = |x: agent_memory_core::storage::StoreError| x.to_string();
    let rec = backend
        .registry()
        .store_by_agent(&agent.to_string())
        .map_err(e)?
        .ok_or("no extraction store")?;
    let store = backend.open(&rec.id).map_err(e)?;
    let r = store.read().map_err(e)?;
    let (mut ev_turns, mut ev_hit, mut ev_sessions, mut ev_sessions_hit) = (0u64, 0u64, 0u64, 0u64);
    let (mut mems, mut events, mut events_dated, mut dated, mut assistant_only, mut user_cited) = (0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
    let (mut events_dated_day, mut mems_dated_day) = (0u64, 0u64);
    for (i, s) in captured.iter().enumerate() {
        let rid = EpisodeRid(i as u64 + 1);
        let Some((ep, msgs)) = r.episode(rid).map_err(e)? else { continue };
        let evidence = r.evidence_in(rid).map_err(e)?;
        let cited: std::collections::HashSet<u32> = evidence.iter().map(|x| x.seq).collect();
        let wanted: Vec<u32> = s.user_turns.iter().filter(|t| t.has_answer).map(|t| t.index - 1).collect();
        if !wanted.is_empty() {
            ev_sessions += 1;
            ev_turns += wanted.len() as u64;
            let hit = wanted.iter().filter(|w| cited.contains(w)).count() as u64;
            ev_hit += hit;
            ev_sessions_hit += u64::from(hit > 0);
        }
        let mut by_mem: BTreeMap<u64, Vec<u32>> = BTreeMap::new();
        for x in &evidence {
            by_mem.entry(x.memory.0).or_default().push(x.seq);
        }
        for (mem, seqs) in by_mem {
            let m = &r.memories(&[agent_memory_core::storage::MemRid(mem)]).map_err(e)?[0];
            mems += 1;
            let explicit = m.valid_from != ep.occurred_at;
            dated += u64::from(explicit);
            // By UTC day: a time of day on the session's own day is not an event date.
            let other_day = m.valid_from.div_euclid(86_400_000) != ep.occurred_at.div_euclid(86_400_000);
            mems_dated_day += u64::from(other_day);
            if m.kind() == Kind::Event {
                events += 1;
                events_dated += u64::from(explicit);
                events_dated_day += u64::from(other_day);
            }
            let roles: Vec<&str> = seqs
                .iter()
                .filter_map(|q| msgs.iter().find(|x| x.seq == *q))
                .map(|x| x.role.as_str())
                .collect();
            assistant_only += u64::from(!roles.is_empty() && roles.iter().all(|x| *x == "assistant"));
            user_cited += u64::from(roles.contains(&"user"));
        }
    }
    let n = captured.len().max(1) as f64;
    let pct = |a: u64, b: u64| {
        if b == 0 {
            Value::Null
        } else {
            json!(((a as f64 / b as f64) * 1000.0).round() / 10.0)
        }
    };
    let proposed: u64 = reports.iter().map(|x| u64::from(x.proposed)).sum();
    Ok(json!({
        "sessions": captured.len(),
        "evidence_turn_capture_pct": pct(ev_hit, ev_turns), "evidence_turns": ev_turns, "evidence_turns_cited": ev_hit,
        "evidence_sessions_any_captured_pct": pct(ev_sessions_hit, ev_sessions), "evidence_sessions": ev_sessions,
        "dated_events_pct": pct(events_dated, events), "events": events,
        "events_dated": events_dated, "events_dated_other_day": events_dated_day, "memories_dated_other_day": mems_dated_day, "memories": mems,
        "dated_events_other_day_pct": pct(events_dated_day, events), "memories_other_day_pct": pct(mems_dated_day, mems),
        "memories_with_explicit_valid_from_pct": pct(dated, mems),
        "entities_per_session": (stats.entities as f64 / n * 100.0).round() / 100.0,
        "memories_per_session": (mems as f64 / n * 100.0).round() / 100.0,
        "assistant_only_pct": pct(assistant_only, mems), "citing_user_pct": pct(user_cited, mems),
        "validator_pass_pct": pct(mems, proposed), "proposed": proposed, "applied": mems,
        "input_tokens_per_session": (stats.usage.input_tokens as f64 / n).round(),
        "output_tokens_per_session": (stats.usage.output_tokens as f64 / n).round(),
    }))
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
        "metrics": run.metrics,
    })
}

/// Writes `value` pretty-printed.
pub fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    std::fs::write(path, text + "\n").map_err(|e| format!("{}: {e}", path.display()))
}
