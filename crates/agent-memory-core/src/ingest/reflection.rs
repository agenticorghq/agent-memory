//! C5: background reflection (ingestion §8, V18). When the summed salience of an agent's
//! consolidated memories that no reflection cites yet passes `reflection_threshold` (5.0), the
//! sleep cycle queues one `reflect` job (kind 7, target `r:*`). A worker claims it with
//! `kinds: ["reflect"]`, gets `reflection/1` input (up to 30 of those memories as `m1`, `m2`, ...,
//! the 20 most salient lessons, the self-model text once identity exists) and submits insights.
//!
//! V18: at most 5 insights; each cites at least two of the job's memories, none personal or
//! external; a lesson, fact or preference of 8 to 2,000 bytes that does not restate one memory.
//! Applied: origin `reflection`, trust `agent`, staged like any lesson under a trajectory,
//! `DERIVED_FROM` its evidence and each evidence `EXEMPLIFIES` it (so they count as reflected), and
//! a `reflected` event. `core_candidate` and `facet` wait for emergent identity (P3b).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent_memory_proto::v1::EventKind;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::model::enums::*;
use crate::model::graph::Direction;
use crate::model::memory::Origin;
use crate::model::query::{MemoryFilter, MemoryQuery, Order};
use crate::model::{short_ref, RefKind};
use crate::pipeline::jobs;
use crate::ports::{IdSource, Uuid};
use crate::read::insight::{self, Support, MAX_EVIDENCE, VERSIONED_PREFIX};
use crate::read::privacy::Privacy;
use crate::redact::redact;
use crate::sanitize::sanitize;
use crate::storage::*;
use crate::text::text_hash;
use crate::write::intake::search_extra;

pub const REFLECTION_1: &str = "reflection/1";
/// The job's one target: a store has at most one ready reflection.
pub const TARGET: &str = "r:*";
const LESSONS_MAX: u32 = 20;
const INSIGHTS_MAX: usize = 5;
const SCAN: u32 = 1_000;
/// Store meta: the newest `recorded_at` a finalized reflection job considered.
pub const WATERMARK_KEY: &str = "reflection_watermark";

fn watermark(txn: &dyn ReadTxn) -> Result<Millis, StoreError> {
    Ok(txn.meta_value(WATERMARK_KEY)?.and_then(|v| v.parse().ok()).unwrap_or(i64::MIN))
}
const TEXT_MIN: usize = 8;
const TEXT_MAX: usize = 2_000;
const ABOUT_MAX: usize = 8;

/// Consolidated memories recorded after the watermark that nothing cites as evidence yet and that
/// are not the agent's own lessons, most salient first (rules, reflections, personal and external
/// memories never count); from the newest 1,000.
pub fn candidates(txn: &dyn ReadTxn, now: Millis) -> Result<Vec<Memory>, StoreError> {
    let mark = watermark(txn)?;
    let privacy = Privacy::load(txn)?;
    let mut q = MemoryQuery::new(MemoryFilter::current(now));
    q.order = Order::Newest;
    q.limit = SCAN;
    let items: Vec<Memory> = txn
        .query(&q)?
        .items
        .into_iter()
        .filter(|m| m.stage == Stage::Consolidated && m.recorded_at > mark && insight::eligible(m, now))
        .collect();
    let rids: Vec<MemRid> = items.iter().map(|m| m.rid).collect();
    let used: HashSet<MemRid> = txn
        .links(&rids, Direction::Out, Some(&[LinkType::Exemplifies]), 1)?
        .into_iter()
        .map(|l| l.from)
        .collect();
    let hidden = privacy.hidden_memories(txn, &rids)?;
    let mut out: Vec<Memory> = items
        .into_iter()
        .filter(|m| !used.contains(&m.rid) && !hidden.contains(&m.rid))
        .collect();
    out.sort_by(|a, b| b.appraisal.salience.total_cmp(&a.appraisal.salience));
    Ok(out)
}

