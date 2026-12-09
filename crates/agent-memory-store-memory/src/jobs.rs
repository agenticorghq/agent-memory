//! The job queue's claim on the memory backend (kept apart from `txn.rs` for the file ratchet).

use agent_memory_core::storage::*;

use crate::state::{Job, JobState};
use crate::txn::Txn;

impl Txn<'_> {
    pub(crate) fn claim_impl(
        &mut self,
        w: &WorkerId,
        kinds: &[JobKind],
        now: Millis,
        lease: Millis,
        max: u32,
    ) -> Result<Vec<Lease>, StoreError> {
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
            j.payload = None;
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
}
