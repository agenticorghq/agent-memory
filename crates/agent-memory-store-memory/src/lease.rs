//! Lease release (P1a A2, ingestion §5): jobs a stopped worker held go back to ready.

use agent_memory_core::storage::*;

use crate::state::JobState;
use crate::txn::Txn;

impl Txn<'_> {
    /// Returns every job leased by `worker` to the ready state; one with a ready twin behind it
    /// is dropped.
    pub(crate) fn release_leases_impl(&mut self, worker: &str) -> Result<u64, StoreError> {
        let held: Vec<_> = self
            .st()
            .jobs
            .values()
            .filter(|j| j.state == JobState::Leased && j.lease_owner.as_deref() == Some(worker))
            .cloned()
            .collect();
        let mut n = 0;
        for mut j in held {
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
                j.lease_token = None;
                j.lease_owner = None;
                j.lease_expires_at = None;
                j.payload = None;
                self.log(|st| st.set_job(rid, Some(j)));
            }
            n += 1;
        }
        Ok(n)
    }
}