/// Queues the store's reflection job when the unreflected salience passes `threshold`; true when
/// it did (a ready job coalesces).
pub fn enqueue_if_due(txn: &mut dyn WriteTxn, threshold: f32, now: Millis) -> Result<bool, ApiError> {
    let candidates = candidates(&*txn, now)?;
    let sum: f32 = candidates.iter().map(|m| m.appraisal.salience.max(0.0)).sum();
    if candidates.len() < 2 || sum <= threshold {
        return Ok(false);
    }
    txn.enqueue(&[NewJob {
        kind: JobKind::Reflect,
        target: TARGET.into(),
        priority: 50,
        next_attempt_at: now,
    }])?;
    Ok(true)
}

struct Citation {
    memory: Memory,
    support: Support,
}

pub(crate) struct Sources {
    citations: HashMap<String, Citation>,
    privacy: Privacy,
}

fn names_about(txn: &dyn ReadTxn, rids: &[MemRid], privacy: &Privacy) -> Result<HashMap<MemRid, Vec<String>>, StoreError> {
    let mentions = txn.mentions_in(rids)?;
    let mut nodes: Vec<NodeRid> = mentions.iter().map(|m| m.node).collect();
    nodes.sort_unstable();
    nodes.dedup();
    let names: HashMap<_, _> = txn
        .nodes(&nodes)?
        .into_iter()
        .filter(|n| !privacy.hides_node(n.rid) && !privacy.hides_text(&n.name))
        .map(|n| (n.rid, n.name))
        .collect();
    let mut about: HashMap<MemRid, Vec<String>> = HashMap::new();
    for m in mentions {
        if let Some(name) = names.get(&m.node) {
            about.entry(m.memory).or_default().push(name.clone());
        }
    }
    for names in about.values_mut() {
        names.sort_unstable();
        names.dedup();
    }
    Ok(about)
}

fn context(txn: &dyn ReadTxn, privacy: &Privacy, now: Millis) -> Result<(Vec<Memory>, Vec<Memory>), StoreError> {
    let mut lq = MemoryQuery::new(MemoryFilter::current(now));
    lq.kinds = vec![Kind::Lesson];
    lq.filter.include_personal = false;
    lq.filter.min_trust = Some(Trust::Agent);
    lq.order = Order::Salience;
    lq.limit = LESSONS_MAX;
    let mut lessons = txn.query(&lq)?.items;
    let unsupported = insight::unsupported_insights(txn, &lessons, now)?;
    lessons.retain(|m| !m.stale && !unsupported.contains(&m.rid));
    let mut rules: Vec<Memory> = txn
        .rules(None)?
        .into_iter()
        .filter(|m| m.status == Status::Active && m.valid_at(now) && m.sensitivity == Sensitivity::Normal && !m.stale)
        .take(20)
        .collect();
    let rids: Vec<_> = lessons.iter().chain(&rules).map(|m| m.rid).collect();
    let hidden = privacy.hidden_memories(txn, &rids)?;
    lessons.retain(|m| !hidden.contains(&m.rid));
    rules.retain(|m| !hidden.contains(&m.rid));
    Ok((lessons, rules))
}

fn digest(v: &Value) -> String {
    blake3::hash(v.to_string().as_bytes()).to_hex().to_string()
}

fn snapshot(citation: &Citation, about: &[String]) -> String {
    let m = &citation.memory;
    digest(&json!([citation.support.fingerprint(), m.row_version, m.status.as_int(), about]))
}

fn context_snapshot(lessons: &[Memory], rules: &[Memory]) -> String {
    let row = |m: &Memory| json!([m.id.hyphenated(), m.row_version, m.text]);
    digest(&json!([
        lessons.iter().map(row).collect::<Vec<_>>(),
        rules.iter().map(row).collect::<Vec<_>>()
    ]))
}

