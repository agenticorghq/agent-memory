//! Read snapshots and write transactions over a [`State`].

use std::sync::{Arc, RwLockWriteGuard};

use agent_memory_core::model::enums::{Authority, RuleScope, Stage, Status};
use agent_memory_core::ports::Uuid;
use agent_memory_core::storage::*;

use crate::query;
use crate::state::{Job, JobState, State, Undo};

/// A consistent snapshot for the life of a read transaction.
pub struct Snapshot {
    pub state: Arc<State>,
}

/// A write transaction: changes are applied in place under the store's write lock and undone on
/// rollback or drop.
pub struct Txn<'a> {
    guard: RwLockWriteGuard<'a, Arc<State>>,
    undo: Vec<Undo>,
    committed: bool,
}

impl<'a> Txn<'a> {
    pub fn new(guard: RwLockWriteGuard<'a, Arc<State>>) -> Self {
        let mut t = Txn {
            guard,
            undo: Vec::new(),
            committed: false,
        };
        let counters = t.st().counters;
        t.undo.push(Undo::Counters(counters));
        t
    }

    fn st(&self) -> &State {
        &self.guard
    }

    /// Mutable state; clones it only when a reader still holds the previous snapshot.
    fn st_mut(&mut self) -> &mut State {
        Arc::make_mut(&mut self.guard)
    }

    fn log(&mut self, f: impl FnOnce(&mut State) -> Undo) {
        let u = f(self.st_mut());
        self.undo.push(u);
    }

    fn counters_undo(&mut self) {
        let c = self.st().counters;
        self.undo.push(Undo::Counters(c));
    }
}

impl Drop for Txn<'_> {
    fn drop(&mut self) {
        if !self.committed {
            while let Some(u) = self.undo.pop() {
                self.st_mut().undo(u);
            }
        }
    }
}

fn not_found(what: &str) -> StoreError {
    StoreError::new(StoreErrorKind::NotFound, format!("unknown {what}"))
}

macro_rules! read_impl {
    ($t:ty) => {
        impl ReadTxn for $t {
            fn revision(&self) -> Result<Revision, StoreError> {
                Ok(Revision(self.st().counters.revision))
            }
            fn memories(&self, rids: &[MemRid]) -> Result<Vec<Memory>, StoreError> {
                Ok(rids.iter().filter_map(|r| self.st().memories.get(r).cloned()).collect())
            }
            fn by_ref(&self, short: &ShortRef) -> Result<Vec<MemRid>, StoreError> {
                Ok(self.st().refs.get(short).cloned().unwrap_or_default())
            }
            fn by_id(&self, id: &Uuid) -> Result<Option<MemRid>, StoreError> {
                Ok(self.st().ids.get(id).copied())
            }
            fn details(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, String)>, StoreError> {
                Ok(rids
                    .iter()
                    .filter_map(|r| self.st().details.get(r).map(|d| (*r, d.clone())))
                    .collect())
            }
            fn query(&self, q: &MemoryQuery) -> Result<Page<Memory>, StoreError> {
                Ok(query::query(self.st(), q))
            }
            fn count(&self, q: &MemoryQuery, by: GroupBy) -> Result<Vec<(String, u64)>, StoreError> {
                Ok(query::count(self.st(), q, by))
            }
            fn rules(&self, scope: Option<RuleScope>) -> Result<Vec<Memory>, StoreError> {
                Ok(self
                    .st()
                    .memories
                    .values()
                    .filter(|m| m.authority == Authority::Rule && scope.is_none_or(|s| m.rule_scope == Some(s)))
                    .cloned()
                    .collect())
            }
            fn rule_by_key(&self, key: &RuleKey) -> Result<Option<Memory>, StoreError> {
                Ok(self
                    .st()
                    .memories
                    .values()
                    .find(|m| {
                        m.rule_key.as_deref() == Some(key) && matches!(m.status, Status::Proposed | Status::Active) && m.valid_to.is_none()
                    })
                    .cloned())
            }
            fn mentions_in(&self, memories: &[MemRid]) -> Result<Vec<Mention>, StoreError> {
                Ok(memories
                    .iter()
                    .flat_map(|r| self.st().mentions.get(r).cloned().unwrap_or_default())
                    .collect())
            }
            fn nodes(&self, rids: &[NodeRid]) -> Result<Vec<Node>, StoreError> {
                Ok(rids.iter().filter_map(|r| self.st().nodes.get(r).cloned()).collect())
            }
            fn nodes_by_key(&self, keys: &[NameKey]) -> Result<Vec<Node>, StoreError> {
                let mut rids: Vec<NodeRid> = keys
                    .iter()
                    .flat_map(|k| self.st().node_keys.get(k).cloned().unwrap_or_default())
                    .collect();
                rids.sort();
                rids.dedup();
                self.nodes(&rids)
            }
            fn node_by_ref(&self, short: &ShortRef) -> Result<Vec<Node>, StoreError> {
                let rids = self.st().node_refs.get(short).cloned().unwrap_or_default();
                self.nodes(&rids)
            }
            fn self_node(&self) -> Result<Option<Node>, StoreError> {
                Ok(self.st().nodes.values().find(|n| n.is_self).cloned())
            }
            fn pipeline_depth(&self) -> Result<PipelineDepth, StoreError> {
                let st = self.st();
                let mut d = PipelineDepth {
                    pending_memories: st.memories.values().filter(|m| m.stage < Stage::Consolidated).count() as u64,
                    ..Default::default()
                };
                for j in st.jobs.values() {
                    match j.state {
                        JobState::Ready => d.ready_jobs += 1,
                        JobState::Leased => d.leased_jobs += 1,
                        JobState::Dead => d.dead_jobs += 1,
                    }
                }
                Ok(d)
            }
            fn idempotent_response(&self, caller: &CredentialId, key: &str) -> Result<Option<StoredResponse>, StoreError> {
                Ok(self.st().idem.get(&(caller.clone(), key.to_string())).cloned())
            }
        }
    };
}

