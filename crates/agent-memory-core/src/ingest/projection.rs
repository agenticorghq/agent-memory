//! C4a2: `projection/1` jobs (ingestion §9.3, §9.4, V17). A worker claims a `project` job, fetches
//! the chunk's text from the host (agent-memory never stores it), and submits the agent's
//! projection with the text for the quote check. Every projected memory is anchored to the chunk
//! and has origin `projection`; its trust is `agent`, or `system` when its `quote` is a verbatim
//! substring of hash-verified chunk text from a `system` or `admin` source. Rules from documents
//! are `projection_rules.rs` (C4b).

use std::sync::Arc;

use agent_memory_proto::v1::EventKind;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::model::enums::*;
use crate::model::source::{self, MemSource, Source, SourceAuthority, SourceChunk};
use crate::model::{short_ref, RefKind};
use crate::pipeline::jobs;
use crate::ports::IdSource;
use crate::read::privacy::Privacy;
use crate::redact::redact;
use crate::sanitize::sanitize;
use crate::storage::*;
use crate::text::text_hash;
use crate::write::intake::search_extra;
use crate::write::source_read::parse_target;

pub const PROJECTION_1: &str = "projection/1";
/// At most this many memories per section (ingestion §9.3).
const PER_SECTION: usize = 8;
const TEXT_MIN: usize = 8;
const TEXT_MAX: usize = 2_000;
/// Quotes and detail excerpts: at most 4 KiB per memory (§9.4).
const QUOTE_MAX: usize = 4_096;
const ABOUT_MAX: usize = 16;
const CURRENT_MAX: u32 = 50;
/// A quote that lifts trust is at least this long and appears in the memory's own text.
const QUOTE_MIN: usize = 12;

/// What a claim hands the worker, and what the submit checks against.
pub struct Job {
    pub source: Source,
    pub node_name: String,
    pub anchor: String,
    /// The chunk hash registered by `source read` (the source's content hash for `#`).
    pub hash: String,
    /// The current memories anchored to this chunk, by local id (`c1`, `c2`, ...).
    pub current: Vec<(String, Memory)>,
    /// C4b: the live rules this chunk yielded before.
    pub rules: Vec<Memory>,
    /// Historical rows also matter when a submit might revive or retire a rule.
    pub(super) previous_rules: Vec<Memory>,
    chunk: Option<SourceChunk>,
}

/// The job of a lease, or `None` when its source or chunk is gone (nothing to project).
pub fn job(txn: &dyn ReadTxn, target: &str, now: Millis) -> Result<Option<Job>, StoreError> {
    let Some((rid, anchor)) = parse_target(target) else {
        return Ok(None);
    };
    let Some(source) = txn.sources(&[rid])?.pop().filter(|s| s.state != 2) else {
        return Ok(None);
    };
    let Some(node) = txn.nodes(&[source.node])?.pop() else {
        return Ok(None);
    };
    let privacy = Privacy::load(txn)?;
    if privacy.hides_node(node.rid) || [&node.name, &source.uri, &anchor].into_iter().any(|s| privacy.hides_text(s)) {
        return Ok(None);
    }
    let chunk = if anchor == source::WHOLE {
        None
    } else {
        match txn.source_chunks(rid)?.into_iter().find(|c| c.anchor == anchor && c.state != 2) {
            Some(c) => Some(c),
            None => return Ok(None),
        }
    };
    let hash = chunk.as_ref().map_or_else(|| source.content_hash.clone(), |c| c.hash.clone());
    let mut q = crate::model::query::MemoryQuery::new(crate::model::query::MemoryFilter::current(now));
    q.source = Some(rid);
    q.anchor = Some(anchor.clone());
    q.limit = CURRENT_MAX;
    let current = txn.query(&q)?.items;
    let prefix = super::projection_rules::key_prefix(&source.uri, &anchor);
    let previous_rules: Vec<_> = txn
        .rules(None)?
        .into_iter()
        .filter(|r| r.rule_key.as_deref().is_some_and(|k| k.starts_with(&prefix)))
        .collect();
    let rids: Vec<_> = current.iter().chain(&previous_rules).map(|m| m.rid).collect();
    let hidden = privacy.hidden_memories(txn, &rids)?;
    let current = current
        .into_iter()
        .filter(|m| !hidden.contains(&m.rid))
        .enumerate()
        .map(|(i, m)| (format!("c{}", i + 1), m))
        .collect();
    let rules = previous_rules
        .iter()
        .filter(|r| crate::write::source_rules::live(r) && r.valid_at(now) && !hidden.contains(&r.rid))
        .cloned()
        .collect();
    Ok(Some(Job {
        rules,
        previous_rules,
        chunk,
        source,
        node_name: node.name,
        anchor,
        hash,
        current,
    }))
}

