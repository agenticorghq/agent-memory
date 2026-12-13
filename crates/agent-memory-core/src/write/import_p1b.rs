//! Import of the records P1b added (storage §14, round 22), on the storage port's write methods
//! like the rest of `import`: every one is idempotent by what identifies it (an id, a log
//! sequence number, a key), so a batch replayed after a crash changes nothing. Log and event
//! sequence numbers are kept: a record whose number is not the next one of the target is a
//! conflict (an import restores an agent into an empty store; it never merges two histories).

use super::import::{ensure_session, existing, node_rid, R};
use crate::model::export::*;
use crate::model::identity::{CoreChange, CoreMemory, CoreRid, IdentityLogRow};
use crate::model::{short_ref, RefKind};
use crate::ports::Uuid;
use crate::redact::redact;
use crate::storage::*;

fn conflict(msg: impl Into<String>) -> StoreError {
    StoreError::new(StoreErrorKind::Conflict, msg)
}

fn core_by_id(txn: &dyn ReadTxn, id: &Uuid) -> R<Option<CoreMemory>> {
    Ok(txn.core_by_ref(&short_ref(RefKind::Core, id))?.into_iter().find(|c| c.id == *id))
}

fn opt_mem(txn: &dyn ReadTxn, id: &Option<Uuid>) -> R<Option<MemRid>> {
    match id {
        Some(i) => txn.by_id(i),
        None => Ok(None),
    }
}

pub(super) fn apply(txn: &mut dyn WriteTxn, r: &ExportRecord, policy: ConflictPolicy) -> R<ImportEffect> {
    match r {
        ExportRecord::Activation(a) => activation(txn, a, policy),
        ExportRecord::FeedbackMark(m) => feedback_mark(txn, m),
        ExportRecord::Utility(u) => utility(txn, u, policy),
        ExportRecord::NoteDelta(d) => note_delta(txn, d),
        ExportRecord::Core(c) => core(txn, c, policy),
        ExportRecord::IdentityLog(l) => identity_log(txn, l, policy),
        ExportRecord::IdentityLineage(l) => lineage(txn, l),
        ExportRecord::EntityStats(s) => entity_stats(txn, s, policy),
        ExportRecord::ForgetLog(f) => forget_log(txn, f, policy),
        ExportRecord::Meta(m) => meta(txn, m, policy),
        ExportRecord::Event(e) => event(txn, e),
        _ => Ok(ImportEffect::Skipped),
    }
}

/// A target memory that was used already keeps its activation unless the policy overwrites.
fn activation(txn: &mut dyn WriteTxn, a: &ActivationRec, policy: ConflictPolicy) -> R<ImportEffect> {
    let Some(rid) = txn.by_id(&a.memory)? else {
        return Ok(ImportEffect::Skipped);
    };
    let have = txn.activations(&[rid])?.into_iter().next().map(|x| x.1).unwrap_or_default();
    if have == a.activation {
        return Ok(ImportEffect::Skipped);
    }
    if !ActivationRec::untouched(&have) && policy != ConflictPolicy::Overwrite {
        return Ok(ImportEffect::Skipped);
    }
    txn.put_activation(rid, &a.activation)?;
    Ok(ImportEffect::Applied)
}

/// F1: a mark the target memory already holds (same verdict, scope, terms and time) is skipped.
fn feedback_mark(txn: &mut dyn WriteTxn, m: &FeedbackMarkRec) -> R<ImportEffect> {
    let Some(rid) = txn.by_id(&m.memory)? else {
        return Ok(ImportEffect::Skipped);
    };
    let mut terms = m.terms.clone();
    terms.sort_unstable();
    terms.dedup();
    let mark = FeedbackMark {
        memory: rid,
        verdict: m.verdict,
        any: m.any,
        terms: if m.any { vec![] } else { terms },
        at: m.at,
    };
    if txn.feedback_marks(&[rid])?.contains(&mark) {
        return Ok(ImportEffect::Skipped);
    }
    txn.put_feedback_marks(&[mark])?;
    Ok(ImportEffect::Applied)
}