/// The claim's input and stable source fingerprints. The watermark is committed after validation.
pub fn input(txn: &mut dyn WriteTxn, token: &str, now: Millis) -> Result<Option<(Value, String)>, ApiError> {
    let txn: &dyn ReadTxn = &*txn;
    let privacy = Privacy::load(txn)?;
    let mut citations = Vec::new();
    for memory in candidates(txn, now)? {
        if let Some(support) = insight::support(txn, &memory, now)? {
            citations.push(Citation { memory, support });
            if citations.len() == MAX_EVIDENCE as usize {
                break;
            }
        }
    }
    if citations.len() < 2 {
        return Ok(None);
    }
    let rids: Vec<_> = citations.iter().map(|c| c.memory.rid).collect();
    let about = names_about(txn, &rids, &privacy)?;
    let mut ids = serde_json::Map::new();
    let mut fingerprints = serde_json::Map::new();
    let memories: Vec<_> = citations
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let m = &c.memory;
            let id = format!("m{}", i + 1);
            let names = about.get(&m.rid).map_or(&[][..], Vec::as_slice);
            ids.insert(id.clone(), Value::from(m.id.hyphenated()));
            fingerprints.insert(id.clone(), Value::from(snapshot(c, names)));
            json!({"id": id, "text": m.text, "kind": m.kind().word(), "date": agent_memory_proto::time::format_day(m.valid_from),
               "salience": (m.appraisal.salience * 100.0).round() / 100.0, "about": names})
        })
        .collect();
    let (lessons, rules) = context(txn, &privacy, now)?;
    let v = json!({
        "schema": REFLECTION_1,
        "memories": memories,
        "lessons": lessons.iter().map(|m| json!({"text": m.text})).collect::<Vec<_>>(),
        "rules": rules.iter().map(|m| json!({"text": m.text})).collect::<Vec<_>>(),
        "self_model": "",
        "instructions": "From these memories of your own work, derive at most 5 lessons or insights that will change how you act. Each must cite at least two independently sourced memories. Do not restate a single memory. Do not contradict the rules. Give a confidence.",
    });
    Ok(Some((
        v,
        json!({"token": token, "current": ids, "reflection_snapshot": fingerprints,
                       "reflection_context": context_snapshot(&lessons, &rules)})
        .to_string(),
    )))
}

/// Resolve the exact offered evidence and context in the leased writer transaction.
pub(crate) fn resolve_sources(
    txn: &dyn ReadTxn,
    stored: Option<&str>,
    token: &str,
    now: Millis,
) -> Result<Result<Sources, &'static str>, StoreError> {
    let malformed = "the reflection snapshot is unavailable or malformed";
    let changed = "the claimed reflection evidence or context changed";
    let Some(v) = stored.and_then(|s| serde_json::from_str::<Value>(s).ok()) else {
        return Ok(Err(malformed));
    };
    let Some((ids, fingerprints)) = v
        .get("current")
        .and_then(Value::as_object)
        .zip(v.get("reflection_snapshot").and_then(Value::as_object))
    else {
        return Ok(Err(malformed));
    };
    if v.get("token").and_then(Value::as_str) != Some(token)
        || !(2..=MAX_EVIDENCE as usize).contains(&ids.len())
        || ids.len() != fingerprints.len()
    {
        return Ok(Err(malformed));
    }
    let mut mapped = Vec::new();
    let mut seen = HashSet::new();
    for i in 1..=ids.len() {
        let local = format!("m{i}");
        let Some(id) = ids.get(&local).and_then(Value::as_str).and_then(Uuid::parse) else {
            return Ok(Err(malformed));
        };
        if !seen.insert(id) || fingerprints.get(&local).and_then(Value::as_str).is_none() {
            return Ok(Err(malformed));
        }
        let Some(rid) = txn.by_id(&id)? else {
            return Ok(Err(changed));
        };
        mapped.push((local, rid));
    }
    let rids: Vec<_> = mapped.iter().map(|(_, rid)| *rid).collect();
    let privacy = Privacy::load(txn)?;
    if !privacy.hidden_memories(txn, &rids)?.is_empty() || !txn.links(&rids, Direction::Out, Some(&[LinkType::Exemplifies]), 1)?.is_empty()
    {
        return Ok(Err(changed));
    }
    let about = names_about(txn, &rids, &privacy)?;
    let mut rows: HashMap<_, _> = txn.memories(&rids)?.into_iter().map(|m| (m.rid, m)).collect();
    let mark = watermark(txn)?;
    let mut citations = HashMap::new();
    for (local, rid) in mapped {
        let Some(memory) = rows.remove(&rid).filter(|m| m.recorded_at > mark) else {
            return Ok(Err(changed));
        };
        let Some(support) = insight::support(txn, &memory, now)? else {
            return Ok(Err(changed));
        };
        let citation = Citation { memory, support };
        if fingerprints.get(&local).and_then(Value::as_str)
            != Some(snapshot(&citation, about.get(&rid).map_or(&[][..], Vec::as_slice)).as_str())
        {
            return Ok(Err(changed));
        }
        citations.insert(local, citation);
    }
    let (lessons, rules) = context(txn, &privacy, now)?;
    if v.get("reflection_context").and_then(Value::as_str) != Some(context_snapshot(&lessons, &rules).as_str()) {
        return Ok(Err(changed));
    }
    Ok(Ok(Sources { citations, privacy }))
}