fn authority_word(a: SourceAuthority) -> &'static str {
    match a {
        SourceAuthority::None => "none",
        SourceAuthority::System => "system",
        SourceAuthority::Admin => "admin",
    }
}

/// The claim's `input_json`.
pub fn input(j: &Job) -> Value {
    json!({
        "schema": PROJECTION_1,
        "source": {
            "ref": j.source.r#ref, "uri": j.source.uri, "title": j.node_name, "kind": j.source.kind.word(),
            "version": j.source.version, "authority": authority_word(j.source.authority),
        },
        "chunks": [{"anchor": j.anchor, "hash": j.hash}],
        "first_read": j.anchor == source::WHOLE,
        "rule_policy": (["ignore", "propose", "adopt"].get(j.source.rule_policy as usize).copied().unwrap_or("ignore")),
        "rules": j.rules.iter().map(|r| json!({"text": r.text, "polarity": if r.polarity == Some(Polarity::Forbid) { "forbid" } else { "require" }})).collect::<Vec<_>>(),
        "current": j.current.iter().map(|(id, m)| json!({"id": id, "text": m.text, "kind": m.kind().word()})).collect::<Vec<_>>(),
        "instructions": "Record what you take from this section for your own work: at most 8 memories, each self-contained; for constraints and rules quote the exact sentence in `quote`; skip what you would simply look up again. For the whole document (#), say in `document.text` what it is, what it is for and your main takeaway.",
    })
}

/// The local ids stored with the lease: `c1` → the memory's id.
pub fn encode_refs(j: &Job, token: &str) -> String {
    json!({"token": token, "current": current_ids(j), "projection_snapshot": snapshot(j)}).to_string()
}

fn current_ids(j: &Job) -> serde_json::Map<String, Value> {
    j.current
        .iter()
        .map(|(id, m)| (id.clone(), Value::from(m.id.hyphenated())))
        .collect()
}

fn snapshot(j: &Job) -> String {
    let versions = |m: &Memory| {
        json!([
            m.id.hyphenated(),
            m.row_version,
            blake3::hash(m.text.as_bytes()).to_hex().as_str(),
            m.kind().word(),
            m.trust.as_int(),
            m.status.as_int(),
            m.valid_from,
            m.valid_to,
            m.stale
        ])
    };
    let mut previous_rules: Vec<_> = j.previous_rules.iter().collect();
    previous_rules.sort_unstable_by_key(|r| r.id.0);
    let binding = json!({
        "source": [j.source.id.hyphenated(), j.source.node.0, j.source.uri, j.source.version, j.source.content_hash,
                   j.source.kind.word(), j.source.authority as u8, j.source.rule_policy, j.source.state, j.source.asserted_by],
        "anchor": j.anchor, "hash": j.hash, "title": j.node_name,
        "chunk": j.chunk.as_ref().map(|c| json!([c.seen_version, c.state])),
        "current": j.current.iter().map(|(local, m)| json!([local, versions(m)])).collect::<Vec<_>>(),
        "rules": j.rules.iter().map(|r| r.id.hyphenated()).collect::<Vec<_>>(),
        "previous_rules": previous_rules.into_iter().map(versions).collect::<Vec<_>>(),
    });
    blake3::hash(binding.to_string().as_bytes()).to_hex().to_string()
}

