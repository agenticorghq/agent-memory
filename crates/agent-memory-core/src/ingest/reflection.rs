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
use crate::redact::redact;
use crate::sanitize::sanitize;
use crate::storage::*;
use crate::text::text_hash;
use crate::write::intake::search_extra;

pub const REFLECTION_1: &str = "reflection/1";
/// The job's one target: a store has at most one ready reflection.
pub const TARGET: &str = "r:*";
const INPUT_MAX: usize = 30;
const LESSONS_MAX: u32 = 20;
const INSIGHTS_MAX: usize = 5;
const SCAN: u32 = 1_000;
/// Store meta: the newest `recorded_at` a reflection job has taken (memories up to it were
/// considered, cited or not, so a store does not reflect on the same memories again).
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
    let mut q = MemoryQuery::new(MemoryFilter::current(now));
    q.order = Order::Newest;
    q.limit = SCAN;
    let items: Vec<Memory> = txn
        .query(&q)?
        .items
        .into_iter()
        .filter(|m| {
            m.stage == Stage::Consolidated
                && m.recorded_at > mark
                && m.kind() != Kind::Rule
                && m.origin != Origin::Reflection
                && m.sensitivity == Sensitivity::Normal
                && m.trust != Trust::External
        })
        .collect();
    let rids: Vec<MemRid> = items.iter().map(|m| m.rid).collect();
    let used: std::collections::HashSet<MemRid> = txn
        .links(&rids, Direction::Out, Some(&[LinkType::Exemplifies, LinkType::DerivedFrom]), 1)?
        .into_iter()
        .map(|l| l.from)
        .collect();
    let mut out: Vec<Memory> = items.into_iter().filter(|m| !used.contains(&m.rid)).collect();
    out.sort_by(|a, b| b.appraisal.salience.total_cmp(&a.appraisal.salience));
    Ok(out)
}

/// Queues the store's reflection job when the unreflected salience passes `threshold`; true when
/// it did (a ready job coalesces).
pub fn enqueue_if_due(txn: &mut dyn WriteTxn, threshold: f32, now: Millis) -> Result<bool, ApiError> {
    let sum: f32 = candidates(&*txn, now)?.iter().map(|m| m.appraisal.salience.max(0.0)).sum();
    if sum <= threshold {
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

/// The claim's input and the local ids to store with the lease; `None` when nothing is left. The
/// watermark moves to the newest memory taken, so a second job never gets the same memories.
pub fn input(txn: &mut dyn WriteTxn, token: &str, now: Millis) -> Result<Option<(Value, String)>, ApiError> {
    let mut ms = candidates(&*txn, now)?;
    if ms.len() < 2 {
        return Ok(None);
    }
    ms.truncate(INPUT_MAX);
    if let Some(newest) = ms.iter().map(|m| m.recorded_at).max() {
        txn.set_meta_value(WATERMARK_KEY, &newest.to_string())?;
    }
    let txn: &dyn ReadTxn = &*txn;
    let rids: Vec<MemRid> = ms.iter().map(|m| m.rid).collect();
    let mentions = txn.mentions_in(&rids)?;
    let mut nodes: Vec<NodeRid> = mentions.iter().map(|m| m.node).collect();
    nodes.sort_by_key(|n| n.0);
    nodes.dedup();
    let names: std::collections::HashMap<NodeRid, String> = txn.nodes(&nodes)?.into_iter().map(|n| (n.rid, n.name)).collect();
    let mut map = serde_json::Map::new();
    let memories: Vec<Value> = ms
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let id = format!("m{}", i + 1);
            map.insert(id.clone(), Value::from(m.id.hyphenated()));
            let about: Vec<&str> = mentions
                .iter()
                .filter(|x| x.memory == m.rid)
                .filter_map(|x| names.get(&x.node).map(String::as_str))
                .collect();
            json!({"id": id, "text": m.text, "kind": m.kind().word(), "date": agent_memory_proto::time::format_day(m.valid_from),
                   "salience": (m.appraisal.salience * 100.0).round() / 100.0, "about": about})
        })
        .collect();
    let mut lq = MemoryQuery::new(MemoryFilter::current(now));
    lq.kinds = vec![Kind::Lesson];
    lq.order = Order::Salience;
    lq.limit = LESSONS_MAX;
    let lessons: Vec<Value> = txn.query(&lq)?.items.iter().map(|m| json!({"text": m.text})).collect();
    let rules: Vec<Value> = txn
        .rules(None)?
        .iter()
        .filter(|m| m.status == Status::Active && m.valid_to.is_none())
        .take(20)
        .map(|m| json!({"text": m.text}))
        .collect();
    let v = json!({
        "schema": REFLECTION_1,
        "memories": memories,
        "lessons": lessons,
        "rules": rules,
        "self_model": "",
        "instructions": "From these memories of your own work, derive at most 5 lessons or insights that will change how you act. Each must cite at least two memories. Do not restate a single memory. Do not contradict the rules. Give a confidence.",
    });
    Ok(Some((v, json!({"token": token, "current": map}).to_string())))
}