impl Snapshot {
    fn st(&self) -> &State {
        &self.state
    }
}

read_impl!(Snapshot);
read_impl!(Txn<'_>);

impl WriteTxn for Txn<'_> {
    fn savepoint(&mut self) -> Result<Savepoint, StoreError> {
        Ok(Savepoint(self.undo.len() as u64))
    }

    fn rollback_to(&mut self, sp: Savepoint) -> Result<(), StoreError> {
        while self.undo.len() as u64 > sp.0 {
            let u = self.undo.pop().expect("undo entry");
            self.st_mut().undo(u);
        }
        Ok(())
    }

    fn put_session(&mut self, s: &SessionWrite) -> Result<SessionRid, StoreError> {
        if let Some((rid, _)) = self.st().sessions.get(&s.id).cloned() {
            let id = s.id.clone();
            let w = s.clone();
            self.log(|st| st.set_session(id, Some((rid, w))));
            return Ok(rid);
        }
        self.counters_undo();
        let rid = {
            let st = self.st_mut();
            st.counters.session += 1;
            SessionRid(st.counters.session)
        };
        let (id, w) = (s.id.clone(), s.clone());
        self.log(|st| st.set_session(id, Some((rid, w))));
        Ok(rid)
    }

    fn insert_memories(&mut self, m: &[NewMemory]) -> Result<Vec<MemRid>, StoreError> {
        self.counters_undo();
        let mut out = Vec::with_capacity(m.len());
        for mem in m {
            if self.st().ids.contains_key(&mem.id) {
                return Err(StoreError::new(StoreErrorKind::Conflict, "duplicate memory id"));
            }
            let rid = {
                let st = self.st_mut();
                st.counters.mem += 1;
                MemRid(st.counters.mem)
            };
            let mut row = mem.clone();
            row.rid = rid;
            row.row_version = 1;
            self.log(|st| st.set_mem(rid, Some(row)));
            out.push(rid);
        }
        Ok(out)
    }

    fn update_memories(&mut self, c: &[MemoryChange]) -> Result<u64, StoreError> {
        let mut n = 0;
        for ch in c {
            let mut m = self.st().memories.get(&ch.rid).cloned().ok_or_else(|| not_found("memory"))?;
            if let Some(s) = ch.stage {
                m.stage = s;
            }
            if let Some(t) = ch.tier {
                m.tier = t;
            }
            if let Some((s, reason, at)) = ch.status {
                m.status = s;
                m.retired_reason = reason;
                m.retired_at = at;
            }
            if let Some(v) = ch.valid_to {
                m.valid_to = v;
            }
            if let Some(a) = ch.appraisal {
                m.appraisal = a;
            }
            if let Some(s) = ch.stale {
                m.stale = s;
            }
            if let Some(s) = ch.subject_rid {
                m.subject_rid = s;
            }
            if let Some(o) = ch.object_rid {
                m.object_rid = o;
            }
            m.row_version += 1;
            let rid = ch.rid;
            self.log(|st| st.set_mem(rid, Some(m)));
            n += 1;
        }
        Ok(n)
    }

    fn delete_memories(&mut self, rids: &[MemRid], t: &Tombstone) -> Result<u64, StoreError> {
        let mut n = 0;
        for &rid in rids {
            let Some(m) = self.st().memories.get(&rid).cloned() else { continue };
            self.log(|st| st.set_mem(rid, None));
            self.log(|st| st.set_detail(rid, None));
            self.log(|st| st.set_mentions(rid, None));
            let len = self.st().tombstones.len();
            self.undo.push(Undo::Tombstones(len));
            let tomb = (m.id.hyphenated(), t.clone());
            self.st_mut().tombstones.push(tomb);
            n += 1;
        }
        Ok(n)
    }

    fn put_details(&mut self, d: &[DetailWrite]) -> Result<(), StoreError> {
        for w in d {
            let (rid, text) = (w.memory, w.detail.clone());
            self.log(|st| st.set_detail(rid, Some(text)));
            if let Some(mut m) = self.st().memories.get(&rid).cloned() {
                m.has_detail = true;
                self.log(|st| st.set_mem(rid, Some(m)));
            }
        }
        Ok(())
    }

    fn put_nodes(&mut self, n: &[NewNode]) -> Result<Vec<NodeRid>, StoreError> {
        self.counters_undo();
        let mut out = Vec::new();
        for node in n {
            let existing = self.st().node_keys.get(&node.name_key).cloned().unwrap_or_default();
            if let Some(rid) = existing
                .into_iter()
                .find(|r| self.st().nodes.get(r).is_some_and(|x| x.disambig == node.disambig))
            {
                out.push(rid);
                continue;
            }
            let rid = {
                let st = self.st_mut();
                st.counters.node += 1;
                NodeRid(st.counters.node)
            };
            let mut row = node.clone();
            row.rid = rid;
            self.log(|st| st.set_node(rid, Some(row)));
            out.push(rid);
        }
        Ok(out)
    }

    fn put_mentions(&mut self, m: &[MentionWrite]) -> Result<(), StoreError> {
        for w in m {
            let mut list = self.st().mentions.get(&w.memory).cloned().unwrap_or_default();
            if !list.iter().any(|x| x.node == w.node && x.role == w.role) {
                list.push(w.clone());
            }
            let rid = w.memory;
            self.log(|st| st.set_mentions(rid, Some(list)));
        }
        Ok(())
    }

    fn put_signals(&mut self, s: &[SignalWrite]) -> Result<(), StoreError> {
        let len = self.st().signals.len();
        self.undo.push(Undo::Signals(len));
        self.st_mut().signals.extend_from_slice(s);
        Ok(())
    }

    fn enqueue(&mut self, jobs: &[NewJob]) -> Result<(), StoreError> {
        self.counters_undo();
        for j in jobs {
            let coalesce = self
                .st()
                .jobs
                .values()
                .any(|x| x.state == JobState::Ready && x.kind == j.kind && x.target == j.target);
            if coalesce {
                continue;
            }
            let rid = {
                let st = self.st_mut();
                st.counters.job += 1;
                JobRid(st.counters.job)
            };
            let job = Job {
                rid,
                kind: j.kind,
                target: j.target.clone(),
                priority: j.priority,
                state: JobState::Ready,
                attempts: 0,
                next_attempt_at: j.next_attempt_at,
                lease_token: None,
                lease_owner: None,
                lease_expires_at: None,
                last_error: None,
            };
            self.log(|st| st.set_job(rid, Some(job)));
        }
        Ok(())
    }

    fn claim(&mut self, w: &WorkerId, kinds: &[JobKind], now: Millis, lease: Millis, max: u32) -> Result<Vec<Lease>, StoreError> {
        let mut ready: Vec<Job> = self
            .st()
            .jobs
            .values()
            .filter(|j| kinds.contains(&j.kind) && j.next_attempt_at <= now)
            .filter(|j| j.state == JobState::Ready || (j.state == JobState::Leased && j.lease_expires_at.is_some_and(|t| t <= now)))
            .cloned()
            .collect();
        ready.sort_by(|a, b| b.priority.cmp(&a.priority).then(a.rid.cmp(&b.rid)));
        ready.truncate(max as usize);
        self.counters_undo();
        let mut out = Vec::new();
        for mut j in ready {
            let token = {
                let st = self.st_mut();
                st.counters.lease += 1;
                format!("lease-{:016x}", st.counters.lease.wrapping_mul(0x9e37_79b9_7f4a_7c15))
            };
            j.state = JobState::Leased;
            j.lease_token = Some(token.clone());
            j.lease_owner = Some(w.to_string());
            j.lease_expires_at = Some(now + lease);
            out.push(Lease {
                job: j.rid,
                kind: j.kind,
                target: j.target.clone(),
                token,
                attempts: j.attempts,
            });
            let rid = j.rid;
            self.log(|st| st.set_job(rid, Some(j)));
        }
        Ok(out)
    }

    fn finish(&mut self, job: JobRid, token: &LeaseToken, outcome: &JobOutcome) -> Result<bool, StoreError> {
        let Some(mut j) = self.st().jobs.get(&job).cloned() else {
            return Ok(false);
        };
        if j.state != JobState::Leased || j.lease_token.as_deref() != Some(token.as_str()) {
            return Ok(false);
        }
        match outcome {
            JobOutcome::Done => self.log(|st| st.set_job(job, None)),
            JobOutcome::Failed { error, retry_at } => {
                j.attempts += 1;
                j.last_error = Some(error.chars().take(1024).collect());
                j.lease_token = None;
                j.lease_owner = None;
                j.lease_expires_at = None;
                match retry_at {
                    Some(t) => {
                        j.state = JobState::Ready;
                        j.next_attempt_at = *t;
                    }
                    None => j.state = JobState::Dead,
                }
                self.log(|st| st.set_job(job, Some(j)));
            }
        }
        Ok(true)
    }

    fn append_events(&mut self, e: &[NewEvent]) -> Result<EventSeq, StoreError> {
        self.counters_undo();
        let len = self.st().events.len();
        self.undo.push(Undo::Events(len));
        let st = self.st_mut();
        for ev in e {
            st.counters.event += 1;
            let seq = EventSeq(st.counters.event);
            st.events.push((seq, ev.clone()));
        }
        Ok(EventSeq(st.counters.event))
    }

    fn append_ops(&mut self, e: &OpsEntry) -> Result<Revision, StoreError> {
        self.counters_undo();
        let len = self.st().ops.len();
        self.undo.push(Undo::Ops(len));
        let rev = {
            let st = self.st_mut();
            st.counters.revision += 1;
            Revision(st.counters.revision)
        };
        if let (Some(key), Some(hash), Some(resp)) = (&e.idempotency_key, &e.input_hash, &e.response) {
            let stored = StoredResponse {
                input_hash: hash.clone(),
                response: resp.clone(),
                revision: rev,
                at: e.at,
            };
            let k = (e.caller.clone(), key.clone());
            self.log(|st| st.set_idem(k, Some(stored)));
        }
        let mut entry = e.clone();
        entry.response = None;
        self.st_mut().ops.push((rev, entry));
        Ok(rev)
    }

    fn commit(mut self: Box<Self>) -> Result<Revision, StoreError> {
        self.committed = true;
        Ok(Revision(self.st().counters.revision))
    }
}