/// Verify that the leased source, eligible replacement rows and applicable rules are still the
/// same in the submitting transaction.
pub(crate) fn snapshot_matches(j: &Job, stored: Option<&str>, token: &str) -> bool {
    let Some(v) = stored.and_then(|s| serde_json::from_str::<Value>(s).ok()) else {
        return false;
    };
    v.get("token").and_then(Value::as_str) == Some(token)
        && v.get("current").and_then(Value::as_object) == Some(&current_ids(j))
        && v.get("projection_snapshot").and_then(Value::as_str) == Some(snapshot(j).as_str())
}

/// The blake3 of `text` matches the registered hash (`<hex>`, `b3:<hex>` or `blake3:<hex>`).
pub fn hash_matches(registered: &str, text: &str) -> bool {
    let hex = blake3::hash(text.as_bytes()).to_hex().to_string();
    let r = registered
        .strip_prefix("blake3:")
        .or_else(|| registered.strip_prefix("b3:"))
        .unwrap_or(registered);
    r.eq_ignore_ascii_case(&hex)
}

/// A projected memory that passed V17.
#[derive(Debug, Clone)]
pub struct PMemory {
    pub text: String,
    pub kind: Kind,
    pub about: Vec<String>,
    pub detail: Option<String>,
    pub trust: Trust,
    pub supersedes: Vec<MemRid>,
}

#[derive(Debug, Default)]
pub struct Validated {
    pub memories: Vec<PMemory>,
    pub rejected: Vec<(String, String)>,
    /// C4b: the rules that passed V17.
    pub rules: Vec<super::projection_rules::PRule>,
    /// The submitted chunk text matched the registered hash.
    pub verified: bool,
    /// The payload listed `rules` (an array, maybe empty): only then may a re-read retract.
    pub listed: bool,
}

fn clean(s: &str) -> String {
    sanitize(&redact(s.trim()).text)
}

