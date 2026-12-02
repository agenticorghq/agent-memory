//! `query` and `count` over the memories of one store: the filter applied exactly, then the
//! structured filters, order and grouping of interfaces §8.11.

use std::collections::HashMap;

use agent_memory_core::model::enums::{Sensitivity, Status};
use agent_memory_core::storage::*;
use agent_memory_core::text::{name_key, terms};

use crate::state::State;

/// Whether `m` passes the filter every read applies (storage §5).
pub fn visible(m: &Memory, f: &MemoryFilter) -> bool {
    let status_ok =
        f.statuses.contains(&m.status) || (m.status == Status::Staged && f.own_trajectory.is_some() && m.trajectory == f.own_trajectory);
    let time_ok = match f.at {
        TimeSel::Current(now) => m.valid_at(now),
        TimeSel::AsOf(t) => m.valid_at(t),
        TimeSel::Any => true,
    };
    status_ok
        && time_ok
        && f.min_trust.is_none_or(|t| m.trust.rank() >= t.rank())
        && (f.include_personal || m.sensitivity == Sensitivity::Normal)
}

/// The name keys a memory mentions in any role: its `about` names, its triple's ends and its
/// mention edges (rule targets).
fn mentioned_keys(st: &State, m: &Memory) -> Vec<String> {
    let mut keys: Vec<String> = m.link_hints.about.iter().map(|a| name_key(a)).collect();
    if let Some(t) = &m.triple {
        keys.push(name_key(&t.subject));
        keys.push(name_key(&t.object));
    }
    for mention in st.mentions.get(&m.rid).into_iter().flatten() {
        if let Some(n) = st.nodes.get(&mention.node) {
            keys.push(n.name_key.clone());
        }
    }
    keys
}

fn matches(st: &State, m: &Memory, q: &MemoryQuery) -> bool {
    if !visible(m, &q.filter) || q.exclude == Some(m.rid) {
        return false;
    }
    if !q.kinds.is_empty() && !q.kinds.contains(&m.kind()) {
        return false;
    }
    let graph = q.subject.is_some() || q.predicate.is_some() || q.object.is_some() || q.about.is_some();
    if graph {
        // Graph filters see a memory from its link stage (interfaces §8.11).
        if m.stage < q.graph_min_stage {
            return false;
        }
        let t = m.triple.as_ref();
        if q.subject.as_ref().is_some_and(|s| t.is_none_or(|t| name_key(&t.subject) != *s)) {
            return false;
        }
        if q.predicate.as_ref().is_some_and(|p| t.is_none_or(|t| t.predicate != *p)) {
            return false;
        }
        if q.object.as_ref().is_some_and(|o| t.is_none_or(|t| name_key(&t.object) != *o)) {
            return false;
        }
        if q.about.as_ref().is_some_and(|a| !mentioned_keys(st, m).contains(a)) {
            return false;
        }
    }
    if !q.tags.iter().all(|t| m.tags.contains(t)) {
        return false;
    }
    if let Some(text) = &q.text {
        let mut hay = terms(&m.text);
        hay.extend(terms(&m.search_extra));
        if let Some(d) = st.details.get(&m.rid) {
            hay.extend(terms(d));
        }
        if !terms(text).iter().all(|t| hay.contains(t)) {
            return false;
        }
    }
    if q.valid_from_in.is_some_and(|(from, to)| m.valid_from < from || m.valid_from >= to) {
        return false;
    }
    if !q.around.is_empty() && !q.around.iter().any(|w| w.contains(m.valid_from)) {
        return false;
    }
    q.stale.is_none_or(|s| m.stale == s)
}

fn sorted<'a>(st: &'a State, q: &MemoryQuery) -> Vec<&'a Memory> {
    let mut v: Vec<&Memory> = st.memories.values().filter(|m| matches(st, m, q)).collect();
    v.sort_by(|a, b| {
        let tie = a.recorded_at.cmp(&b.recorded_at).then_with(|| a.r#ref.cmp(&b.r#ref));
        match q.order {
            Order::Oldest => a.valid_from.cmp(&b.valid_from).then(tie),
            Order::Newest => b.valid_from.cmp(&a.valid_from).then(tie.reverse()),
            Order::Salience => b.appraisal.salience.total_cmp(&a.appraisal.salience).then(tie.reverse()),
        }
    });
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

fn group_key(st: &State, m: &Memory, by: GroupBy) -> String {
    use agent_memory_core::proto::time::{format_day, format_month};
    match by {
        GroupBy::None => String::new(),
        GroupBy::Kind => m.kind().word().to_string(),
        GroupBy::Predicate => m.triple.as_ref().map(|t| t.predicate.clone()).unwrap_or_default(),
        GroupBy::Subject => match m.subject_rid.and_then(|r| st.nodes.get(&r)) {
            Some(n) => n.name.clone(),
            None => m.triple.as_ref().map(|t| t.subject.clone()).unwrap_or_default(),
        },
        GroupBy::Emotion => agent_memory_core::model::emotion_word(m.appraisal.emotion).to_string(),
        GroupBy::Day => format_day(m.valid_from),
        GroupBy::Month => format_month(m.valid_from),
        GroupBy::Source => String::new(),
    }
}

/// Groups ordered by count descending then key; `day` and `month` by key (interfaces §8.11).
pub fn count(st: &State, q: &MemoryQuery, by: GroupBy) -> Vec<(String, u64)> {
    let mut groups: HashMap<String, u64> = HashMap::new();
    for m in st.memories.values().filter(|m| matches(st, m, q)) {
        *groups.entry(group_key(st, m, by)).or_default() += 1;
    }
    let mut out: Vec<(String, u64)> = groups.into_iter().collect();
    match by {
        GroupBy::Day | GroupBy::Month => out.sort_by(|a, b| a.0.cmp(&b.0)),
        _ => out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0))),
    }
    out
}
