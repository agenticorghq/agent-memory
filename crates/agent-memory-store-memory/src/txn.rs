//! Read snapshots and write transactions over a [`State`].

use std::sync::{Arc, RwLockWriteGuard};

use agent_memory_core::storage::*;

use crate::state::{Job, JobState, State, Undo, VectorEntry};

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

    pub(crate) fn st(&self) -> &State {
        &self.guard
    }

    /// Mutable state; clones it only when a reader still holds the previous snapshot.
    pub(crate) fn st_mut(&mut self) -> &mut State {
        let st = Arc::make_mut(&mut self.guard);
        // Any change invalidates the lexical index of this state version.
        st.lex = std::sync::OnceLock::new();
        st
    }

    pub(crate) fn push_undo(&mut self, u: Undo) {
        self.undo.push(u);
    }

    pub(crate) fn log(&mut self, f: impl FnOnce(&mut State) -> Undo) {
        let u = f(self.st_mut());
        self.undo.push(u);
    }

    pub(crate) fn counters_undo(&mut self) {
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

impl Snapshot {
    pub(crate) fn st(&self) -> &State {
        &self.state
    }
}

crate::read::read_impl!(Snapshot);
crate::read::read_impl!(Txn<'_>);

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
        let old = self.st().sessions.get(&s.id).cloned();
        let s = &crate::threads::merged(self.st(), s, old.as_ref().map(|o| &o.1));
        if let Some((rid, _)) = old {
            let (id, w) = (s.id.clone(), s.clone());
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
        for NewMemory { memory: mem, link_hints } in m {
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
            if !link_hints.is_empty() {
                let h = link_hints.clone();
                self.log(|st| st.set_hints(rid, Some(h)));
            }
            out.push(rid);
        }
        Ok(out)
    }

    fn clear_link_hints(&mut self, rids: &[MemRid]) -> Result<(), StoreError> {
        for &rid in rids {
            if self.st().link_hints.contains_key(&rid) {
                self.log(|st| st.set_hints(rid, None));
            }
        }
        Ok(())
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
            if let Some(claim) = &ch.claim {
                // The triple is reported from the claim edge once there is one (as SQLite does).
                match claim {
                    Some(c) => {
                        let name = |r: NodeRid| self.st().nodes.get(&r).map(|n| n.name.clone());
                        let (s, o) = (name(c.subject), name(c.object));
                        let (Some(s), Some(o)) = (s, o) else {
                            return Err(not_found("claim node"));
                        };
                        m.subject_rid = Some(c.subject);
                        m.object_rid = Some(c.object);
                        m.triple = Some(RawTriple {
                            subject: s,
                            predicate: c.predicate.clone(),
                            object: o,
                        });
                    }
                    None => {
                        m.subject_rid = None;
                        m.object_rid = None;
                    }
                }
            }
            if let Some(n) = ch.support_add {
                let total = crate::activation::support_counts(self.st(), &[ch.rid])[0].1 + n;
                self.log(|st| st.set_kv(crate::activation::sup_key(ch.rid), Some(total.to_string())));
            }
            if let Some(s) = ch.supersedes {
                m.supersedes = s;
            }
            if let Some(e) = ch.epoch {
                m.epoch = e;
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
            self.log(|st| st.set_hints(rid, None));
            // P1b: the memory's activation, support, archive state and exposures go with it.
            let gone = crate::activation::keys_of(self.st(), rid);
            for k in gone {
                self.log(|st| st.set_kv(k, None));
            }
            let links: Vec<_> = self.st().links.keys().filter(|k| k.0 == rid || k.2 == rid).copied().collect();
            for k in links {
                self.log(|st| st.set_link(k, None));
            }
            for target in [SpanTarget::Gist, SpanTarget::Detail] {
                self.log(|st| st.set_spans((target, rid.0), None));
            }
            // supersedes_rid ON DELETE SET NULL (storage §7.4).
            let pointing: Vec<Memory> = self.st().memories.values().filter(|x| x.supersedes == Some(rid)).cloned().collect();
            for mut x in pointing {
                x.supersedes = None;
                let r = x.rid;
                self.log(|st| st.set_mem(r, Some(x)));
            }
            let vecs: Vec<VecRid> = self.st().vectors.iter().filter(|(_, v)| v.memory == rid).map(|(r, _)| *r).collect();
            for v in vecs {
                self.log(|st| st.set_vector(v, None));
            }
            // As the foreign keys do in SQLite: the memory leaves its episodes' message ties and
            // the evidence tables with it.
            let tied: Vec<EpisodeRid> = self
                .st()
                .episodes
                .iter()
                .filter(|(_, (_, msgs))| msgs.iter().any(|m| m.memories.contains(&rid)))
                .map(|(r, _)| *r)
                .collect();
            for er in tied {
                if let Some(mut v) = self.st().episodes.get(&er).cloned() {
                    for msg in &mut v.1 {
                        msg.memories.retain(|x| *x != rid);
                    }
                    self.log(|st| st.set_episode(er, Some(v)));
                }
            }
            if self.st().evidence.iter().any(|e| e.memory == rid) {
                let before = self.st().evidence.clone();
                self.undo.push(Undo::EvidenceAll(before));
                self.st_mut().evidence.retain(|e| e.memory != rid);
            }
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
                // C6b: a merged node's name lands on its survivor.
                out.push(self.st().canon(rid));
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

    fn set_node_kind(&mut self, node: NodeRid, kind: &str, at: Millis) -> Result<(), StoreError> {
        let mut n = self.st().nodes.get(&node).cloned().ok_or_else(|| not_found("node"))?;
        n.kind = kind.to_string();
        n.updated_at = at;
        self.log(|st| st.set_node(node, Some(n)));
        Ok(())
    }

    fn put_links(&mut self, l: &[LinkWrite]) -> Result<(), StoreError> {
        for link in l {
            if !self.st().memories.contains_key(&link.from) || !self.st().memories.contains_key(&link.to) {
                return Err(not_found("linked memory"));
            }
            let key = (link.from, link.kind, link.to);
            let v = link.clone();
            self.log(|st| st.set_link(key, Some(v)));
        }
        Ok(())
    }

    fn put_spans(&mut self, s: &[SpanWrite]) -> Result<(), StoreError> {
        for w in s {
            let key = (w.target, w.target_rid);
            let mut v = w.spans.clone();
            v.sort_by_key(|x| (x.0, x.1));
            v.dedup_by_key(|x| (x.0, x.1));
            self.log(|st| st.set_spans(key, if v.is_empty() { None } else { Some(v) }));
        }
        Ok(())
    }

    fn put_space(&mut self, s: &EmbeddingSpace) -> Result<SpaceId, StoreError> {
        if let Some(e) = self.st().spaces.iter().find(|x| x.name == s.name) {
            return Ok(e.id);
        }
        self.counters_undo();
        let len = self.st().spaces.len();
        self.undo.push(Undo::Spaces(len));
        let st = self.st_mut();
        st.counters.space += 1;
        let mut row = s.clone();
        row.id = st.counters.space;
        st.spaces.push(row);
        Ok(st.counters.space)
    }

    fn put_vectors(&mut self, space: SpaceId, rows: &[VectorWrite]) -> Result<Vec<VecRid>, StoreError> {
        if !self.st().spaces.iter().any(|s| s.id == space) {
            return Err(not_found("embedding space"));
        }
        self.counters_undo();
        let mut out = Vec::new();
        for r in rows {
            if !self.st().memories.contains_key(&r.memory) {
                return Err(not_found("memory"));
            }
            if let Some(old) = self.st().vector_of.get(&(space, r.memory)).copied() {
                self.log(|st| st.set_vector(old, None));
            }
            let rid = {
                let st = self.st_mut();
                st.counters.vector += 1;
                VecRid(st.counters.vector)
            };
            let entry = VectorEntry {
                space,
                memory: r.memory,
                vec: r.vec.clone(),
                code: r.code.clone(),
            };
            self.log(|st| st.set_vector(rid, Some(entry)));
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
                payload: None,
            };
            self.log(|st| st.set_job(rid, Some(job)));
        }
        Ok(())
    }

    fn claim(&mut self, w: &WorkerId, kinds: &[JobKind], now: Millis, lease: Millis, max: u32) -> Result<Vec<Lease>, StoreError> {
        self.claim_impl(w, kinds, now, lease, max)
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
                j.payload = None;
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

    fn set_job_payload(&mut self, job: JobRid, token: &LeaseToken, payload: &str) -> Result<bool, StoreError> {
        let Some(mut j) = self.st().jobs.get(&job).cloned() else {
            return Ok(false);
        };
        if j.state != JobState::Leased || j.lease_token.as_deref() != Some(token.as_str()) {
            return Ok(false);
        }
        j.payload = Some(payload.to_string());
        self.log(|st| st.set_job(job, Some(j)));
        Ok(true)
    }

    fn renew_lease(&mut self, job: JobRid, token: &LeaseToken, now: Millis, lease: Millis) -> Result<Option<Millis>, StoreError> {
        let Some(mut j) = self.st().jobs.get(&job).cloned() else {
            return Ok(None);
        };
        if j.state != JobState::Leased || j.lease_token.as_deref() != Some(token.as_str()) {
            return Ok(None);
        }
        j.lease_expires_at = Some(now + lease);
        self.log(|st| st.set_job(job, Some(j)));
        Ok(Some(now + lease))
    }

    fn put_episode(&mut self, e: &NewEpisode) -> Result<EpisodeRid, StoreError> {
        self.counters_undo();
        let rid = {
            let st = self.st_mut();
            st.counters.episode += 1;
            EpisodeRid(st.counters.episode)
        };
        let mut ep = e.episode.clone();
        ep.rid = rid;
        let value = (ep, e.messages.clone());
        self.log(|st| st.set_episode(rid, Some(value)));
        Ok(rid)
    }

    fn set_episode_state(&mut self, rid: EpisodeRid, state: EpisodeState, extracted_at: Option<Millis>) -> Result<(), StoreError> {
        let Some(mut v) = self.st().episodes.get(&rid).cloned() else {
            return Err(not_found("episode"));
        };
        v.0.state = state;
        if extracted_at.is_some() {
            v.0.extracted_at = extracted_at;
        }
        self.log(|st| st.set_episode(rid, Some(v)));
        Ok(())
    }

    fn put_evidence(&mut self, memory: MemRid, episode: EpisodeRid, seqs: &[u32]) -> Result<(), StoreError> {
        let len = self.st().evidence.len();
        self.undo.push(Undo::Evidence(len));
        let st = self.st_mut();
        for &seq in seqs {
            let e = Evidence { memory, episode, seq };
            if !st.evidence.contains(&e) {
                st.evidence.push(e);
            }
        }
        Ok(())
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

    // P1b-B5
    fn put_aliases(&mut self, a: &[AliasWrite]) -> Result<(), StoreError> {
        self.put_aliases_impl(a)
    }

    fn put_identities(&mut self, i: &[IdentityLink]) -> Result<(), StoreError> {
        self.put_identities_impl(i)
    }

    fn set_node_name(&mut self, node: NodeRid, name: &str, name_key: &str, at: Millis) -> Result<(), StoreError> {
        self.set_node_name_impl(node, name, name_key, at)
    }
    // P1b-B5 end

    // P1b-B6
    fn put_core(&mut self, c: &NewCore) -> Result<CoreRid, StoreError> {
        self.put_core_impl(c)
    }

    fn update_cores(&mut self, c: &[CoreChange]) -> Result<(), StoreError> {
        self.update_cores_impl(c)
    }

    fn log_identity(&mut self, row: &NewIdentityLog, lineage: &[LineageRow]) -> Result<u64, StoreError> {
        self.log_identity_impl(row, lineage)
    }

    fn put_entity_stats(&mut self, s: &[EntityStatsDelta]) -> Result<(), StoreError> {
        self.put_entity_stats_impl(s)
    }
    // P1b-B6 end

    // P1b-B7
    fn rewrite_texts(&mut self, t: &[TextRewrite]) -> Result<u64, StoreError> {
        self.rewrite_texts_impl(t)
    }

    fn repoint_node(&mut self, from: NodeRid, into: NodeRid, limit: u32) -> Result<RepointReport, StoreError> {
        self.repoint_node_impl(from, into, limit)
    }

    fn erase_node(&mut self, node: NodeRid, t: &Tombstone) -> Result<(), StoreError> {
        self.erase_node_impl(node, t)
    }

    fn log_forget(&mut self, e: &ForgetLogEntry) -> Result<u64, StoreError> {
        self.log_forget_impl(e)
    }
    // P1b-B7 end

    fn put_note_delta(&mut self, d: &NoteDelta) -> Result<(), StoreError> {
        self.put_note_delta_impl(d)
    }

    fn commit_notes(
        &mut self,
        scope: NoteScope,
        session: SessionRid,
        now: Millis,
        by: &str,
        max_tokens: u32,
    ) -> Result<NoteCommitReport, StoreError> {
        self.commit_notes_impl(scope, session, now, by, max_tokens)
    }

    fn put_watchpoint(&mut self, w: &NewWatchpoint) -> Result<WatchRid, StoreError> {
        self.put_watchpoint_impl(w)
    }

    fn finish_watchpoint(&mut self, w: WatchRid, now: Millis) -> Result<bool, StoreError> {
        self.finish_watchpoint_impl(w, now)
    }

    fn rebuild_derived(&mut self) -> Result<RebuildReport, StoreError> {
        self.rebuild_derived_impl()
    }

    fn purge_expired(&mut self, p: &PurgePolicy) -> Result<PurgeReport, StoreError> {
        self.purge_expired_impl(p)
    }

    fn clear_idempotency(&mut self, caller: &CredentialId, key: &str) -> Result<(), StoreError> {
        let k = (caller.clone(), key.to_string());
        self.log(|st| st.set_idem(k, None));
        Ok(())
    }

    fn requeue_dead(&mut self, now: Millis) -> Result<u64, StoreError> {
        self.requeue_dead_impl(now)
    }

    fn purge_all_content(&mut self, now: Millis, reason: &str) -> Result<u64, StoreError> {
        self.purge_all_content_impl(now, reason)
    }

    fn release_leases(&mut self, worker: &WorkerId) -> Result<u64, StoreError> {
        self.release_leases_impl(worker)
    }

    // P1a-A11: import
    fn put_tombstone(&mut self, t: &TombstoneRec) -> Result<(), StoreError> {
        let kind =
            TombstoneRec::static_kind(&t.kind).ok_or_else(|| StoreError::new(StoreErrorKind::Integrity, "unknown tombstone kind"))?;
        let len = self.st().tombstones.len();
        self.push_undo(Undo::Tombstones(len));
        self.st_mut().tombstones.push((
            t.id.clone(),
            Tombstone {
                kind,
                deleted_at: t.deleted_at,
                reason: t.reason.clone(),
            },
        ));
        Ok(())
    }

    fn import(&mut self, r: &ExportRecord, policy: ConflictPolicy) -> Result<ImportEffect, StoreError> {
        agent_memory_core::write::import::apply(self, r, policy)
    }
    // P1a-A11 end
    // P1b-B2
    fn put_self_report_stats(&mut self, model: &str, dimension: &str, s: &SelfReportStat) -> Result<(), StoreError> {
        let (k, v) = crate::appraisal::stat_entry(model, dimension, s);
        self.log(|st| st.set_kv(k, Some(v)));
        Ok(())
    }

    fn merge_node(&mut self, from: NodeRid, into: NodeRid, _now: Millis) -> Result<Vec<NodeRid>, StoreError> {
        if !self.st().nodes.contains_key(&from) || self.st().merged(from).is_some() {
            return Err(not_found("unmerged node"));
        }
        let moved: Vec<NodeRid> = self.st().group(from).into_iter().skip(1).collect();
        for m in &moved {
            let (k, v) = (format!("node_merged:{}", m.0), into.0.to_string());
            self.log(|st| st.set_kv(k, Some(v)));
        }
        let (k, v) = (format!("node_merged:{}", from.0), into.0.to_string());
        self.log(|st| st.set_kv(k, Some(v)));
        Ok(moved)
    }

    fn unmerge_node(&mut self, from: NodeRid, moved: &[NodeRid], _now: Millis) -> Result<(), StoreError> {
        if self.st().merged(from).is_none() {
            return Err(not_found("merged node"));
        }
        let k = format!("node_merged:{}", from.0);
        self.log(|st| st.set_kv(k, None));
        for m in moved {
            let (k, v) = (format!("node_merged:{}", m.0), from.0.to_string());
            self.log(|st| st.set_kv(k, Some(v)));
        }
        Ok(())
    }

    fn set_meta_value(&mut self, key: &str, value: &str) -> Result<(), StoreError> {
        self.log(|st| st.set_kv(format!("meta:{key}"), Some(value.to_string())));
        Ok(())
    }
    // P1b-B2 end
    // P1b-B3
    fn put_activation(&mut self, rid: MemRid, a: &agent_memory_core::model::activation::Activation) -> Result<(), StoreError> {
        if !self.st().memories.contains_key(&rid) {
            return Err(not_found("memory"));
        }
        self.log(|st| st.set_kv(crate::activation::act_key(rid), Some(crate::activation::encode(a))));
        Ok(())
    }

    fn log_exposures(&mut self, scope: &ExposureScope, rows: &[(MemRid, u32)], now: Millis) -> Result<(), StoreError> {
        self.log_exposures_impl(scope, rows, now)
    }

    fn set_archive(&mut self, rid: MemRid, archive_at: Option<Millis>, archived: bool) -> Result<(), StoreError> {
        if !self.st().details.contains_key(&rid) {
            return Ok(());
        }
        let at = archive_at.map_or("-".to_string(), |t| t.to_string());
        self.log(|st| st.set_kv(crate::activation::arc_key(rid), Some(format!("{at} {}", u8::from(archived)))));
        Ok(())
    }
    // P1b-B3 end
    // P1b-B11
    fn set_message_authors(&mut self, episode: EpisodeRid, authors: &[(u32, NodeRid)]) -> Result<(), StoreError> {
        if !self.st().episodes.contains_key(&episode) {
            return Err(not_found("episode"));
        }
        for (seq, node) in authors {
            self.log(|st| st.set_kv(crate::episode_search::author_key(episode, *seq), Some(node.0.to_string())));
        }
        Ok(())
    }
    // P1b-B11 end
    // F1
    fn put_feedback_marks(&mut self, m: &[FeedbackMark]) -> Result<(), StoreError> {
        self.put_feedback_marks_impl(m)
    }
    fn clear_feedback_marks(&mut self, rids: &[MemRid]) -> Result<u64, StoreError> {
        self.clear_feedback_marks_impl(rids)
    }
    fn drop_feedback_terms(&mut self, terms: &[u64]) -> Result<u64, StoreError> {
        self.drop_feedback_terms_impl(terms)
    }
    fn put_source(&mut self, s: &Source) -> Result<SourceRid, StoreError> {
        self.put_source_impl(s)
    }
    fn put_source_chunks(&mut self, source: SourceRid, chunks: &[SourceChunk]) -> Result<(), StoreError> {
        self.put_source_chunks_impl(source, chunks)
    }
    fn put_utility(&mut self, rid: MemRid, u: &Utility) -> Result<(), StoreError> {
        self.put_utility_impl(rid, u)
    }
    fn put_lineage(&mut self, change: u64, lineage: &[LineageRow]) -> Result<(), StoreError> {
        self.put_lineage_impl(change, lineage)
    }

    fn commit(mut self: Box<Self>) -> Result<Revision, StoreError> {
        self.committed = true;
        Ok(Revision(self.st().counters.revision))
    }

    fn prepare_commit(self: Box<Self>) -> Result<CommitStep, StoreError> {
        // Not durable: the commit is the step.
        self.commit().map(CommitStep::Committed)
    }
}