/// V17 on a payload: `chunk_text` is the text the worker submitted for the job's anchor, if any.
pub fn validate(
    txn: &dyn ReadTxn,
    j: &Job,
    payload: &str,
    chunk_text: Option<&str>,
    stored: Option<&str>,
    token: &str,
) -> Result<Validated, String> {
    if !snapshot_matches(j, stored, token) {
        return Err("the claimed projection source changed".into());
    }
    let privacy = Privacy::load(txn).map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(payload).map_err(|_| "not JSON".to_string())?;
    let obj = v.as_object().ok_or("the payload is not an object")?;
    let verified = chunk_text.filter(|t| hash_matches(&j.hash, t));
    let authoritative = j.source.authority >= SourceAuthority::System;
    let mut out = Validated::default();
    let mut items: Vec<(String, Value)> = Vec::new();
    let mut claimed: Vec<MemRid> = Vec::new();
    if let Some(d) = obj.get("document").filter(|d| !d.is_null()) {
        if j.anchor == source::WHOLE {
            let mut d = d.clone();
            if let Some(o) = d.as_object_mut() {
                o.insert("anchor".into(), Value::from(source::WHOLE));
            }
            items.push(("document".into(), d));
        } else {
            out.rejected.push((
                "document".into(),
                "the document memory belongs to the whole-document job (#)".into(),
            ));
        }
    }
    match obj.get("memories") {
        None | Some(Value::Null) => {}
        Some(Value::Array(a)) => items.extend(a.iter().enumerate().map(|(i, m)| (format!("memories[{i}]"), m.clone()))),
        Some(_) => return Err("memories is not an array".into()),
    }
    out.rules = super::projection_rules::validate(j, obj.get("rules"), verified, &privacy, &mut out.rejected);
    out.verified = verified.is_some();
    out.listed = matches!(obj.get("rules"), Some(Value::Array(_)));
    for (path, m) in items {
        // The document memory on `#` comes on top of the section's eight.
        let cap = PER_SECTION + usize::from(j.anchor == source::WHOLE);
        if out.memories.len() >= cap {
            out.rejected.push((path, "at most 8 memories per section".into()));
            continue;
        }
        let Some(mo) = m.as_object() else {
            out.rejected.push((path, "not an object".into()));
            continue;
        };
        // A memory without an anchor belongs to the job's one chunk.
        let anchor = match mo.get("anchor").and_then(Value::as_str) {
            None => j.anchor.clone(),
            a => crate::write::sources::normalize_anchor(a),
        };
        if anchor != j.anchor {
            out.rejected.push((path, "outside the job's anchor".into()));
            continue;
        }
        let text = clean(mo.get("text").and_then(Value::as_str).unwrap_or(""));
        if text.len() < TEXT_MIN || text.len() > TEXT_MAX {
            out.rejected.push((path, "text must be 8 to 2,000 bytes".into()));
            continue;
        }
        let kind = match mo.get("kind").and_then(Value::as_str).unwrap_or("fact") {
            "fact" => Kind::Fact,
            "event" => Kind::Event,
            "lesson" => Kind::Lesson,
            "preference" => Kind::Preference,
            _ => {
                out.rejected.push((path, "kind must be fact, event, lesson or preference".into()));
                continue;
            }
        };
        let about: Vec<String> = mo
            .get("about")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(clean)
                    .filter(|s| !s.is_empty())
                    .take(ABOUT_MAX)
                    .collect()
            })
            .unwrap_or_default();
        let detail = mo
            .get("detail_excerpt")
            .and_then(Value::as_str)
            .map(clean)
            .filter(|s| !s.is_empty());
        if detail.as_ref().is_some_and(|d| d.len() > QUOTE_MAX) {
            out.rejected.push((path, "detail_excerpt is over 4 KiB".into()));
            continue;
        }
        let quote = mo.get("quote").and_then(Value::as_str).map(str::trim).filter(|q| !q.is_empty());
        if privacy.hides_text(&text)
            || about.iter().any(|name| privacy.hides_text(name))
            || detail.as_deref().is_some_and(|s| privacy.hides_text(s))
            || quote.is_some_and(|s| privacy.hides_text(s))
        {
            out.rejected.push((path, "content is excluded by current privacy rules".into()));
            continue;
        }
        if quote.is_some_and(|q| q.len() > QUOTE_MAX) {
            out.rejected.push((path, "quote is over 4 KiB".into()));
            continue;
        }
        // Trust caps (§9.4): a paraphrase is the agent's understanding.
        let quoted = quote.is_some_and(|q| q.len() >= QUOTE_MIN && text.contains(q) && verified.is_some_and(|t| t.contains(q)));
        let trust = if quoted && authoritative { Trust::System } else { Trust::Agent };
        if quote.is_some() && !quoted {
            out.rejected.push((
                format!("{path}.quote"),
                "not a verbatim quote (12 bytes or more, in the memory's text) of hash-verified chunk text: trust agent".into(),
            ));
        }
        let mut supersedes = Vec::new();
        if let Some(Value::Array(sup)) = mo.get("supersedes") {
            for (k, s) in sup.iter().enumerate() {
                let local = s.as_str().unwrap_or("");
                let old = j.current.iter().find(|(id, _)| id == local).map(|(_, m)| m);
                match old {
                    Some(o) if claimed.contains(&o.rid) || supersedes.contains(&o.rid) => out
                        .rejected
                        .push((format!("{path}.supersedes[{k}]"), "already replaced in this submit".into())),
                    Some(o) if trust.may_supersede(o.trust) && !o.is_rule() && o.status != Status::Retired => supersedes.push(o.rid),
                    _ => out.rejected.push((
                        format!("{path}.supersedes[{k}]"),
                        "not a current memory of this chunk the writer may replace".into(),
                    )),
                }
            }
        }
        claimed.extend(supersedes.iter().copied());
        out.memories.push(PMemory {
            text,
            kind,
            about,
            detail,
            trust,
            supersedes,
        });
    }
    Ok(out)
}