/// C2: a target memory that was rated already keeps its utility unless the policy overwrites.
fn utility(txn: &mut dyn WriteTxn, u: &UtilityRec, policy: ConflictPolicy) -> R<ImportEffect> {
    let Some(rid) = txn.by_id(&u.memory)? else {
        return Ok(ImportEffect::Skipped);
    };
    let have = txn.utilities(&[rid])?.into_iter().next().map(|x| x.1).unwrap_or_default();
    if have == u.utility || (!have.is_prior() && policy != ConflictPolicy::Overwrite) {
        return Ok(ImportEffect::Skipped);
    }
    txn.put_utility(rid, &u.utility)?;
    Ok(ImportEffect::Applied)
}

fn note_delta(txn: &mut dyn WriteTxn, d: &NoteDeltaRec) -> R<ImportEffect> {
    let session = ensure_session(txn, &d.session, d.created_at)?;
    let delta = crate::model::notes::NoteDelta {
        scope: d.scope,
        section: d.section.clone(),
        session,
        op: d.op,
        text: redact(&d.text).text,
        if_etag: d.if_etag.clone(),
        created_at: d.created_at,
    };
    if txn.note_deltas(d.scope, session)?.contains(&delta) {
        return Ok(ImportEffect::Skipped);
    }
    txn.put_note_delta(&delta)?;
    Ok(ImportEffect::Applied)
}

fn core(txn: &mut dyn WriteTxn, c: &CoreRec, policy: ConflictPolicy) -> R<ImportEffect> {
    if let Some(have) = core_by_id(txn, &c.id)? {
        let e = existing(policy, "core memory", &c.id.hyphenated())?;
        if e == ImportEffect::Overwritten {
            txn.update_cores(&[CoreChange {
                rid: have.rid,
                status: Some(c.status),
                last_change: c.last_change,
                ended_at: Some(c.ended_at),
                activated_at: Some(c.activated_at),
            }])?;
        }
        return Ok(e);
    }
    let what = format!("core memory {}", c.id.hyphenated());
    // The memory a purge removed takes its core memory with it (the table cascades).
    let Some(memory) = txn.by_id(&c.memory)? else {
        return Ok(ImportEffect::Skipped);
    };
    let counterpart = match &c.counterpart {
        Some(n) => Some(node_rid(txn, n, &what)?),
        None => None,
    };
    let supersedes = match &c.supersedes {
        Some(s) => core_by_id(txn, s)?.map(|x| x.rid),
        None => None,
    };
    txn.put_core(&CoreMemory {
        rid: CoreRid(0),
        id: c.id,
        r#ref: short_ref(RefKind::Core, &c.id),
        memory,
        facet: c.facet,
        counterpart,
        status: c.status,
        strength: c.strength,
        evidence_count: c.evidence_count,
        supersedes,
        last_change: c.last_change,
        proposed_at: c.proposed_at,
        activated_at: c.activated_at,
        probation_until: c.probation_until,
        ended_at: c.ended_at,
    })?;
    Ok(ImportEffect::Applied)
}

fn identity_log(txn: &mut dyn WriteTxn, l: &IdentityLogRec, policy: ConflictPolicy) -> R<ImportEffect> {
    if let Some(have) = txn.identity_change(l.seq)? {
        if have.change != l.change || have.etag_after != l.etag_after || have.at != l.at || have.actor != l.actor {
            return Err(conflict(format!("the target's identity log differs at change {}", l.seq)));
        }
        return existing(policy, "identity change", &l.seq.to_string());
    }
    let newest = txn
        .identity_log(&IdentityQuery {
            limit: 1,
            ..Default::default()
        })?
        .first()
        .map_or(0, |r| r.seq);
    if l.seq != newest + 1 {
        return Err(conflict(format!(
            "identity change {} cannot follow the target's change {newest}: an import restores a whole history",
            l.seq
        )));
    }
    let core = match &l.core {
        Some(c) => core_by_id(txn, c)?.map(|x| x.rid),
        None => None,
    };
    let (text_before, text_after) = (opt_mem(txn, &l.text_before)?, opt_mem(txn, &l.text_after)?);
    let seq = txn.log_identity(
        &IdentityLogRow {
            seq: 0,
            at: l.at,
            change: l.change,
            core,
            facet: l.facet,
            actor: l.actor.clone(),
            reason: redact(&l.reason).text,
            text_before,
            text_after,
            etag_before: l.etag_before.clone(),
            etag_after: l.etag_after.clone(),
        },
        &[],
    )?;
    if seq != l.seq {
        return Err(StoreError::new(
            StoreErrorKind::Integrity,
            "an identity change got another sequence number",
        ));
    }
    Ok(ImportEffect::Applied)
}

