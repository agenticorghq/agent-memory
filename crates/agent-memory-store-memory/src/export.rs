//! P1a-A11: the export enumerations and `put_tombstone` over a [`State`] (storage §14).

use agent_memory_core::model::{short_ref, RefKind};
use agent_memory_core::ports::Uuid;
use agent_memory_core::storage::*;

use crate::state::State;

fn after_take<K: Ord + Copy, V>(m: &std::collections::BTreeMap<K, V>, after: K, limit: u32) -> Vec<K> {
    m.range((std::ops::Bound::Excluded(after), std::ops::Bound::Unbounded))
        .take(limit as usize)
        .map(|(k, _)| *k)
        .collect()
}

pub(crate) fn export_rids(st: &State, table: ExportTable, after: u64, limit: u32) -> Vec<u64> {
    match table {
        ExportTable::Memory => after_take(&st.memories, MemRid(after), limit).into_iter().map(|r| r.0).collect(),
        ExportTable::Node => after_take(&st.nodes, NodeRid(after), limit).into_iter().map(|r| r.0).collect(),
        ExportTable::Episode => after_take(&st.episodes, EpisodeRid(after), limit)
            .into_iter()
            .map(|r| r.0)
            .collect(),
        ExportTable::Source => st
            .kv
            .range("src:".to_string().."src;".to_string())
            .filter_map(|(k, _)| k[4..].parse::<u64>().ok())
            .filter(|r| *r > after)
            .take(limit as usize)
            .collect(),
        ExportTable::Session => {
            let mut v: Vec<u64> = st.sessions.values().map(|(r, _)| r.0).filter(|r| *r > after).collect();
            v.sort_unstable();
            v.truncate(limit as usize);
            v
        }
    }
}

pub(crate) fn session_rows(st: &State, rids: &[SessionRid]) -> Vec<(SessionRid, SessionRec)> {
    let mut out: Vec<(SessionRid, SessionRec)> = st
        .sessions
        .values()
        .filter(|(r, _)| rids.contains(r))
        .map(|(r, w)| {
            (
                *r,
                SessionRec {
                    id: w.id.clone(),
                    parent: w.parent.clone(),
                    label: w.label.clone(),
                    model: w.model.clone(),
                    thread: w.thread.clone(),
                    started_at: w.now,
                },
            )
        })
        .collect();
    out.sort_by_key(|(r, _)| *r);
    out
}

pub(crate) fn node_by_id(st: &State, id: &Uuid) -> Option<NodeRid> {
    let short = short_ref(RefKind::Node, id);
    st.node_refs
        .get(&short)?
        .iter()
        .copied()
        .find(|r| st.nodes.get(r).is_some_and(|n| n.id == *id))
}

pub(crate) fn signals_in(st: &State, memories: &[MemRid]) -> Vec<SignalWrite> {
    st.signals.iter().filter(|s| memories.contains(&s.memory)).cloned().collect()
}

pub(crate) fn spans_in(st: &State, target: SpanTarget, rids: &[u64]) -> Vec<MentionSpan> {
    rids.iter()
        .flat_map(|rid| {
            st.spans.get(&(target, *rid)).into_iter().flatten().map(move |s| MentionSpan {
                node: s.0,
                target,
                target_rid: *rid,
                start: s.1,
                len: s.2,
            })
        })
        .collect()
}

pub(crate) fn vector_rows(st: &State, space: SpaceId, after: VecRid, limit: u32) -> Vec<VectorRow> {
    st.vectors
        .range((std::ops::Bound::Excluded(after), std::ops::Bound::Unbounded))
        .filter(|(_, v)| v.space == space)
        .take(limit as usize)
        .map(|(rid, v)| VectorRow {
            rid: *rid,
            memory: v.memory,
            vec: v.vec.clone(),
        })
        .collect()
}

fn rec(id: &str, t: &Tombstone) -> TombstoneRec {
    TombstoneRec {
        id: id.to_string(),
        kind: t.kind.to_string(),
        deleted_at: t.deleted_at,
        reason: t.reason.clone(),
    }
}

/// Tombstones by id, the latest write of an id winning (as `INSERT OR REPLACE` does).
fn latest(st: &State) -> std::collections::BTreeMap<&str, &Tombstone> {
    st.tombstones.iter().map(|(id, t)| (id.as_str(), t)).collect()
}

pub(crate) fn tombstones(st: &State, offset: u64, limit: u32) -> Vec<TombstoneRec> {
    latest(st)
        .into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .map(|(id, t)| rec(id, t))
        .collect()
}

pub(crate) fn tombstone(st: &State, id: &str) -> Option<TombstoneRec> {
    latest(st).get(id).map(|t| rec(id, t))
}
