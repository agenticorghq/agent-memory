//! The sections of an export that carry what P1b added (storage §14, round 22): activation, staged
//! note deltas, core memories, the identity log with its lineage, `entity_stats`, the forget log,
//! the `store_meta` keys and events. Each is written in row-id order after the sections it names.

use std::collections::HashMap;

use super::export::{memory_ids, missing, node_ids, Out, R, ROWS};
use crate::model::export::*;
use crate::model::notes::NoteScope;
use crate::ports::Uuid;
use crate::storage::*;

pub(super) fn activations(txn: &dyn ReadTxn, rids: &[MemRid], out: &mut Out) -> R<()> {
    let ids = memory_ids(txn, rids)?;
    for (rid, a) in txn.activations(rids)? {
        // A memory that was never used has the default columns: nothing to carry.
        if ActivationRec::untouched(&a) {
            continue;
        }
        let memory = *ids.get(&rid).ok_or_else(|| missing("memory"))?;
        out.put(ExportRecord::Activation(ActivationRec { memory, activation: a }))?;
    }
    // F1: the open feedback marks, in memory order.
    for m in txn.feedback_marks(rids)? {
        let memory = *ids.get(&m.memory).ok_or_else(|| missing("memory"))?;
        out.put(ExportRecord::FeedbackMark(FeedbackMarkRec {
            memory,
            verdict: m.verdict,
            any: m.any,
            terms: m.terms,
            at: m.at,
        }))?;
    }
    // C2: the utility of rated memories (an unrated one is at the prior: nothing to carry).
    for (rid, u) in txn.utilities(rids)? {
        if u.is_prior() {
            continue;
        }
        let memory = *ids.get(&rid).ok_or_else(|| missing("memory"))?;
        out.put(ExportRecord::Utility(UtilityRec { memory, utility: u }))?;
    }
    Ok(())
}

pub(super) fn note_deltas(txn: &dyn ReadTxn, out: &mut Out) -> R<()> {
    let mut after = 0;
    loop {
        let rids = txn.export_rids(ExportTable::Session, after, ROWS)?;
        let Some(&last) = rids.last() else { return Ok(()) };
        let ids: Vec<SessionRid> = rids.iter().map(|r| SessionRid(*r)).collect();
        for (rid, rec) in txn.session_rows(&ids)? {
            for scope in [NoteScope::Agent, NoteScope::Session] {
                for d in txn.note_deltas(scope, rid)? {
                    out.put(ExportRecord::NoteDelta(NoteDeltaRec {
                        session: rec.id.clone(),
                        scope: d.scope,
                        section: d.section,
                        op: d.op,
                        text: d.text,
                        if_etag: d.if_etag,
                        created_at: d.created_at,
                    }))?;
                }
            }
        }
        after = last;
    }
}

pub(super) fn cores(txn: &dyn ReadTxn, out: &mut Out) -> R<()> {
    let mut all = txn.core_memories(&[])?;
    all.sort_by_key(|c| c.rid);
    let mems = memory_ids(txn, &all.iter().map(|c| c.memory).collect::<Vec<_>>())?;
    let nodes = node_ids(txn, all.iter().filter_map(|c| c.counterpart))?;
    let by_rid: HashMap<CoreRid, Uuid> = all.iter().map(|c| (c.rid, c.id)).collect();
    for c in &all {
        out.put(ExportRecord::Core(CoreRec {
            id: c.id,
            memory: *mems.get(&c.memory).ok_or_else(|| missing("memory"))?,
            facet: c.facet,
            counterpart: match c.counterpart {
                Some(n) => Some(*nodes.get(&n).ok_or_else(|| missing("node"))?),
                None => None,
            },
            status: c.status,
            strength: c.strength,
            evidence_count: c.evidence_count,
            supersedes: c.supersedes.and_then(|s| by_rid.get(&s).copied()),
            last_change: c.last_change,
            proposed_at: c.proposed_at,
            activated_at: c.activated_at,
            probation_until: c.probation_until,
            ended_at: c.ended_at,
        }))?;
    }
    Ok(())
}

