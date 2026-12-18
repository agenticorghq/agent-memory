//! Knowledge intervals over the current in-memory assertion projection.

use std::ops::Bound::{Excluded, Unbounded};

use agent_memory_core::model::enums::{RetiredReason, Stage, Status, Tier};
use agent_memory_core::storage::*;

use crate::state::{State, Undo};
use crate::txn::Txn;

#[derive(Debug, Clone)]
pub struct ClosedVersion {
    from: Revision,
    to: Revision,
    valid_to: Option<Millis>,
    status: Status,
    retired_reason: Option<RetiredReason>,
    retired_at: Option<Millis>,
    stage: Stage,
    tier: Tier,
    subject_rid: Option<NodeRid>,
    object_rid: Option<NodeRid>,
    triple: Option<RawTriple>,
    supersedes: Option<MemRid>,
    epoch: u32,
    appraisal: Appraisal,
    stale: bool,
    row_version: u64,
}

impl ClosedVersion {
    fn new(from: Revision, to: Revision, memory: &Memory) -> Self {
        Self {
            from,
            to,
            valid_to: memory.valid_to,
            status: memory.status,
            retired_reason: memory.retired_reason,
            retired_at: memory.retired_at,
            stage: memory.stage,
            tier: memory.tier,
            subject_rid: memory.subject_rid,
            object_rid: memory.object_rid,
            triple: memory.triple.clone(),
            supersedes: memory.supersedes,
            epoch: memory.epoch,
            appraisal: memory.appraisal,
            stale: memory.stale,
            row_version: memory.row_version,
        }
    }

    fn project(&self, current: &Memory) -> Memory {
        Memory {
            valid_to: self.valid_to,
            status: self.status,
            retired_reason: self.retired_reason,
            retired_at: self.retired_at,
            stage: self.stage,
            tier: self.tier,
            subject_rid: self.subject_rid,
            object_rid: self.object_rid,
            triple: self.triple.clone(),
            supersedes: self.supersedes,
            epoch: self.epoch,
            appraisal: self.appraisal,
            stale: self.stale,
            row_version: self.row_version,
            ..current.clone()
        }
    }
}

impl State {
    pub(crate) fn pending_revision(&self) -> Revision {
        Revision(self.knowledge_latest.0 + 1)
    }

    pub(crate) fn set_assertion_revision(&mut self, rid: MemRid, revision: Option<Revision>) -> Undo {
        let old = match revision {
            Some(k) => self.assertion_revisions.insert(rid, k),
            None => self.assertion_revisions.remove(&rid),
        };
        Undo::AssertionRevision(rid, old)
    }

    pub(crate) fn set_assertion_birth(&mut self, time: Revision, rid: Option<MemRid>) -> Undo {
        let old = match rid {
            Some(r) => self.assertion_births.insert(time, r),
            None => self.assertion_births.remove(&time),
        };
        Undo::AssertionBirth(time, old)
    }

    pub(crate) fn set_episode_revision(&mut self, rid: EpisodeRid, revision: Option<Revision>) -> Undo {
        let old = match revision {
            Some(k) => self.episode_revisions.insert(rid, k),
            None => self.episode_revisions.remove(&rid),
        };
        Undo::EpisodeRevision(rid, old)
    }

    pub(crate) fn set_message_revision(&mut self, key: (EpisodeRid, u32), revision: Option<Revision>) -> Undo {
        let old = match revision {
            Some(k) => self.episode_message_revisions.insert(key, k),
            None => self.episode_message_revisions.remove(&key),
        };
        Undo::MessageRevision(key, old)
    }

    pub(crate) fn set_node_name_version(&mut self, key: (NodeRid, Revision), name: Option<String>) -> Undo {
        let old = match name {
            Some(value) => self.node_name_versions.insert(key, value),
            None => self.node_name_versions.remove(&key),
        };
        Undo::NodeNameVersion(key, old)
    }

    fn node_name_at(&self, node: NodeRid, revision: Revision) -> Option<&str> {
        let closed = self.node_name_versions.range((Excluded((node, revision)), Unbounded)).next();
        if let Some((_, name)) = closed.filter(|((rid, _), _)| *rid == node) {
            return Some(name);
        }
        self.nodes.get(&node).map(|row| row.name.as_str())
    }

    pub(crate) fn episode_at(&self, rid: EpisodeRid, revision: Revision) -> Option<(Episode, Vec<EpisodeMessage>)> {
        if self.episode_revisions.get(&rid).is_none_or(|k| *k > revision) {
            return None;
        }
        let (ep, messages) = self.episodes.get(&rid)?;
        let eligible = messages
            .iter()
            .filter(|m| self.episode_message_revisions.get(&(rid, m.seq)).is_none_or(|k| *k <= revision))
            .cloned()
            .collect();
        Some((ep.clone(), eligible))
    }

    pub(crate) fn set_assertion_versions(&mut self, rid: MemRid, versions: Option<Vec<ClosedVersion>>) -> Undo {
        let old = match versions {
            Some(v) => self.assertion_versions.insert(rid, v),
            None => self.assertion_versions.remove(&rid),
        };
        Undo::AssertionVersions(rid, old)
    }

