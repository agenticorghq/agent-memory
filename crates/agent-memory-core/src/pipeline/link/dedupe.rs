use agent_memory_proto::v1::EventKind;

use crate::error::ApiError;
use crate::model::enums::{RetiredReason, Stage, Status};
use crate::model::memory::WISH_TAG;
use crate::storage::*;
use crate::text::normalize_gist;

use super::reconcile;

/// Keep content twins addressable by their original refs with their own evidence. A typed claim
/// uses the exact indexed slot and validity, while a generic re-encounter can span sessions.
pub(super) fn run(txn: &mut dyn WriteTxn, m: &Memory, now: Millis) -> Result<bool, ApiError> {
    if m.is_rule() || m.stale || !m.valid_at(now) || m.supersedes.is_some() {
        return Ok(false);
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
        // The newest, since a wish that was told often has as many that are over.
        .rev()
        .take(reconcile::NEIGHBORS as usize)
        .collect();
    if rids.is_empty() {
        return Ok(false);
    }
    let gist = normalize_gist(&m.text);
    let mut candidates = txn.memories(&rids)?;
    // Wishes first: once one of them is renewed, `m` stays.
    candidates.sort_by_key(|row| (!marked(row), row.rid));
    let mut renewed = false;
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
            && same_tags(&candidate, m)
            && candidate.text_hash == m.text_hash
            && normalize_gist(&candidate.text) == gist)
        {
            continue;
        }
        let Some(owners) = reconcile::owners(txn, m)? else {
            return Ok(false);
        };
        if reconcile::owners(txn, &candidate)?.as_ref() != Some(&owners) || !same_detail(txn, m, &candidate)? {
            continue;
        }
        if renew(txn, m, &candidate, now)? {
            renewed = true;
        }
        if renewed {
            continue;
        }
        merge(txn, m, &candidate, now)?;
        return Ok(true);
    }
    Ok(false)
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

/// A wish that is told again holds from now on, and among wishes the newest wins: so it replaces the older one, where
/// any other memory would be [`merge`]d into it. One of the two may lack the mark. Returns whether it is a wish.
pub(in crate::pipeline) fn renew(txn: &mut dyn WriteTxn, m: &Memory, older: &Memory, now: Millis) -> Result<bool, ApiError> {
    if !marked(m) && !marked(older) {
        return Ok(false);
    }
    if m.valid_from >= older.valid_from {
        if !marked(m) {
            txn.update_memories(&[MemoryChange {
                rid: m.rid,
                tags: Some(older.tags.clone()),
                ..Default::default()
            }])?;
        }
        txn.update_memories(&[MemoryChange {
            rid: older.rid,
            valid_to: Some(Some(m.valid_from)),
            ..Default::default()
        }])?;
        // The second link says that it is no other value, for whoever deletes one of them for good.
        let link = |from: &Memory, kind, to: &Memory| Link {
            from: from.rid,
            kind,
            to: to.rid,
            weight: 1.0,
            created_at: now,
        };
        txn.put_links(&[link(m, LinkType::Supersedes, older), link(older, LinkType::SameEvent, m)])?;
    }
    Ok(true)
}

fn marked(m: &Memory) -> bool {
    m.tags.iter().any(|t| t == WISH_TAG)
}

/// Whether both have the same tags, but for the mark of a wish, which it may lack when it is told again.
pub(in crate::pipeline) fn same_tags(a: &Memory, b: &Memory) -> bool {
    let tags = |m: &Memory| m.tags.iter().filter(|t| *t != WISH_TAG).cloned().collect::<Vec<_>>();
    tags(a) == tags(b)
}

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