/// One insight that passed V18.
#[derive(Debug, Clone)]
pub struct Insight {
    pub text: String,
    pub kind: Kind,
    pub about: Vec<String>,
    pub evidence: Vec<Memory>,
    pub confidence: f32,
}

fn clean(s: &str) -> String {
    sanitize(&redact(s.trim()).text)
}

/// Rejections by path.
pub type Rejected = Vec<(String, String)>;

/// V18 over the payload; rejections by path.
pub fn validate(
    txn: &dyn ReadTxn,
    payload: &str,
    stored: Option<&str>,
    token: &str,
    now: Millis,
) -> Result<(Vec<Insight>, Rejected), String> {
    let v: Value = serde_json::from_str(payload).map_err(|_| "not JSON".to_string())?;
    let list = match v.get("insights") {
        Some(Value::Array(a)) => a.clone(),
        None | Some(Value::Null) => vec![],
        Some(_) => return Err("insights is not an array".into()),
    };
    let ids = super::projection::local_ids(stored, token);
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
            k => {
                rejected.push((path, format!("kind {k:?}: lesson, fact or preference")));
                continue;
            }
        };
        let mut evidence: Vec<Memory> = Vec::new();
        let mut bad = None;
        for e in o.get("evidence").and_then(Value::as_array).cloned().unwrap_or_default() {
            let local = e.as_str().unwrap_or("");
            let found = ids
                .iter()
                .find(|x| x.0 == local)
                .and_then(|x| txn.by_id(&x.1).ok().flatten())
                .and_then(|rid| txn.memories(&[rid]).ok()?.pop());
            match found {
                Some(m)
                    if m.valid_to.is_none_or(|t| t > now) && matches!(m.status, Status::Active | Status::Probation | Status::Suspect) =>
                {
                    if m.sensitivity != Sensitivity::Normal || m.trust == Trust::External {
                        bad = Some("personal or external evidence");
                        break;
                    }
                    if !evidence.iter().any(|x| x.rid == m.rid) {
                        evidence.push(m);
                    }
                }
                _ => {
                    bad = Some("evidence names a memory outside this job");
                    break;
                }
            }
        }
        if let Some(why) = bad {
            rejected.push((path, why.into()));
            continue;
        }
        if evidence.len() < 2 {
            rejected.push((path, "an insight cites at least two memories".into()));
            continue;
        }
        if evidence.iter().any(|m| text_hash(&m.text) == text_hash(&text)) {
            rejected.push((path, "restates a single memory".into()));
            continue;
        }
        let about = o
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
        let confidence = o.get("confidence").and_then(Value::as_f64).unwrap_or(0.7).clamp(0.0, 1.0) as f32;
        out.push(Insight {
            text,
            kind,
            about,
            evidence,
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
            created_by: format!("reflector:{model}"),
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
