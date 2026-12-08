//! The extraction job's prompt input (`episode-extraction/1`, ingestion §7.2): the reference time,
//! the agent, the episode's messages, the known entities spotted in them and the current
//! memories touching those entities, with the short local ids the output may cite.

use std::collections::HashSet;

use serde_json::{json, Value};

use crate::engine::EngineConfig;
use crate::model::enums::{Status, Trust};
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
    // T1: host-injected text (a carry-over document, a compaction summary) is never extracted.
    let messages: Vec<EpisodeMessage> = messages.into_iter().filter(|m| !m.injected).collect();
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

/// Why a stored mapping cannot be used at submit; the job is released to be claimed again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StaleRefs {
    /// No mapping was stored with the claim (cleared, or never recorded).
    Missing,
    /// The mapping does not belong to this lease or episode.
    Mismatch,
    /// A memory the extractor was offered no longer exists, or is no longer current.
    Memory(String),
    /// An entity the extractor was offered no longer exists.
    Entity(String),
    /// A person was forgotten in this store since the claim (V19): the extractor saw text that is
    /// redacted now; the job is claimed again against the redacted text.
    PrivacyEpoch,
}

impl StaleRefs {
    pub fn why(&self) -> String {
        match self {
            StaleRefs::Missing => "the local ids of this claim were not recorded".into(),
            StaleRefs::Mismatch => "the recorded local ids belong to another claim".into(),
            StaleRefs::Memory(c) => format!("the memory behind {c} changed since the claim"),
            StaleRefs::Entity(n) => format!("the entity behind {n} is gone since the claim"),
            StaleRefs::PrivacyEpoch => "a person was forgotten since the claim (privacy epoch changed)".into(),
        }
    }
}

/// The stable ids behind a claim's local ids (`cN` -> the memory's UUID, `nN` -> the node's ref),
/// stored with the leased job so a submit resolves them whatever happened since the claim.
pub fn encode_refs(txn: &dyn ReadTxn, built: &Built, token: &str) -> Result<String, StoreError> {
    let rids: Vec<MemRid> = built.current.iter().map(|c| c.1).collect();
    let by_rid: std::collections::HashMap<MemRid, crate::ports::Uuid> = txn.memories(&rids)?.into_iter().map(|m| (m.rid, m.id)).collect();
    let current: Vec<Value> = built
        .current
        .iter()
        .filter_map(|(c, rid)| by_rid.get(rid).map(|id| json!([c, id.hyphenated()])))
        .collect();
    Ok(json!({
        "epoch": txn.meta_value("privacy_epoch")?.unwrap_or_default(),
        "token": token,
        "episode": built.episode.0,
        "messages": built.messages,
        "occurred_at": built.occurred_at,
        "entities": built.entities.iter().map(|(n, r)| json!([n, r])).collect::<Vec<_>>(),
        "current": current,
    })
    .to_string())
}

/// Resolves a stored mapping against the current state: each `cN` is looked up by its memory's
/// UUID (never by a rid, which a purge may free for another memory) and must still be current.
pub fn resolve_refs(
    txn: &dyn ReadTxn,
    stored: Option<&str>,
    token: &str,
    episode: EpisodeRid,
    now: Millis,
) -> Result<Result<Built, StaleRefs>, StoreError> {
    let Some(v) = stored.and_then(|s| serde_json::from_str::<Value>(s).ok()) else {
        return Ok(Err(StaleRefs::Missing));
    };
    if v["token"] != token || v["episode"].as_u64() != Some(episode.0) {
        return Ok(Err(StaleRefs::Mismatch));
    }
    // V19: the privacy epoch at the claim must be the store's now.
    if v["epoch"].as_str().unwrap_or_default() != txn.meta_value("privacy_epoch")?.unwrap_or_default() {
        return Ok(Err(StaleRefs::PrivacyEpoch));
    }
    let pairs = |k: &str| -> Vec<(String, String)> {
        v[k].as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| Some((p[0].as_str()?.to_string(), p[1].as_str()?.to_string())))
            .collect()
    };
    let mut current = Vec::new();
    for (c, id) in pairs("current") {
        let live = match crate::ports::Uuid::parse(&id) {
            Some(u) => match txn.by_id(&u)? {
                Some(rid) => txn.memories(&[rid])?.into_iter().find(|m| m.id == u && is_current(m, now)),
                None => None,
            },
            None => None,
        };
        match live {
            Some(m) => current.push((c, m.rid)),
            None => return Ok(Err(StaleRefs::Memory(c))),
        }
    }
    let entities = pairs("entities");
    for (n, r) in &entities {
        if txn.node_by_ref(r)?.is_empty() {
            return Ok(Err(StaleRefs::Entity(n.clone())));
        }
    }
    Ok(Ok(Built {
        input: Value::Null,
        entities,
        current,
        episode,
        messages: v["messages"].as_u64().unwrap_or(0) as u32,
        occurred_at: v["occurred_at"].as_i64().unwrap_or(0),
    }))
}

/// What `build` offered (`MemoryFilter::current`): a live status, valid now.
fn is_current(m: &Memory, now: Millis) -> bool {
    matches!(m.status, Status::Active | Status::Probation | Status::Suspect) && m.valid_at(now)
}
