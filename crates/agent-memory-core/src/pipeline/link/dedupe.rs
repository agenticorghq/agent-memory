use agent_memory_proto::v1::EventKind;

use crate::error::ApiError;
use crate::model::enums::{RetiredReason, Stage, Status};
use crate::storage::*;
use crate::text::normalize_gist;

use super::reconcile;

/// The older memory that says the same as `m` in the same words. A typed claim uses the exact indexed
/// slot and validity, while a generic re-encounter can span sessions.
pub(in crate::pipeline) fn twin(txn: &dyn ReadTxn, m: &Memory, now: Millis) -> Result<Option<Memory>, ApiError> {
    if m.is_rule() || m.stale || !m.valid_at(now) {
        return Ok(None);
    }
    let typed = m.triple.is_some();
    let rids = if typed {
        reconcile::neighbors(txn, m, now)?
    } else {
        txn.by_text_hash(m.text_hash)?
    };
    let rids: Vec<_> = rids
        .into_iter()
        .filter(|rid| *rid < m.rid)
        .take(reconcile::NEIGHBORS as usize)
        .collect();
    if rids.is_empty() {
        return Ok(None);
    }
    let gist = normalize_gist(&m.text);
    let mut candidates = txn.memories(&rids)?;
    candidates.sort_by_key(|row| row.rid);
    for candidate in candidates {
        if !(super::live(candidate.status)
            && candidate.status == m.status
            && candidate.stage >= Stage::Linked
            && !candidate.stale
            && candidate.valid_at(now)
            && reconcile::compatible(m, &candidate)
            && ((!typed && m.valid_to.is_none()) || candidate.valid_from == m.valid_from)
            && candidate.source == m.source
            && candidate.trajectory == m.trajectory
            && candidate.tags == m.tags
            && candidate.text_hash == m.text_hash
            && normalize_gist(&candidate.text) == gist)
        {
            continue;
        }
        let Some(owners) = reconcile::owners(txn, m)? else {
            return Ok(None);
        };
        if reconcile::owners(txn, &candidate)?.as_ref() != Some(&owners) || !same_detail(txn, m, &candidate)? {
            continue;
        }
        return Ok(Some(candidate));
    }
    Ok(None)
}

fn same_detail(txn: &dyn ReadTxn, a: &Memory, b: &Memory) -> Result<bool, ApiError> {
    if !a.has_detail || !b.has_detail {
        return Ok(a.has_detail == b.has_detail);
    }
    let details = txn.details(&[a.rid, b.rid])?;
    let detail = |rid| details.iter().find(|(r, _)| *r == rid).map(|(_, text)| normalize_gist(text));
    let Some(left) = detail(a.rid) else { return Ok(false) };
    Ok(detail(b.rid).as_ref() == Some(&left))
}

/// Keep content twins addressable by their original refs with their own evidence.
pub(in crate::pipeline) fn merge(txn: &mut dyn WriteTxn, m: &Memory, survivor: &Memory, now: Millis) -> Result<(), ApiError> {
    // Older stores counted re-encounters of untyped memories as support. Keep the first use of
    // that counter for compatibility, with SAME_EVENT distinguishing it from corroboration.
    let credit_reencounter = m.triple.is_none()
        && txn
            .links(&[survivor.rid], Direction::In, Some(&[LinkType::SameEvent]), 1)?
            .is_empty();
    txn.update_memories(&[MemoryChange {
        rid: m.rid,
        status: Some((Status::Retired, Some(RetiredReason::Merged), Some(now))),
        ..Default::default()
    }])?;
    txn.put_links(&[Link {
        from: m.rid,
        kind: LinkType::SameEvent,
        to: survivor.rid,
        weight: 1.0,
        created_at: now,
    }])?;
    txn.put_signals(&[SignalWrite {
        memory: survivor.rid,
        channel: "repetition".into(),
        value: 1.0,
        valence: None,
        tags: vec![],
        source_kind: "engine".into(),
        source_trust: m.trust,
        at: now,
    }])?;
    if credit_reencounter {
        txn.update_memories(&[MemoryChange {
            rid: survivor.rid,
            support_add: Some(1),
            ..Default::default()
        }])?;
    }
    super::super::decay::use_memory(txn, survivor, crate::model::activation::Use::Reencounter, now, now)?;
    super::super::appraise::request(txn, &[survivor.rid], now)?;
    txn.append_events(&[NewEvent {
        at: now,
        kind: EventKind::StatusChanged as i32,
        subject: format!("m:{}", m.id.hyphenated()),
        session: m.session.clone(),
        data: vec![
            ("to".into(), "retired".into()),
            ("reason".into(), "merged".into()),
            ("into".into(), survivor.r#ref.clone()),
        ],
    }])?;
    Ok(())
}
