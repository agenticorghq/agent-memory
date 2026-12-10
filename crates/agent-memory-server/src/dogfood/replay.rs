//! `agent-memoryd dogfood replay`: real Claude Code conversations through a fresh in-process
//! engine, offline, written as a dogfood log (round 37, AM-ADR-120).
//!
//! Every person prompt of the transcripts, oldest first, on a virtual clock set to the prompt's
//! time: the agent first recalls with the prompt (as an agent told to recall before it answers
//! would), then remembers the prompt as an event of its session. The log then scores like a live
//! one, plus re-ask recall@k: when a prompt repeats one of an earlier session, did the recall made
//! for it return the earlier prompt's memory? No extractor and no judge: the memories are the
//! person's own words, so the number measures retrieval, not answers.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use agent_memory_core::ports::{Clock, SeqIds, VirtualClock};
use agent_memory_core::EngineConfig;
use agent_memory_core::{Caller, Engine};
use agent_memory_proto::v1::{
    AgentCreateInput, AgentCreateRequest, MemoryKind, RecallInput, RecallRequest, RememberInput, RememberRequest, RequestMeta, Session,
};
use prost::Message;
use serde_json::Value;

use super::Log;

/// A person's prompt from a transcript.
#[derive(Debug, Clone, PartialEq)]
pub struct Prompt {
    pub at: i64,
    pub session: String,
    pub text: String,
}

/// The most bytes of a prompt the memory's text keeps (the rest goes to its detail).
const TEXT_CUT: usize = 2_000;
const DETAIL_CUT: usize = 8_000;

fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// The prompts a person typed in one Claude Code transcript (JSON lines): user entries that are
/// not meta, not a sub-agent's, not a compaction summary, not only tool results, and not the
/// harness's own command echoes (`<command-name>`, `<local-command-stdout>`, caveats).
pub fn prompts_of(text: &str, fallback_session: &str) -> Vec<Prompt> {
    let mut out = Vec::new();
    for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        if v.get("type").and_then(Value::as_str) != Some("user")
            || v.get("isMeta").and_then(Value::as_bool) == Some(true)
            || v.get("isSidechain").and_then(Value::as_bool) == Some(true)
            || v.get("isCompactSummary").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        let content = &v["message"]["content"];
        let texts: Vec<&str> = match content {
            Value::String(s) => vec![s.as_str()],
            Value::Array(items) => items
                .iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect(),
            _ => vec![],
        };
        let text = texts.join("\n");
        let t = text.trim();
        if t.is_empty() || t.starts_with('<') || t.starts_with("Caveat:") || t.starts_with("[Request interrupted") {
            continue;
        }
        let Some(at) = v
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(|s| agent_memory_proto::time::parse_ms(s).ok())
        else {
            continue;
        };
        let session = v.get("sessionId").and_then(Value::as_str).unwrap_or(fallback_session).to_string();
        out.push(Prompt {
            at,
            session,
            text: t.to_string(),
        });
    }
    out
}

