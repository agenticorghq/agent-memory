//! P1b-B3 on the memory backend: activation, exposures and detail archiving as `kv` entries
//! (`act:<rid>`, `exp:<scope>\0<rid>`, `arc:<rid>`), the stand-in for the columns and tables of
//! the embedded schema.

use std::collections::HashSet;

use agent_memory_core::model::activation::Activation;
use agent_memory_core::storage::*;

use crate::state::State;

pub fn act_key(rid: MemRid) -> String {
    format!("act:{:020}", rid.0)
}

pub fn sup_key(rid: MemRid) -> String {
    format!("sup:{:020}", rid.0)
}

/// P1b-gaps: the support counts (1 until a duplicate is merged in).
pub fn support_counts(st: &State, rids: &[MemRid]) -> Vec<(MemRid, u32)> {
    let mut sorted: Vec<MemRid> = rids.iter().copied().filter(|r| st.memories.contains_key(r)).collect();
    sorted.sort();
    sorted.dedup();
    sorted
        .into_iter()
        .map(|r| (r, st.kv.get(&sup_key(r)).and_then(|v| v.parse().ok()).unwrap_or(1)))
        .collect()
}

/// The `kv` keys that belong to a memory (activation, support, archive state, exposures).
pub fn keys_of(st: &State, rid: MemRid) -> Vec<String> {
    st.kv
        .keys()
        .filter(|k| {
            *k == &act_key(rid)
                || *k == &arc_key(rid)
                || *k == &crate::feedback::fbm_key(rid)
                || *k == &crate::feedback::ut_key(rid)
                || *k == &sup_key(rid)
                || (k.starts_with("exp:") && k.ends_with(&format!("\u{0}{:020}", rid.0)))
        })
        .cloned()
        .collect()
}

fn opt(v: Option<i64>) -> String {
    v.map_or("-".to_string(), |x| x.to_string())
}

fn parse_opt(s: &str) -> Option<i64> {
    s.parse().ok()
}

pub fn encode(a: &Activation) -> String {
    let events: Vec<String> = a.events.iter().map(|(t, w)| format!("{t}:{w:e}")).collect();
    format!(
        "{:e} {} {:e} {} {}",
        a.old_n,
        opt(a.old_first),
        a.decay,
        opt(a.tier_check_at),
        events.join(",")
    )
}

fn decode(s: &str) -> Option<Activation> {
    let mut it = s.splitn(5, ' ');
    let old_n = it.next()?.parse().ok()?;
    let old_first = parse_opt(it.next()?);
    let decay = it.next()?.parse().ok()?;
    let tier_check_at = parse_opt(it.next()?);
    let events = it
        .next()
        .unwrap_or("")
        .split(',')
        .filter(|e| !e.is_empty())
        .filter_map(|e| {
            let (t, w) = e.split_once(':')?;
            Some((t.parse().ok()?, w.parse().ok()?))
        })
        .collect();
    Some(Activation {
        events,
        old_n,
        old_first,
        decay,
        tier_check_at,
    })
}

pub fn activations(st: &State, rids: &[MemRid]) -> Vec<(MemRid, Activation)> {
    let mut sorted: Vec<MemRid> = rids.iter().copied().filter(|r| st.memories.contains_key(r)).collect();
    sorted.sort();
    sorted.dedup();
    sorted
        .into_iter()
        .map(|r| (r, st.kv.get(&act_key(r)).and_then(|v| decode(v)).unwrap_or_default()))
        .collect()
}

pub fn tier_due(st: &State, now: Millis, limit: u32) -> Vec<MemRid> {
    let mut due: Vec<(Millis, MemRid)> = st
        .kv
        .range("act:".to_string().."act;".to_string())
        .filter_map(|(k, v)| {
            let rid = MemRid(k.strip_prefix("act:")?.parse().ok()?);
            let a = decode(v)?;
            a.tier_check_at.filter(|t| *t <= now).map(|t| (t, rid))
        })
        .filter(|(_, r)| st.memories.contains_key(r))
        .collect();
    due.sort();
    due.into_iter().take(limit as usize).map(|x| x.1).collect()
}

