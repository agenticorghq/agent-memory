//! The identity layer in the memory backend (P1b B6): core memories, the identity log with its
//! lineage, and `entity_stats`. One value holds them all so that a savepoint restores them with one
//! undo entry (the layer is small).

use std::collections::BTreeMap;

use agent_memory_core::model::identity::*;
use agent_memory_core::model::memory::NodeRid;
use agent_memory_core::storage::*;

use crate::state::{State, Undo};
use crate::txn::Txn;

#[derive(Debug, Clone, Default)]
pub struct IdentityState {
    pub cores: BTreeMap<CoreRid, CoreMemory>,
    pub next_core: u64,
    pub log: Vec<IdentityLogRow>,
    pub lineage: BTreeMap<u64, Vec<LineageRow>>,
    pub stats: BTreeMap<NodeRid, EntityStats>,
}

fn unknown(what: &str) -> StoreError {
    StoreError::new(StoreErrorKind::NotFound, format!("unknown {what}"))
}

pub(crate) fn core_memories(st: &State, statuses: &[CoreStatus]) -> Vec<CoreMemory> {
    let mut v: Vec<CoreMemory> = st
        .identity
        .cores
        .values()
        .filter(|c| statuses.is_empty() || statuses.contains(&c.status))
        .cloned()
        .collect();
    v.sort_by(|a, b| {
        a.facet
            .cmp(&b.facet)
            .then(b.strength.total_cmp(&a.strength))
            .then_with(|| a.r#ref.cmp(&b.r#ref))
    });
    v
}

pub(crate) fn cores_by_rid(st: &State, rids: &[CoreRid]) -> Vec<CoreMemory> {
    rids.iter().filter_map(|r| st.identity.cores.get(r).cloned()).collect()
}

pub(crate) fn core_by_ref(st: &State, short: &str) -> Vec<CoreMemory> {
    st.identity.cores.values().filter(|c| c.r#ref == short).cloned().collect()
}

pub(crate) fn relationship(st: &State, node: NodeRid) -> Option<CoreMemory> {
    st.identity
        .cores
        .values()
        .filter(|c| {
            c.facet == Facet::Relationship && c.counterpart == Some(node) && matches!(c.status, CoreStatus::Probation | CoreStatus::Active)
        })
        .max_by(|a, b| a.strength.total_cmp(&b.strength).then(b.rid.cmp(&a.rid)))
        .cloned()
}

pub(crate) fn identity_log(st: &State, q: &IdentityQuery) -> Vec<IdentityLogRow> {
    let limit = if q.limit == 0 { usize::MAX } else { q.limit as usize };
    st.identity
        .log
        .iter()
        .rev()
        .filter(|r| q.since.is_none_or(|s| r.at >= s))
        .filter(|r| q.before.is_none_or(|b| r.seq < b))
        .filter(|r| q.from.is_none_or(|f| r.seq >= f))
        .filter(|r| q.until.is_none_or(|u| r.at <= u))
        .filter(|r| q.facets.is_empty() || q.facets.contains(&r.facet))
        .filter(|r| q.kinds.is_empty() || q.kinds.contains(&r.change))
        .take(limit)
        .cloned()
        .collect()
}

pub(crate) fn identity_change(st: &State, seq: u64) -> Option<IdentityLogRow> {
    st.identity.log.iter().find(|r| r.seq == seq).cloned()
}

pub(crate) fn identity_lineage(st: &State, seq: u64) -> Vec<LineageRow> {
    let mut v = st.identity.lineage.get(&seq).cloned().unwrap_or_default();
    v.sort_by(|a, b| {
        (b.role as i64)
            .cmp(&(a.role as i64))
            .then(b.weight.total_cmp(&a.weight))
            .then_with(|| a.memory_id.hyphenated().cmp(&b.memory_id.hyphenated()))
    });
    v
}

pub(crate) fn entity_stats(st: &State, node: NodeRid) -> Option<EntityStats> {
    st.identity.stats.get(&node).cloned()
}

impl Txn<'_> {
    fn identity_undo(&mut self) {
        let snapshot = Box::new(self.st().identity.clone());
        self.push_undo(Undo::Identity(snapshot));
    }

    pub(crate) fn put_core_impl(&mut self, n: &NewCore) -> Result<CoreRid, StoreError> {
        if !self.st().memories.contains_key(&n.memory) {
            return Err(unknown("memory"));
        }
        if n.facet == Facet::Relationship && n.counterpart.is_none() {
            return Err(StoreError::new(
                StoreErrorKind::Invalid,
                "a relationship core memory needs its counterpart",
            ));
        }
        let live = |s: CoreStatus| matches!(s, CoreStatus::Candidate | CoreStatus::Probation | CoreStatus::Active);
        if live(n.status) && self.st().identity.cores.values().any(|c| c.memory == n.memory && live(c.status)) {
            return Err(StoreError::new(StoreErrorKind::Conflict, "the memory is already a core memory"));
        }
        self.identity_undo();
        let st = self.st_mut();
        st.identity.next_core += 1;
        let rid = CoreRid(st.identity.next_core);
        let mut row = n.clone();
        row.rid = rid;
        st.identity.cores.insert(rid, row);
        Ok(rid)
    }

    pub(crate) fn update_cores_impl(&mut self, changes: &[CoreChange]) -> Result<(), StoreError> {
        for ch in changes {
            if !self.st().identity.cores.contains_key(&ch.rid) {
                return Err(unknown("core memory"));
            }
        }
        self.identity_undo();
        let st = self.st_mut();
        for ch in changes {
            if let Some(c) = st.identity.cores.get_mut(&ch.rid) {
                if let Some(s) = ch.status {
                    c.status = s;
                }
                if let Some(l) = ch.last_change {
                    c.last_change = Some(l);
                }
                if let Some(e) = ch.ended_at {
                    c.ended_at = e;
                }
                if let Some(a) = ch.activated_at {
                    c.activated_at = a;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn log_identity_impl(&mut self, row: &NewIdentityLog, lineage: &[LineageRow]) -> Result<u64, StoreError> {
        self.identity_undo();
        let st = self.st_mut();
        let seq = st.identity.log.last().map_or(0, |r| r.seq) + 1;
        let mut r = row.clone();
        r.seq = seq;
        st.identity.log.push(r);
        if !lineage.is_empty() {
            st.identity.lineage.insert(seq, lineage.to_vec());
        }
        Ok(seq)
    }

    pub(crate) fn put_lineage_impl(&mut self, change: u64, lineage: &[LineageRow]) -> Result<(), StoreError> {
        self.identity_undo();
        let rows = self.st_mut().identity.lineage.entry(change).or_default();
        for l in lineage {
            match rows.iter_mut().find(|x| x.memory_id == l.memory_id) {
                Some(x) => *x = l.clone(),
                None => rows.push(l.clone()),
            }
        }
        Ok(())
    }

    pub(crate) fn put_entity_stats_impl(&mut self, deltas: &[EntityStatsDelta]) -> Result<(), StoreError> {
        self.identity_undo();
        let st = self.st_mut();
        for d in deltas {
            st.identity.stats.entry(d.node).or_default().add(&d.delta);
        }
        Ok(())
    }
}