/// Every `*.jsonl` under `dir` (Claude Code keeps one per session under
/// `~/.claude/projects/<project>/`), sub-agent transcripts left out.
pub fn transcripts(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let rd = std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if p.file_name().and_then(|n| n.to_str()) != Some("subagents") {
                    stack.push(p);
                }
            } else if p.extension().and_then(|x| x.to_str()) == Some("jsonl") {
                out.push(p);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// What a replay did.
#[derive(Debug, Default)]
pub struct Summary {
    pub transcripts: usize,
    pub sessions: usize,
    pub prompts: usize,
    pub remembered: usize,
    pub refused: usize,
}

/// The replay's knobs.
pub struct Options {
    pub k: u32,
    pub embedder: Option<Arc<dyn agent_memory_core::ports::Embedder>>,
}

/// Replays `prompts` (any order: they are sorted by time) through a fresh engine on the memory
/// backend, writing the dogfood log to `log`.
pub fn run(prompts: &mut [Prompt], log: &Log, o: &Options) -> Result<Summary, String> {
    prompts.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.session.cmp(&b.session)));
    let start = prompts.first().map_or(0, |p| p.at);
    let clock = Arc::new(VirtualClock::new(start));
    let cfg = EngineConfig {
        commit_threads: 1,
        max_open_stores: 2,
        recall: agent_memory_core::config::RecallConfig {
            graph_waits_for_vector: true,
            deadline_ms: 10_000,
            ..Default::default()
        },
        ..EngineConfig::default()
    };
    let backend = Arc::new(agent_memory_store_memory::MemoryBackend::new());
    let mut engine = Engine::open(cfg, backend, clock.clone(), Arc::new(SeqIds::new(37)));
    if let Some(e) = &o.embedder {
        engine = engine.with_embedder(e.clone());
    }
    let admin = Caller::admin("adm_replay");
    let agent = "agt_replay".to_string();
    let create = AgentCreateRequest {
        meta: Some(RequestMeta::default()),
        input: Some(AgentCreateInput {
            agent_id: Some(agent.clone()),
            display_name: "dogfood replay".into(),
            ..Default::default()
        }),
    };
    let r = engine.handle(&admin, "AgentCreate", &create.encode_to_vec());
    if !r.ok() {
        return Err(format!("agent create failed: {:?}", r.raw().error));
    }
    let me = Caller::agent(agent.clone(), "dev_replay");
    let meta = |session: &str| RequestMeta {
        agent: agent.clone(),
        session: Some(Session {
            id: session.to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut s = Summary {
        prompts: prompts.len(),
        ..Default::default()
    };
    let mut sessions = std::collections::BTreeSet::new();
    for (turn, p) in prompts.iter().enumerate() {
        sessions.insert(p.session.clone());
        let turn = turn as i64;
        if p.at > clock.now_ms() {
            clock.set(p.at)?;
        }
        let req = RecallRequest {
            meta: Some(meta(&p.session)),
            input: Some(RecallInput {
                query: Some(cut(&p.text, TEXT_CUT).to_string()),
                k: Some(o.k),
                ..Default::default()
            }),
        }
        .encode_to_vec();
        let t = Instant::now();
        let reply = engine.handle(&me, "Recall", &req);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        log.call_turn("Recall", &req, &reply, ms, clock.now_ms(), Some(turn));

        let detail = (p.text.len() > TEXT_CUT).then(|| cut(&p.text, DETAIL_CUT).to_string());
        let req = RememberRequest {
            meta: Some(meta(&p.session)),
            input: Some(RememberInput {
                text: cut(&p.text, TEXT_CUT).to_string(),
                detail,
                kind: Some(MemoryKind::Event as i32),
                ..Default::default()
            }),
        }
        .encode_to_vec();
        let t = Instant::now();
        let reply = engine.handle(&me, "Remember", &req);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        log.call_turn("Remember", &req, &reply, ms, clock.now_ms(), Some(turn));
        let written = agent_memory_proto::v1::RememberOutput::decode(reply.raw().data.unwrap_or_default().as_slice())
            .ok()
            .and_then(|o| o.written.into_iter().next())
            .map(|w| w.r#ref);
        if written.is_some() {
            s.remembered += 1;
        } else {
            s.refused += 1;
        }
        log.prompt_turn(&agent, &p.session, &p.text, clock.now_ms(), turn, written.as_deref());
        // The memory is indexed (lexical, vector) before the next prompt, as a live server's
        // pipeline would have done in the minutes between two prompts.
        agent_memory_core::pipeline::control::drain(&engine, Some(&agent), Instant::now() + std::time::Duration::from_secs(60))
            .map_err(|e| format!("settle: {e:?}"))?;
    }
    s.sessions = sessions.len();
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_skip_meta_tools_sidechains_and_command_echoes() {
        let t = r#"{"type":"user","sessionId":"s1","timestamp":"2026-12-01T10:00:00Z","message":{"role":"user","content":"how do we rotate the TLS key?"}}
{"type":"assistant","sessionId":"s1","timestamp":"2026-12-01T10:00:05Z","message":{"role":"assistant","content":[{"type":"text","text":"run tls rotate"}]}}
{"type":"user","sessionId":"s1","timestamp":"2026-12-01T10:00:06Z","message":{"role":"user","content":[{"type":"tool_result","content":"ok"}]}}
{"type":"user","isMeta":true,"sessionId":"s1","timestamp":"2026-12-01T10:00:07Z","message":{"role":"user","content":"meta"}}
{"type":"user","isSidechain":true,"sessionId":"s1","timestamp":"2026-12-01T10:00:08Z","message":{"role":"user","content":"sub-agent task"}}
{"type":"user","sessionId":"s1","timestamp":"2026-12-01T10:00:09Z","message":{"role":"user","content":"<command-name>/clear</command-name>"}}
{"type":"user","sessionId":"s1","timestamp":"2026-12-01T10:01:00Z","message":{"role":"user","content":[{"type":"text","text":"and the pins?"}]}}
not json"#;
        let ps = prompts_of(t, "file");
        assert_eq!(ps.len(), 2);
        assert_eq!(ps[0].text, "how do we rotate the TLS key?");
        assert_eq!(ps[0].session, "s1");
        assert_eq!(ps[1].text, "and the pins?");
        assert_eq!(ps[1].at - ps[0].at, 60_000);
    }
}