/// Rules, time-bounded memories, active or probation identity, and memories that mention an
/// entity under an open touch watchpoint.
pub fn pinned(st: &State, rids: &[MemRid], now: Millis) -> Vec<MemRid> {
    let identity: HashSet<_> = st
        .identity
        .cores
        .values()
        .filter(|c| c.status.in_self_model())
        .map(|c| c.memory)
        .collect();
    let watched: Vec<NodeRid> = st
        .watchpoints
        .values()
        .filter(|w| w.done_at.is_none() && w.schedule.is_none())
        .filter_map(|w| w.on_entity)
        .collect();
    let mut out: Vec<MemRid> = rids
        .iter()
        .copied()
        .filter(|r| {
            let Some(m) = st.memories.get(r) else { return false };
            m.is_rule()
                || m.tags.iter().any(|t| t == PINNED_TAG)
                || m.valid_to.is_some_and(|t| t > now)
                || identity.contains(r)
                || st.mentions.get(r).into_iter().flatten().any(|x| watched.contains(&x.node))
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

pub fn exp_key(scope: &ExposureScope, rid: MemRid) -> String {
    format!("exp:{}\u{0}{:020}", scope.0, rid.0)
}

pub fn exposures_of(st: &State, rids: &[MemRid]) -> Vec<Exposure> {
    let mut out: Vec<Exposure> = st
        .kv
        .range("exp:".to_string().."exp;".to_string())
        .filter_map(|(k, v)| {
            let (scope, rid) = k.strip_prefix("exp:")?.split_once('\u{0}')?;
            let rid = MemRid(rid.parse().ok()?);
            let (rank, at) = v.split_once(' ')?;
            let (first_rank, shown_at) = (rank.parse().ok()?, at.parse().ok()?);
            rids.contains(&rid).then(|| Exposure {
                scope: ExposureScope(scope.to_string()),
                memory: rid,
                first_rank,
                shown_at,
            })
        })
        .collect();
    out.sort_by(|a, b| (a.memory, &a.scope.0).cmp(&(b.memory, &b.scope.0)));
    out
}

pub fn arc_key(rid: MemRid) -> String {
    format!("arc:{:020}", rid.0)
}

/// `(archive_at, archived)` of a memory's detail.
pub fn archive_state(st: &State, rid: MemRid) -> (Option<Millis>, bool) {
    st.kv
        .get(&arc_key(rid))
        .and_then(|v| {
            let (at, a) = v.split_once(' ')?;
            Some((parse_opt(at), a == "1"))
        })
        .unwrap_or((None, false))
}

pub fn archive_due(st: &State, now: Millis, limit: u32) -> Vec<MemRid> {
    let mut due: Vec<(Millis, MemRid)> = st
        .details
        .keys()
        .filter_map(|r| {
            let (at, archived) = archive_state(st, *r);
            at.filter(|t| !archived && *t <= now).map(|t| (t, *r))
        })
        .collect();
    due.sort();
    due.into_iter().take(limit as usize).map(|x| x.1).collect()
}

pub fn detail_archived(st: &State, rids: &[MemRid]) -> Vec<(MemRid, bool)> {
    let mut v: Vec<(MemRid, bool)> = rids
        .iter()
        .filter(|r| st.details.contains_key(r))
        .map(|r| (*r, archive_state(st, *r).1))
        .collect();
    v.sort();
    v.dedup();
    v
}

impl crate::txn::Txn<'_> {
    pub(crate) fn log_exposures_impl(&mut self, scope: &ExposureScope, rows: &[(MemRid, u32)], now: Millis) -> Result<(), StoreError> {
        for (rid, rank) in rows {
            let key = exp_key(scope, *rid);
            if self.st().memories.contains_key(rid) && !self.st().kv.contains_key(&key) {
                self.log(|st| st.set_kv(key, Some(format!("{rank} {now}"))));
            }
        }
        Ok(())
    }
}
