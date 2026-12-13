//! Maintenance and purge in the memory backend (P1a A10). Bulk changes snapshot the whole state
//! for rollback (they are rare).

use agent_memory_core::storage::*;

use crate::state::{JobState, State, Undo};
use crate::txn::Txn;

/// A consistency check of the indexes the state keeps next to its rows.
pub(crate) fn check(st: &State) -> CheckReport {
    let mut problems = Vec::new();
    for (rid, m) in &st.memories {
        if !st.refs.get(&m.r#ref).is_some_and(|v| v.contains(rid)) {
            problems.push(format!("memory {} is missing from the ref index", m.r#ref));
        }
        if st.ids.get(&m.id) != Some(rid) {
            problems.push(format!("memory {} is missing from the id index", m.r#ref));
        }
    }
    for rid in st.ids.values() {
        if !st.memories.contains_key(rid) {
            problems.push("the id index names a memory that does not exist".into());
        }
    }
    CheckReport {
        ok: problems.is_empty(),
        problems,
    }
}

impl Txn<'_> {
    fn snapshot(&mut self) {
        let old = self.st().clone();
        self.push_undo(Undo::State(Box::new(old)));
    }

    /// The memory backend has no separate derived rows: the lexical cache is dropped and rebuilt
    /// on the next search.
    pub(crate) fn rebuild_derived_impl(&mut self) -> Result<RebuildReport, StoreError> {
        let n = self.st().memories.len() as u64;
        self.st_mut();
        Ok(RebuildReport {
            memories: n,
            ..Default::default()
        })
    }

    pub(crate) fn purge_expired_impl(&mut self, p: &PurgePolicy) -> Result<PurgeReport, StoreError> {
        self.snapshot();
        let st = self.st_mut();
        let mut r = PurgeReport::default();
        let before = st.idem.len();
        st.idem.retain(|_, v| v.at >= p.idempotency_before);
        r.idempotency_keys = (before - st.idem.len()) as u64;
        for (_, e) in st.ops.iter_mut() {
            if e.at < p.idempotency_before {
                e.idempotency_key = None;
                e.input_hash = None;
                e.response = None;
            }
        }
        let n = st.events.len();
        st.events.retain(|(_, e)| e.at >= p.events_before);
        r.events = (n - st.events.len()) as u64;
        // The memory backend has no creation time on jobs: a dead job's last attempt time stands in.
        let dead: Vec<_> = st
            .jobs
            .values()
            .filter(|j| j.state == JobState::Dead && j.next_attempt_at < p.dead_jobs_before)
            .map(|j| j.rid)
            .collect();
        r.dead_jobs = dead.len() as u64;
        for rid in dead {
            st.jobs.remove(&rid);
        }
        Ok(r)
    }

    pub(crate) fn requeue_dead_impl(&mut self, now: Millis) -> Result<u64, StoreError> {
        let dead: Vec<_> = self.st().jobs.values().filter(|j| j.state == JobState::Dead).cloned().collect();
        let mut n = 0;
        for mut j in dead {
            let twin = self
                .st()
                .jobs
                .values()
                .any(|o| o.state == JobState::Ready && o.kind == j.kind && o.target == j.target);
            let rid = j.rid;
            if twin {
                self.log(|st| st.set_job(rid, None));
            } else {
                j.state = JobState::Ready;
                j.attempts = 0;
                j.next_attempt_at = now;
                j.last_error = None;
                self.log(|st| st.set_job(rid, Some(j)));
            }
            n += 1;
        }
        Ok(n)
    }

    pub(crate) fn purge_all_content_impl(&mut self, now: Millis, reason: &str) -> Result<u64, StoreError> {
        self.snapshot();
        let st = self.st_mut();
        let n = st.memories.len() as u64;
        let mut tombs: Vec<(String, Tombstone)> = Vec::new();
        for m in st.memories.values() {
            tombs.push((m.id.hyphenated(), tomb("memory", now, reason)));
        }
        for (e, _) in st.episodes.values() {
            tombs.push((e.id.hyphenated(), tomb("episode", now, reason)));
        }
        for w in st.watchpoints.values() {
            tombs.push((w.id.hyphenated(), tomb("watchpoint", now, reason)));
        }
        st.tombstones.extend(tombs);
        st.memories.clear();
        st.assertion_revisions.clear();
        st.assertion_births.clear();
        st.assertion_versions.clear();
        st.node_name_versions.clear();
        st.refs.clear();
        st.ids.clear();
        st.details.clear();
        st.mentions.clear();
        st.jobs.clear();
        st.signals.clear();
        st.link_hints.clear();
        st.links.clear();
        st.spans.clear();
        st.vectors.clear();
        st.vector_of.clear();
        st.episodes.clear();
        st.episode_revisions.clear();
        st.episode_message_revisions.clear();
        st.episode_ids.clear();
        st.evidence.clear();
        st.evidence_revisions.clear();
        st.notes.clear();
        st.note_deltas.clear();
        st.watchpoints.clear();
        st.nodes.retain(|_, n| n.is_self);
        // C4a: the sources go with their nodes (`srcseq` stays, so rids are not reused).
        st.kv
            .retain(|k, _| !k.starts_with("src:") && !k.starts_with("srcuri:") && !k.starts_with("srcch:"));
        st.node_keys.clear();
        st.node_refs.clear();
        let kept: Vec<_> = st.nodes.values().map(|n| (n.rid, n.name_key.clone(), n.r#ref.clone())).collect();
        for (rid, key, r) in kept {
            st.node_keys.entry(key).or_default().push(rid);
            st.node_refs.entry(r).or_default().push(rid);
        }
        Ok(n)
    }
}

fn tomb(kind: &'static str, now: Millis, reason: &str) -> Tombstone {
    Tombstone {
        kind,
        deleted_at: now,
        reason: reason.to_string(),
    }
}