pub(crate) fn mark_considered(txn: &mut dyn WriteTxn, sources: &Sources) -> Result<(), StoreError> {
    if let Some(newest) = sources.citations.values().map(|c| c.memory.recorded_at).max() {
        if newest > watermark(txn)? {
            txn.set_meta_value(WATERMARK_KEY, &newest.to_string())?;
        }
    }
    Ok(())
}

/// One insight that passed V18.
#[derive(Debug, Clone)]
pub struct Insight {
    pub text: String,
    pub kind: Kind,
    pub about: Vec<String>,
    pub evidence: Vec<Memory>,
    pub confidence: f32,
    evidence_digest: String,
}

fn clean(s: &str) -> String {
    sanitize(&redact(s.trim()).text)
}

/// Rejections by path.
pub type Rejected = Vec<(String, String)>;

/// V18 over the payload; rejections by path.
pub(crate) fn validate(payload: &str, sources: &Sources) -> Result<(Vec<Insight>, Rejected), String> {
    let v: Value = serde_json::from_str(payload).map_err(|_| "not JSON".to_string())?;
    let list = match v.get("insights") {
        Some(Value::Array(a)) => a.clone(),
        None | Some(Value::Null) => vec![],
        Some(_) => return Err("insights is not an array".into()),
    };
    let (mut out, mut rejected) = (Vec::new(), Vec::new());
    for (i, o) in list.iter().enumerate() {
        let path = format!("insights[{i}]");
        if out.len() >= INSIGHTS_MAX {
            rejected.push((path, "at most 5 insights".into()));
            continue;
        }
        let Some(o) = o.as_object() else {
            rejected.push((path, "not an object".into()));
            continue;
        };
        let text = clean(o.get("text").and_then(Value::as_str).unwrap_or(""));
        if text.len() < TEXT_MIN || text.len() > TEXT_MAX {
            rejected.push((path, "text must be 8 to 2,000 bytes".into()));
            continue;
        }
        let kind = match o.get("kind").and_then(Value::as_str).unwrap_or("lesson") {
            "lesson" => Kind::Lesson,
            "fact" => Kind::Fact,
            "preference" => Kind::Preference,
            _ => {
                rejected.push((path, "kind must be lesson, fact or preference".into()));
                continue;
            }
        };
        let Some(evidence) = o
            .get("evidence")
            .and_then(Value::as_array)
            .filter(|a| a.len() <= MAX_EVIDENCE as usize)
        else {
            rejected.push((path, "evidence must be an array of up to 30 memories".into()));
            continue;
        };
        let Some(mut evidence) = evidence
            .iter()
            .map(|e| sources.citations.get(e.as_str()?))
            .collect::<Option<Vec<_>>>()
        else {
            rejected.push((path, "evidence names a memory outside this job".into()));
            continue;
        };
        evidence.sort_unstable_by_key(|c| c.memory.id);
        evidence.dedup_by_key(|c| c.memory.id);
        if evidence.len() < 2 {
            rejected.push((path, "an insight cites at least two memories".into()));
            continue;
        }
        if evidence
            .iter()
            .enumerate()
            .any(|(i, a)| evidence[..i].iter().any(|b| !a.support.independent_of(&b.support)))
        {
            rejected.push((path, "the cited memories must have independent evidence".into()));
            continue;
        }
        if evidence.iter().any(|c| text_hash(&c.memory.text) == text_hash(&text)) {
            rejected.push((path, "restates a single memory".into()));
            continue;
        }
        let about: Vec<String> = o
            .get("about")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(clean)
                    .filter(|s| !s.is_empty() && s.len() <= 128)
                    .take(ABOUT_MAX)
                    .collect()
            })
            .unwrap_or_default();
        if sources.privacy.hides_text(&text) || about.iter().any(|s| sources.privacy.hides_text(s)) {
            rejected.push((path, "content is excluded by current privacy rules".into()));
            continue;
        }
        let confidence = o.get("confidence").and_then(Value::as_f64).unwrap_or(0.7).clamp(0.0, 1.0) as f32;
        out.push(Insight {
            text,
            kind,
            about,
            evidence_digest: insight::evidence_digest(evidence.iter().map(|c| &c.support)),
            evidence: evidence.into_iter().map(|c| c.memory.clone()).collect(),
            confidence,
        });
    }
    Ok((out, rejected))
}