    pub(crate) fn historical_memories(
        &self,
        revision: Revision,
        filter: &MemoryFilter,
        through: MemRid,
        limit: u32,
    ) -> Result<Vec<Memory>, StoreError> {
        if revision < self.knowledge_cutover || revision > self.knowledge_latest {
            return Err(StoreError::new(StoreErrorKind::Invalid, "knowledge revision is unavailable"));
        }
        let Some((_, last)) = self.assertion_births.range(..=revision).next_back() else {
            return Ok(Vec::new());
        };
        Ok(self
            .memories
            .range(..=through.min(*last))
            .rev()
            .filter(|(_, row)| !row.is_rule() && row.retired_reason != Some(RetiredReason::Retracted))
            .filter_map(|(rid, live)| {
                if self.assertion_revisions.get(rid).is_some_and(|k| *k <= revision) {
                    return filter.admits(live).then(|| live.clone());
                }
                let versions = self.assertion_versions.get(rid)?;
                let i = versions.partition_point(|v| v.from <= revision).checked_sub(1)?;
                let version = &versions[i];
                if revision >= version.to {
                    return None;
                }
                let row = version.project(live);
                filter.admits(&row).then_some(row)
            })
            .take(limit as usize)
            .map(|mut row| {
                row.has_detail = false;
                if let Some(triple) = row.triple.as_mut() {
                    if let Some(name) = row.subject_rid.and_then(|rid| self.node_name_at(rid, revision)) {
                        triple.subject = name.to_string();
                    }
                    if let Some(name) = row.object_rid.and_then(|rid| self.node_name_at(rid, revision)) {
                        triple.object = name.to_string();
                    }
                }
                row
            })
            .collect())
    }
}

impl Txn<'_> {
    pub(crate) fn advance_knowledge(&mut self) -> Result<(), StoreError> {
        let next = self.st().pending_revision();
        if next.0 - self.st().knowledge_cutover.0 > u64::from(u32::MAX) {
            return Err(StoreError::new(StoreErrorKind::Integrity, "knowledge revision clock exhausted"));
        }
        self.st_mut().knowledge_latest = next;
        Ok(())
    }

    pub(crate) fn add_assertion(&mut self, row: Memory) {
        let rid = row.rid;
        self.log(|st| st.set_assertion_revision(rid, Some(st.pending_revision())));
        self.log(|st| st.set_assertion_birth(st.pending_revision(), Some(rid)));
        self.log(|st| st.set_mem(rid, Some(row)));
    }

    pub(crate) fn update_assertion(&mut self, row: Memory) {
        let rid = row.rid;
        if row.retired_reason == Some(RetiredReason::Retracted) {
            self.invalidate_assertion(rid);
            self.log(|st| st.set_mem(rid, Some(row)));
            return;
        }
        let old = &self.st().memories[&rid];
        let next = self.st().pending_revision();
        let from = self.st().assertion_revisions[&rid];
        let changed = old.valid_to != row.valid_to
            || old.status != row.status
            || old.retired_reason != row.retired_reason
            || old.retired_at != row.retired_at
            || old.stage != row.stage
            || old.tier != row.tier
            || old.subject_rid != row.subject_rid
            || old.object_rid != row.object_rid
            || old.triple != row.triple
            || old.supersedes != row.supersedes
            || old.epoch != row.epoch
            || old.appraisal != row.appraisal
            || old.stale != row.stale;
        if !old.is_rule() && from < next && changed {
            let version = ClosedVersion::new(from, next, old);
            self.log(|st| {
                let versions = st.assertion_versions.entry(rid).or_default();
                let len = versions.len();
                versions.push(version);
                Undo::AssertionTail(rid, len)
            });
            self.log(|st| st.set_assertion_revision(rid, Some(next)));
        }
        self.log(|st| st.set_mem(rid, Some(row)));
    }

    pub(crate) fn add_episode(&mut self, rid: EpisodeRid, value: (Episode, Vec<EpisodeMessage>)) {
        self.log(|st| st.set_episode_revision(rid, Some(st.pending_revision())));
        self.log(|st| st.set_episode(rid, Some(value)));
    }

    pub(crate) fn record_node_rename(&mut self, node: NodeRid, previous: &str) {
        let key = (node, self.st().pending_revision());
        if !self.st().node_name_versions.contains_key(&key) {
            self.log(|st| st.set_node_name_version(key, Some(previous.to_string())));
        }
    }

    pub(crate) fn forget_assertion_versions(&mut self, rid: MemRid) {
        self.log(|st| st.set_assertion_versions(rid, None));
        self.log(|st| st.set_assertion_revision(rid, None));
    }

    pub(crate) fn invalidate_assertion(&mut self, rid: MemRid) {
        if !self.st().memories.contains_key(&rid) {
            return;
        }
        self.log(|st| st.set_assertion_versions(rid, None));
        self.log(|st| st.set_assertion_revision(rid, Some(st.pending_revision())));
    }

    pub(crate) fn invalidate_message_history(&mut self, episode: EpisodeRid, seq: u32) {
        let rids: Vec<MemRid> = self
            .st()
            .evidence
            .iter()
            .filter(|e| e.episode == episode && e.seq == seq)
            .map(|e| e.memory)
            .chain(
                self.st()
                    .episodes
                    .get(&episode)
                    .into_iter()
                    .flat_map(|(_, messages)| messages)
                    .filter(|m| m.seq == seq)
                    .flat_map(|m| m.memories.iter().copied()),
            )
            .collect();
        self.log(|st| st.set_message_revision((episode, seq), Some(st.pending_revision())));
        for rid in rids {
            self.invalidate_assertion(rid);
        }
    }

    pub(crate) fn erase_node_history(&mut self, node: NodeRid) {
        let names: Vec<_> = self
            .st()
            .node_name_versions
            .range((node, Revision(0))..=(node, Revision(u64::MAX)))
            .map(|(key, _)| *key)
            .collect();
        for key in names {
            self.log(|st| st.set_node_name_version(key, None));
        }
        let rids: Vec<_> = self
            .st()
            .assertion_versions
            .iter()
            .filter(|(_, versions)| versions.iter().any(|v| v.subject_rid == Some(node) || v.object_rid == Some(node)))
            .map(|(rid, _)| *rid)
            .collect();
        for rid in rids {
            self.invalidate_assertion(rid);
        }
    }
}
