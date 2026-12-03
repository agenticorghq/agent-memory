//! The extraction job's prompt input (`episode-extraction/1`, ingestion §7.2): the reference time,
//! the agent, the episode's messages, the known entities spotted in them and the current
//! memories touching those entities, with the short local ids the output may cite.

use std::collections::HashSet;

use serde_json::{json, Value};

use crate::engine::EngineConfig;
use crate::model::enums::Trust;
use crate::storage::*;
use crate::text::{name_key, text_hash};

/// Known entities and current memories offered at most (ingestion §7.2).
pub const MAX_KNOWN: usize = 50;
/// A message longer than this (characters) is cut in the prompt; the stored text is whole.
pub const MESSAGE_PROMPT_MAX: usize = 6_000;
/// Name candidates looked up per episode: word 1- to 3-grams of the messages.
const MAX_CANDIDATES: usize = 600;

/// What the engine remembers about an input to read the output back: the local ids it handed out.
#[derive(Debug, Clone, Default)]
pub struct Built {
    pub input: Value,
    /// `n1` → the node's ref.
    pub entities: Vec<(String, String)>,
    /// `c1` → the memory.
    pub current: Vec<(String, MemRid)>,
    pub episode: EpisodeRid,
    pub messages: u32,
    pub occurred_at: Millis,
}

fn candidates(messages: &[EpisodeMessage]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for m in messages {
        let words: Vec<&str> = m
            .text
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .collect();
        for n in 1..=3usize {
            for w in words.windows(n) {
                let key = name_key(&w.join(" "));
                if key.chars().count() >= 3 && seen.insert(key.clone()) {
                    out.push(key);
                    if out.len() >= MAX_CANDIDATES {
                        return out;
                    }
                }
            }
        }
    }
    out
}

fn cut(text: &str) -> String {
    if text.chars().count() <= MESSAGE_PROMPT_MAX {
        return text.to_string();
    }
    let mut s: String = text.chars().take(MESSAGE_PROMPT_MAX).collect();
    s.push_str(" [...]");
    s
}

/// Builds the input of an episode; `None` when the episode is gone.
pub fn build(txn: &dyn ReadTxn, rid: EpisodeRid, cfg: &EngineConfig, now: Millis) -> Result<Option<Built>, StoreError> {
    let Some((ep, messages)) = txn.episode(rid)? else { return Ok(None) };
    let mut nodes = txn.nodes_by_key(&candidates(&messages))?;
    nodes.sort_by_key(|n| n.rid);
    nodes.dedup_by_key(|n| n.rid);
    nodes.truncate(MAX_KNOWN);
    let entities: Vec<(String, String)> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (format!("n{}", i + 1), n.r#ref.clone()))
        .collect();
    let known: Vec<Value> = nodes
        .iter()
        .zip(&entities)
        .map(|(n, (id, _))| json!({"id": id, "name": n.name, "kind": n.kind}))
        .collect();
    let mut current: Vec<(String, MemRid)> = Vec::new();
    let mut current_json: Vec<Value> = Vec::new();
    if !nodes.is_empty() {
        let f = MemoryFilter::current(now);
        let edges = txn.edges(
            &f,
            &nodes.iter().map(|n| n.rid).collect::<Vec<_>>(),
            None,
            Direction::Both,
            Some(10),
        )?;
        let mut rids: Vec<MemRid> = edges.iter().map(|e| e.memory).collect();
        rids.sort();
        rids.dedup();
        let mut mems = txn.memories(&rids)?;
        mems.sort_by_key(|m| (std::cmp::Reverse(m.trust.rank()), m.rid));
        mems.truncate(MAX_KNOWN);
        for (i, m) in mems.iter().enumerate() {
            let id = format!("c{}", i + 1);
            let (s, p, o) = match &m.triple {
                Some(t) => (json!(t.subject), json!(t.predicate), json!(t.object)),
                None => (Value::Null, Value::Null, Value::Null),
            };
            current_json.push(json!({"ref": id, "kind": m.kind().word(), "trust": m.trust.word(),
                "subject": s, "predicate": p, "object": o, "text": m.text}));
            current.push((id, m.rid));
        }
    }
    let msgs: Vec<Value> = messages
        .iter()
        .map(|m| {
            let mut v = json!({"i": m.seq, "role": m.role, "source": source_word(m.source), "text": cut(&m.text)});
            if let (Some(name), Some(o)) = (&m.name, v.as_object_mut()) {
                o.insert("name".into(), json!(name));
            }
            v
        })
        .collect();
    let input = json!({
        "schema": super::schema::EPISODE_EXTRACTION_1,
        "reference_time": agent_memory_proto::time::format_ms(ep.occurred_at),
        "agent": {"purpose": cfg.extraction_purpose, "goals": []},
        "messages": msgs,
        "known_entities": known,
        "current_memories": current_json,
        "stack_tags": [],
    });
    Ok(Some(Built {
        input,
        entities,
        current,
        episode: rid,
        messages: messages.len() as u32,
        occurred_at: ep.occurred_at,
    }))
}

/// The word the prompt shows for a message's trust (`person`, `agent`, `external`, ...).
pub fn source_word(t: Trust) -> &'static str {
    t.word()
}

/// The hash of the gist as intake computes it, for matching a captured message to a memory.
pub fn gist_hash(text: &str) -> u64 {
    text_hash(text)
}