fn lineage(txn: &mut dyn WriteTxn, l: &LineageRec) -> R<ImportEffect> {
    if txn.identity_change(l.change)?.is_none() {
        return Ok(ImportEffect::Skipped);
    }
    if txn.identity_lineage(l.change)?.contains(&l.row) {
        return Ok(ImportEffect::Skipped);
    }
    txn.put_lineage(l.change, std::slice::from_ref(&l.row))?;
    Ok(ImportEffect::Applied)
}

/// A node's stats are additive on the port, so a stream's are applied to a node that has none;
/// stats the target already holds (they are derived) stay as they are.
fn entity_stats(txn: &mut dyn WriteTxn, s: &EntityStatsRec, policy: ConflictPolicy) -> R<ImportEffect> {
    let node = node_rid(txn, &s.node, "entity stats")?;
    match txn.entity_stats(node)? {
        Some(have) if have == s.stats => Ok(ImportEffect::Skipped),
        Some(_) => existing(policy, "entity stats", &s.node.hyphenated()).map(|_| ImportEffect::Skipped),
        None => {
            txn.put_entity_stats(&[EntityStatsDelta {
                node,
                delta: s.stats.clone(),
            }])?;
            Ok(ImportEffect::Applied)
        }
    }
}

fn forget_log(txn: &mut dyn WriteTxn, f: &ForgetRec, policy: ConflictPolicy) -> R<ImportEffect> {
    let have = txn.forget_log(f.seq)?;
    if have.is_some() {
        let e = existing(policy, "forget log row", &f.seq.to_string())?;
        if e != ImportEffect::Overwritten {
            return Ok(e);
        }
    }
    let placeholder = match &f.placeholder {
        Some(n) => txn.node_by_id(n)?.map(|r| r.0),
        None => None,
    };
    txn.log_forget(&ForgetLogEntry {
        seq: f.seq,
        at: f.at,
        placeholder,
        label: f.label.clone(),
        requested_by: f.requested_by.clone(),
        attribution: f.attribution.clone(),
        reason: redact(&f.reason).text,
        counts: f.counts.clone(),
        state: f.state,
        start_revision: f.start_revision,
        checkpoint: f.checkpoint.clone(),
    })?;
    Ok(if have.is_some() {
        ImportEffect::Overwritten
    } else {
        ImportEffect::Applied
    })
}

fn meta(txn: &mut dyn WriteTxn, m: &MetaRec, policy: ConflictPolicy) -> R<ImportEffect> {
    if !META_KEYS.contains(&m.key.as_str()) {
        return Err(StoreError::new(
            StoreErrorKind::Integrity,
            format!("an unknown store_meta key {:?}", m.key),
        ));
    }
    let current = txn.meta_value(&m.key)?;
    if m.key == crate::model::forget::PRIVACY_EPOCH_KEY {
        let incoming = m.value.parse::<u64>().map_err(|_| conflict("invalid privacy epoch"))?;
        if crate::model::forget::privacy_epoch(txn)?.is_some_and(|epoch| incoming < epoch) {
            return Ok(ImportEffect::Skipped);
        }
    }
    match current {
        Some(v) if v == m.value => Ok(ImportEffect::Skipped),
        Some(_) if policy != ConflictPolicy::Overwrite => existing(policy, "store_meta key", &m.key),
        have => {
            txn.set_meta_value(&m.key, &m.value)?;
            Ok(if have.is_some() {
                ImportEffect::Overwritten
            } else {
                ImportEffect::Applied
            })
        }
    }
}

fn event(txn: &mut dyn WriteTxn, e: &EventRec) -> R<ImportEffect> {
    let next = txn.events_since(EventSeq(e.seq.saturating_sub(1)), 1)?;
    if next.first().is_some_and(|(s, _)| s.0 == e.seq) {
        return Ok(ImportEffect::Skipped);
    }
    if !txn.events_since(EventSeq(e.seq), 1)?.is_empty() {
        return Err(conflict(format!("the target holds events after {}", e.seq)));
    }
    let got = txn.append_events(&[NewEvent {
        at: e.at,
        kind: e.kind,
        subject: e.subject.clone(),
        session: e.session.clone(),
        data: e.data.clone(),
    }])?;
    if got.0 != e.seq {
        return Err(conflict(format!("event {} cannot follow the target's event {}", e.seq, got.0 - 1)));
    }
    Ok(ImportEffect::Applied)
}
