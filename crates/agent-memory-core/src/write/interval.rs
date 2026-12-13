//! Preserve the unaffected right side of a temporary change. The original ref remains
//! the left interval. A new row is needed because every existing reader (including
//! the vector index) applies a single half-open valid-time interval per row.

use std::collections::HashSet;

use crate::error::ApiError;
use crate::model::enums::Stage;
use crate::model::{short_ref, RefKind};
use crate::pipeline::jobs;
use crate::ports::{uuid_v7_from, Uuid};
use crate::storage::*;

fn fragment_id(original: &Memory, from: Millis) -> Uuid {
    // Domain separation plus the immutable parent UUID makes it possible to distinguish
    // these derived rows from independent observations during an erasure.
    let mut hash = blake3::Hasher::new_derive_key("agent-memory validity fragment v1");
    hash.update(&original.id.0);
    hash.update(&from.to_le_bytes());
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash.finalize().as_bytes()[..16]);
    uuid_v7_from(original.recorded_at, bytes)
}

pub(crate) fn preserve_tail(txn: &mut dyn WriteTxn, old: &Memory, end: Option<Millis>, now: Millis) -> Result<Option<Memory>, ApiError> {
    let Some(from) = end.filter(|end| old.valid_at(*end) && *end > old.valid_from) else {
        return Ok(None);
    };
    let mut tail = old.clone();
    tail.rid = MemRid(0);
    tail.id = fragment_id(old, from);
    tail.r#ref = short_ref(RefKind::Memory, &tail.id);
    tail.valid_from = from;
    let hints = txn.link_hints(&[old.rid])?.into_iter().next().map(|(_, h)| h).unwrap_or_default();
    let linked = old.stage >= Stage::Linked || old.subject_rid.is_some();
    tail.stage = if linked { Stage::Linked } else { Stage::Received };
    let rid = txn.insert_memories(&[NewMemory {
        memory: tail.clone(),
        link_hints: if linked { LinkHints::default() } else { hints },
    }])?[0];
    for (_, detail) in txn.details(&[old.rid])? {
        txn.put_details(&[DetailWrite { memory: rid, detail }])?;
    }
    let mut mentions = txn.mentions_in(&[old.rid])?;
    for mention in &mut mentions {
        mention.memory = rid;
    }
    txn.put_mentions(&mentions)?;
    for target in [SpanTarget::Gist, SpanTarget::Detail] {
        let spans = txn
            .spans_in(target, &[old.rid.0])?
            .into_iter()
            .map(|s| (s.node, s.start, s.len))
            .collect();
        txn.put_spans(&[SpanWrite {
            target,
            target_rid: rid.0,
            spans,
        }])?;
    }
    let evidence = txn.evidence_of(&[old.rid])?;
    let captured = if old.origin == Origin::Capture {
        txn.linked_messages_of(&[old.rid])?
    } else {
        vec![]
    };
    for citation in evidence.into_iter().chain(captured) {
        txn.put_evidence(rid, citation.episode, &[citation.seq])?;
    }
    txn.put_links(&[Link {
        from: rid,
        kind: LinkType::DerivedFrom,
        to: old.rid,
        weight: 1.0,
        created_at: now,
    }])?;
    if linked {
        txn.enqueue(&[
            jobs::new_job(JobKind::Reembed, rid, now),
            jobs::new_job(JobKind::Consolidate, rid, now),
        ])?;
    } else {
        txn.enqueue(&[jobs::intake_job(JobKind::Encode, rid, old.trust, now)])?;
    }
    tail.rid = rid;
    Ok(Some(tail))
}

/// Continuations resume at a new boundary but keep the priority of the assertion that created them.
pub(crate) fn precedence(txn: &dyn ReadTxn, row: &Memory) -> Result<(Millis, Millis, MemRid), ApiError> {
    let mut row = row.clone();
    loop {
        let sources = txn.links(&[row.rid], Direction::Out, Some(&[LinkType::DerivedFrom]), u32::MAX)?;
        let parent_ids: Vec<_> = sources.into_iter().filter(|link| link.to < row.rid).map(|link| link.to).collect();
        let parent = txn
            .memories(&parent_ids)?
            .into_iter()
            .find(|parent| row.id == fragment_id(parent, row.valid_from));
        match parent {
            Some(parent) => row = parent,
            None => return Ok((row.valid_from, row.recorded_at, row.rid)),
        }
    }
}

/// Resolve all affected descendants before removing a parent and its links. Ordinary
/// independent facts can share the same words without being part of the correction.
pub(crate) fn fragments(txn: &dyn ReadTxn, root: &Memory) -> Result<Vec<Memory>, ApiError> {
    let mut out = vec![];
    let mut stack = vec![root.clone()];
    let mut visited = HashSet::from([root.rid]);
    while let Some(parent) = stack.pop() {
        let ids: Vec<_> = txn
            .links(&[parent.rid], Direction::In, Some(&[LinkType::DerivedFrom]), u32::MAX)?
            .into_iter()
            .map(|l| l.from)
            .collect();
        for m in txn.memories(&ids)? {
            if m.id == fragment_id(&parent, m.valid_from) && visited.insert(m.rid) {
                stack.push(m.clone());
                out.push(m);
            }
        }
    }
    Ok(out)
}