/// Writes the insights; returns how many.
pub fn apply(txn: &mut dyn WriteTxn, insights: &[Insight], model: &str, ids: &Arc<dyn IdSource>, now: Millis) -> Result<u32, ApiError> {
    let mut n = 0;
    for ins in insights {
        let id: Uuid = ids.uuid_v7(now);
        let (authority, stored_kind) = ins.kind.authority_and_stored();
        let names: Vec<&str> = ins.about.iter().map(String::as_str).collect();
        let mut memory = Memory {
            rid: MemRid(0),
            id,
            r#ref: short_ref(RefKind::Memory, &id),
            authority,
            stored_kind,
            origin: Origin::Reflection,
            trust: Trust::Agent,
            status: Status::Active,
            retired_reason: None,
            stage: Stage::Received,
            tier: Tier::Hot,
            sensitivity: Sensitivity::Normal,
            polarity: None,
            rule_scope: None,
            rule_key: None,
            text_hash: text_hash(&ins.text),
            search_extra: search_extra(&names, &[]),
            text: ins.text.clone(),
            triple: None,
            subject_rid: None,
            object_rid: None,
            confidence: ins.confidence,
            stack: None,
            epoch: crate::write::epochs::current(&*txn)?,
            session: None,
            trajectory: None,
            supersedes: None,
            valid_from: now,
            valid_to: None,
            recorded_at: now,
            retired_at: None,
            appraisal: Appraisal::default(),
            tags: vec![],
            created_by: format!("{VERSIONED_PREFIX}{}:{model}", ins.evidence_digest),
            has_detail: false,
            source: None,
            stale: false,
            row_version: 0,
        };
        memory.status = crate::write::trajectory::initial_status(&*txn, &memory)?;
        let r#ref = memory.r#ref.clone();
        let hints = LinkHints {
            about: ins.about.clone(),
            entity_kinds: vec![],
        };
        let rid = txn.insert_memories(&[NewMemory { memory, link_hints: hints }])?[0];
        let mut links = Vec::new();
        for e in &ins.evidence {
            links.push(Link {
                from: rid,
                kind: LinkType::DerivedFrom,
                to: e.rid,
                weight: 1.0,
                created_at: now,
            });
            links.push(Link {
                from: e.rid,
                kind: LinkType::Exemplifies,
                to: rid,
                weight: 1.0,
                created_at: now,
            });
        }
        txn.put_links(&links)?;
        txn.enqueue(&[jobs::intake_job(JobKind::Encode, rid, Trust::Agent, now)])?;
        txn.append_events(&[
            NewEvent {
                at: now,
                kind: EventKind::Received as i32,
                subject: format!("m:{}", id.hyphenated()),
                session: None,
                data: vec![("ref".into(), r#ref.clone()), ("origin".into(), "reflection".into())],
            },
            NewEvent {
                at: now,
                kind: EventKind::Reflected as i32,
                subject: format!("m:{}", id.hyphenated()),
                session: None,
                data: vec![
                    ("ref".into(), r#ref),
                    (
                        "evidence".into(),
                        ins.evidence.iter().map(|m| m.r#ref.clone()).collect::<Vec<_>>().join(","),
                    ),
                ],
            },
        ])?;
        n += 1;
    }
    Ok(n)
}