/// Writes the validated projection in the submitting transaction.
pub fn apply(
    txn: &mut dyn WriteTxn,
    j: &Job,
    v: &Validated,
    model: &str,
    ids: &Arc<dyn IdSource>,
    now: Millis,
) -> Result<(u32, u32), ApiError> {
    let (mut written, mut superseded) = (0, 0);
    let created_by = format!("projector:{model}");
    for m in &v.memories {
        let id = ids.uuid_v7(now);
        let (authority, stored_kind) = m.kind.authority_and_stored();
        let names: Vec<&str> = m.about.iter().map(String::as_str).collect();
        let mut memory = Memory {
            rid: MemRid(0),
            id,
            r#ref: short_ref(RefKind::Memory, &id),
            authority,
            stored_kind,
            origin: Origin::Projection,
            trust: m.trust,
            status: Status::Active,
            retired_reason: None,
            stage: Stage::Received,
            tier: Tier::Hot,
            sensitivity: Sensitivity::Normal,
            polarity: None,
            rule_scope: None,
            rule_key: None,
            text_hash: text_hash(&m.text),
            search_extra: search_extra(&names, &[]),
            text: m.text.clone(),
            triple: None,
            subject_rid: None,
            object_rid: None,
            confidence: 1.0,
            stack: None,
            epoch: crate::write::epochs::current(&*txn)?,
            session: None,
            trajectory: None,
            supersedes: m.supersedes.first().copied(),
            valid_from: now,
            valid_to: None,
            recorded_at: now,
            retired_at: None,
            appraisal: Appraisal::default(),
            tags: vec![],
            created_by: created_by.clone(),
            has_detail: false,
            source: Some(MemSource {
                source: j.source.rid,
                uri: j.source.uri.clone(),
                anchor: j.anchor.clone(),
                hash: Some(j.hash.clone()),
            }),
            stale: false,
            row_version: 0,
        };
        memory.status = crate::write::trajectory::initial_status(&*txn, &memory)?;
        let r#ref = memory.r#ref.clone();
        let hints = LinkHints {
            about: m.about.clone(),
            entity_kinds: vec![],
        };
        let rid = txn.insert_memories(&[NewMemory { memory, link_hints: hints }])?[0];
        if let Some(d) = &m.detail {
            txn.put_details(&[DetailWrite {
                memory: rid,
                detail: d.clone(),
            }])?;
        }
        txn.put_mentions(&[crate::write::sources::mention(j.source.node, rid, now)])?;
        let mut events = vec![NewEvent {
            at: now,
            kind: EventKind::Received as i32,
            subject: format!("m:{}", id.hyphenated()),
            session: None,
            data: vec![
                ("ref".into(), r#ref.clone()),
                ("source".into(), format!("{}{}", j.source.r#ref, j.anchor)),
            ],
        }];
        for old in txn.memories(&m.supersedes)? {
            txn.update_memories(&[MemoryChange {
                rid: old.rid,
                valid_to: Some(Some(old.valid_to.map_or(now, |t| t.min(now)))),
                ..Default::default()
            }])?;
            txn.put_links(&[Link {
                from: rid,
                kind: LinkType::Supersedes,
                to: old.rid,
                weight: 1.0,
                created_at: now,
            }])?;
            events.push(NewEvent {
                at: now,
                kind: EventKind::Superseded as i32,
                subject: format!("m:{}", old.id.hyphenated()),
                session: None,
                data: vec![("by".into(), r#ref.clone())],
            });
            superseded += 1;
        }
        txn.enqueue(&[jobs::intake_job(JobKind::Encode, rid, m.trust, now)])?;
        txn.append_events(&events)?;
        written += 1;
    }
    // The chunk was read again: what the worker kept still holds and is no longer stale.
    let replaced: Vec<MemRid> = v.memories.iter().flat_map(|m| m.supersedes.iter().copied()).collect();
    let fresh: Vec<MemoryChange> = j
        .current
        .iter()
        .filter(|(_, m)| m.stale && !replaced.contains(&m.rid))
        .map(|(_, m)| MemoryChange {
            rid: m.rid,
            stale: Some(false),
            ..Default::default()
        })
        .collect();
    txn.update_memories(&fresh)?;
    Ok((written, superseded))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_match_with_or_without_a_prefix() {
        let h = blake3::hash(b"Billing is never deployed on Fridays.").to_hex().to_string();
        assert!(hash_matches(&h, "Billing is never deployed on Fridays."));
        assert!(hash_matches(&format!("b3:{h}"), "Billing is never deployed on Fridays."));
        assert!(hash_matches(
            &format!("blake3:{}", h.to_uppercase()),
            "Billing is never deployed on Fridays."
        ));
        assert!(!hash_matches(&h, "Billing is deployed on Fridays."));
    }
}
