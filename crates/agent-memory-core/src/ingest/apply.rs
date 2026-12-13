//! Apply (ingestion §10, V14): the validated memories become rows in the submitting transaction,
//! guarded by the lease the caller checks. Every row gets its provenance: origin `extraction`,
//! the extractor in `created_by`, the episode's session, evidence links to the cited messages
//! (`memory_evidence`) and `DERIVED_FROM` links to the memories those messages were also written
//! as. The new memories enter the pipeline at `encode`; the link stage then creates entities and
//! claim edges, merges duplicates and supersedes single-valued claims.

use std::sync::Arc;

use agent_memory_proto::v1::EventKind;

use super::validate::Validated;
use crate::error::ApiError;
use crate::model::enums::*;
use crate::model::{short_ref, RefKind};
use crate::pipeline::jobs;
use crate::ports::IdSource;
use crate::storage::*;
use crate::text::text_hash;
use crate::write::intake::search_extra;

/// What an applied payload wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Applied {
    pub memories: u32,
    pub entities: u32,
    pub superseded: u32,
    pub refs: Vec<String>,
}

/// Writes `v` for episode `ep` (with its `messages`); `extractor` is `model` and `version`.
pub fn apply(
    txn: &mut dyn WriteTxn,
    ep: &Episode,
    messages: &[EpisodeMessage],
    v: &Validated,
    extractor: (&str, &str),
    ids: &Arc<dyn IdSource>,
    now: Millis,
) -> Result<Applied, ApiError> {
    let mut out = Applied {
        entities: v.entities.len() as u32,
        ..Default::default()
    };
    let created_by = format!("extractor:{}", extractor.0);
    for m in &v.memories {
        let id = ids.uuid_v7(now);
        let (authority, stored_kind) = m.kind.authority_and_stored();
        let names: Vec<&str> = m
            .about
            .iter()
            .map(String::as_str)
            .chain(m.triple.iter().flat_map(|t| [t.0.as_str(), t.2.as_str()]))
            .collect();
        // Only the first replaced memory is the new memory's `supersedes`; the others are ended too.
        let mut replaced: Vec<(Memory, Millis)> = Vec::new();
        for (rid, to) in &m.supersedes {
            replaced.extend(txn.memories(&[*rid])?.into_iter().map(|o| (o, *to)));
        }
        let mut memory = Memory {
            rid: MemRid(0),
            id,
            r#ref: short_ref(RefKind::Memory, &id),
            authority,
            stored_kind,
            origin: Origin::Extracted,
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
            triple: m.triple.as_ref().map(|t| RawTriple {
                subject: t.0.clone(),
                predicate: t.1.clone(),
                object: t.2.clone(),
            }),
            subject_rid: None,
            object_rid: None,
            confidence: m.confidence,
            stack: m.stack.clone(),
            epoch: 1,
            session: ep.session.clone(),
            trajectory: ep.trajectory.clone(),
            supersedes: replaced.first().map(|r| r.0.rid),
            valid_from: m.valid_from,
            valid_to: m.valid_to,
            recorded_at: now,
            retired_at: None,
            appraisal: Appraisal::default(),
            tags: vec![],
            created_by: created_by.clone(),
            has_detail: false,
            source: None,
            stale: false,
            row_version: 0,
        };
        let r#ref = memory.r#ref.clone();
        let hints = LinkHints {
            about: m.about.clone(),
            entity_kinds: m.entity_kinds.clone(),
        };
        // C2: staged under an open trajectory (V8).
        memory.status = crate::write::trajectory::initial_status(txn, &memory)?;
        memory.epoch = crate::write::epochs::current(txn)?;
        let rid = txn.insert_memories(&[NewMemory { memory, link_hints: hints }])?[0];
        txn.put_evidence(rid, ep.rid, &m.evidence)?;
        let derived: Vec<Link> = m
            .evidence
            .iter()
            .filter_map(|s| messages.iter().find(|x| x.seq == *s))
            .flat_map(|x| x.memories.iter().copied())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(|to| Link {
                from: rid,
                kind: LinkType::DerivedFrom,
                to,
                weight: 1.0,
                created_at: now,
            })
            .collect();
        txn.put_links(&derived)?;
        let mut events = vec![NewEvent {
            at: now,
            kind: EventKind::Received as i32,
            subject: format!("m:{}", id.hyphenated()),
            session: ep.session.clone(),
            data: vec![
                ("ref".into(), r#ref.clone()),
                ("episode".into(), ep.r#ref.clone()),
                ("extractor".into(), format!("{}@{}", extractor.0, extractor.1)),
            ],
        }];
        // Store offsets only when the supporting text matches the captured source byte for byte.
        for span in &m.supporting_spans {
            if messages
                .iter()
                .any(|source| source.seq == span.seq && !source.injected && source.text.get(span.bytes.clone()) == Some(span.text.as_str()))
            {
                events[0].data.push((
                    "supporting_span".into(),
                    format!("{}:{}:{}", span.seq, span.bytes.start, span.bytes.end),
                ));
            }
        }
        if let Some(date) = &m.date_from_source {
            use crate::read::recall::dates::EventDate;
            let (precision, original) = match date {
                EventDate::Day(day) => ("day", agent_memory_proto::time::format_day(*day)),
                EventDate::Timestamp { original, .. } => ("timestamp", original.clone()),
            };
            events[0].data.push(("event_date_precision".into(), precision.into()));
            events[0].data.push(("event_date".into(), original));
        }
        for (old, to) in &replaced {
            if old.status == Status::Retired {
                continue;
            }
            if *to == m.valid_from {
                crate::write::interval::preserve_tail(txn, old, m.valid_to, now)?;
            }
            let valid_to = Some(old.valid_to.map_or(*to, |t| t.min(*to)));
            txn.update_memories(&[MemoryChange {
                rid: old.rid,
                valid_to: Some(valid_to),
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
                session: ep.session.clone(),
                data: vec![("by".into(), r#ref.clone())],
            });
            out.superseded += 1;
        }
        txn.enqueue(&[jobs::new_job(JobKind::Encode, rid, now)])?;
        txn.append_events(&events)?;
        out.memories += 1;
        out.refs.push(r#ref);
    }
    Ok(out)
}