pub(super) fn identity_log(txn: &dyn ReadTxn, out: &mut Out) -> R<()> {
    let mut rows = txn.identity_log(&IdentityQuery::default())?;
    rows.sort_by_key(|r| r.seq);
    let cores: HashMap<CoreRid, Uuid> = txn.core_memories(&[])?.into_iter().map(|c| (c.rid, c.id)).collect();
    let mut wanted: Vec<MemRid> = rows.iter().flat_map(|r| [r.text_before, r.text_after]).flatten().collect();
    wanted.sort();
    wanted.dedup();
    let mems = memory_ids(txn, &wanted)?;
    for r in rows {
        // A memory a purge removed leaves the column empty, as the table's `SET NULL` does.
        let mem = |m: Option<MemRid>| m.and_then(|m| mems.get(&m).copied());
        out.put(ExportRecord::IdentityLog(IdentityLogRec {
            seq: r.seq,
            at: r.at,
            change: r.change,
            core: r.core.and_then(|c| cores.get(&c).copied()),
            facet: r.facet,
            actor: r.actor,
            reason: r.reason,
            text_before: mem(r.text_before),
            text_after: mem(r.text_after),
            etag_before: r.etag_before,
            etag_after: r.etag_after,
        }))?;
        for row in txn.identity_lineage(r.seq)? {
            out.put(ExportRecord::IdentityLineage(LineageRec { change: r.seq, row }))?;
        }
    }
    Ok(())
}

/// One page of nodes' stats, after node row id `after`; returns the last node row id read.
pub(super) fn entity_stats(txn: &dyn ReadTxn, after: u64, out: &mut Out) -> R<Option<u64>> {
    let rids = txn.export_rids(ExportTable::Node, after, ROWS)?;
    let Some(&last) = rids.last() else { return Ok(None) };
    let ids: Vec<NodeRid> = rids.iter().map(|r| NodeRid(*r)).collect();
    for n in txn.nodes(&ids)? {
        if let Some(stats) = txn.entity_stats(n.rid)? {
            out.put(ExportRecord::EntityStats(EntityStatsRec { node: n.id, stats }))?;
        }
    }
    Ok(Some(last))
}

pub(super) fn forget_log(txn: &dyn ReadTxn, out: &mut Out) -> R<()> {
    let mut rows = txn.forget_logs()?;
    rows.sort_by_key(|r| r.seq);
    let nodes = node_ids(txn, rows.iter().filter_map(|r| r.placeholder).map(NodeRid))?;
    for r in rows {
        out.put(ExportRecord::ForgetLog(ForgetRec {
            seq: r.seq,
            at: r.at,
            placeholder: r.placeholder.and_then(|p| nodes.get(&NodeRid(p)).copied()),
            label: r.label,
            requested_by: r.requested_by,
            attribution: r.attribution,
            reason: r.reason,
            counts: r.counts,
            state: r.state,
            start_revision: r.start_revision,
            checkpoint: r.checkpoint,
        }))?;
    }
    Ok(())
}

pub(super) fn meta(txn: &dyn ReadTxn, out: &mut Out) -> R<()> {
    for key in META_KEYS {
        if let Some(value) = txn.meta_value(key)? {
            out.put(ExportRecord::Meta(MetaRec {
                key: key.to_string(),
                value,
            }))?;
        }
    }
    Ok(())
}

/// One page of events after `seq`; returns the last seq read.
pub(super) fn events(txn: &dyn ReadTxn, after: u64, out: &mut Out) -> R<Option<u64>> {
    let rows = txn.events_since(EventSeq(after), ROWS)?;
    let Some(last) = rows.last().map(|(s, _)| s.0) else {
        return Ok(None);
    };
    for (seq, e) in rows {
        out.put(ExportRecord::Event(EventRec {
            seq: seq.0,
            at: e.at,
            kind: e.kind,
            subject: e.subject,
            session: e.session,
            data: e.data,
        }))?;
    }
    Ok(Some(last))
}
