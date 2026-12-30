//! `query` and `count` over the memories of one store: the filter applied exactly, then the
//! structured filters, order and grouping of interfaces §8.11.

use agent_memory_core::model::query::{compare, group_counts, text_matches, Standing};
use agent_memory_core::storage::*;

use crate::state::State;

/// Whether node `rid` has the name key `key` (its name or an alias), merges followed (C6b): a
/// node merged with one that has the key has it.
fn node_has_key(st: &State, rid: NodeRid, key: &str) -> bool {
    let c = st.canon(rid);
    st.node_keys.get(key).is_some_and(|v| v.iter().any(|n| st.canon(*n) == c))
}

fn stands(st: &State, m: &Memory, s: Standing, f: &MemoryFilter) -> bool {
    let linked = |from: MemRid, kind, to: MemRid| st.links.contains_key(&(from, kind, to));
    let admitted = |rid: &MemRid| st.memories.get(rid).is_some_and(|o| f.admits(o));
    match s {
        Standing::Superseded => {
            m.valid_to.is_some()
                && (st.memories.values().any(|n| n.supersedes == Some(m.rid))
                    || st.links.keys().any(|(_, k, to)| *k == LinkType::Supersedes && *to == m.rid))
        }
        Standing::Replaces(old) => {
            st.memories.get(&old).is_some_and(|o| o.valid_to.is_some())
                && (m.supersedes == Some(old) || linked(m.rid, LinkType::Supersedes, old))
        }
        Standing::Contested => st
            .links
            .keys()
            .filter(|(_, k, _)| *k == LinkType::Contradicts)
            .any(|(from, _, to)| (*from == m.rid && admitted(to)) || (*to == m.rid && admitted(from))),
    }
}

fn matches(st: &State, m: &Memory, q: &MemoryQuery) -> bool {
    if !q.filter.admits(m) || q.exclude == Some(m.rid) {
        return false;
    }
    if !q.kinds.is_empty() && !q.kinds.contains(&m.kind()) {
        return false;
    }
    let graph = q.subject.is_some() || q.predicate.is_some() || q.object.is_some() || q.about.is_some();
    if graph {
        // Graph filters see a memory from its link stage, through its claim edge and mention edges
        // (interfaces §8.11).
        if m.stage < q.graph_min_stage {
            return false;
        }
        let claim = match (m.subject_rid, m.object_rid, &m.triple) {
            (Some(s), Some(o), Some(t)) => Some((s, t.predicate.as_str(), o)),
            _ => None,
        };
        if q.subject.as_ref().is_some_and(|k| claim.is_none_or(|c| !node_has_key(st, c.0, k))) {
            return false;
        }
        if q.predicate.as_ref().is_some_and(|p| claim.is_none_or(|c| c.1 != p)) {
            return false;
        }
        if q.object.as_ref().is_some_and(|k| claim.is_none_or(|c| !node_has_key(st, c.2, k))) {
            return false;
        }
        if let Some(k) = &q.about {
            let mentioned = st.mentions.get(&m.rid).into_iter().flatten().any(|x| node_has_key(st, x.node, k));
            if !mentioned {
                return false;
            }
        }
    }
    if !q.tags.iter().all(|t| m.tags.contains(t)) {
        return false;
    }
    if let Some(text) = &q.text {
        let detail = st.details.get(&m.rid).map(String::as_str).unwrap_or("");
        if !text_matches(text, &[&m.text, &m.search_extra, detail]) {
            return false;
        }
    }
    if q.valid_from_in.is_some_and(|(from, to)| m.valid_from < from || m.valid_from >= to) {
        return false;
    }
    if !q.around.is_empty() && !q.around.iter().any(|w| w.contains(m.valid_from)) {
        return false;
    }
    if q.min_salience.is_some_and(|min| m.appraisal.salience < min) {
        return false;
    }
    if q.emotion.is_some_and(|e| !agent_memory_core::model::query::emotion_matches(m, e)) {
        return false;
    }
    if q.session.as_ref().is_some_and(|id| m.session.as_ref() != Some(id)) {
        return false;
    }
    if q.source.is_some_and(|s| m.source.as_ref().map(|x| x.source) != Some(s)) {
        return false;
    }
    if q.anchor.as_ref().is_some_and(|a| m.source.as_ref().map(|x| &x.anchor) != Some(a)) {
        return false;
    }
    if q.standing.is_some_and(|s| !stands(st, m, s, &q.filter)) {
        return false;
    }
    q.stale.is_none_or(|s| m.stale == s)
}

fn sorted<'a>(st: &'a State, q: &MemoryQuery) -> Vec<&'a Memory> {
    let mut v: Vec<&Memory> = st.memories.values().filter(|m| matches(st, m, q)).collect();
    v.sort_by(|a, b| compare(a, b, q.order));
    v
}

pub fn query(st: &State, q: &MemoryQuery) -> Page<Memory> {
    let all = sorted(st, q);
    let total = all.len() as u64;
    let start = (q.offset as usize).min(all.len());
    let end = start.saturating_add(q.limit as usize).min(all.len());
    let items = all[start..end].iter().map(|m| (*m).clone()).collect();
    let next_offset = (end < all.len()).then_some(end as u32);
    Page { items, total, next_offset }
}

/// Groups ordered by count descending then key; `day` and `month` by key (interfaces §8.11).
pub fn count(st: &State, q: &MemoryQuery, by: GroupBy) -> Vec<(String, u64)> {
    group_counts(st.memories.values().filter(|m| matches(st, m, q)), by)
}
