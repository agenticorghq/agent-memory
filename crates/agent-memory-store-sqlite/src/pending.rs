//! The pipeline backlog as a counter (ingestion §3.5): `memories WHERE stage < 4`, kept in memory
//! so the write path does not run the O(backlog) count on every request.
//!
//! - A write transaction records the change in a [`Tally`] (intake `+1`, a memory entering or
//!   leaving `consolidated` `+1` / `-1`, a delete `-1`, a content purge `-count`); savepoints restore
//!   the tally on rollback; it reaches the shared counter only when the `COMMIT` succeeded, before
//!   the writer connection returns to its slot. A rolled back or dropped transaction changes nothing.
//! - The counter is set from the real query when the store opens and by [`Pending::reconcile`]
//!   (the manager calls it every 30 s), which runs on the writer connection so no commit is in
//!   flight beside it.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use agent_memory_core::storage::*;
use rusqlite::{Connection, OptionalExtension};

use crate::rows::err;

/// The consolidated stage; every lower stage is still in flight.
const DONE: i64 = 4;

const COUNT: &str = "SELECT count(*) FROM memories WHERE stage < 4";

/// The shared counter of one store.
#[derive(Debug, Clone, Default)]
pub struct Pending(Arc<AtomicI64>);

impl Pending {
    /// The counter set from the real query on `c`.
    pub fn counted(c: &Connection) -> Result<Self, StoreError> {
        let p = Self::default();
        p.reconcile(c)?;
        Ok(p)
    }

    /// Sets the counter from the real query.
    pub fn reconcile(&self, c: &Connection) -> Result<(), StoreError> {
        let n: i64 = c.query_row(COUNT, [], |r| r.get(0)).map_err(|e| err("pending", e))?;
        self.0.store(n, Ordering::Release);
        Ok(())
    }

    pub fn get(&self) -> u64 {
        self.0.load(Ordering::Acquire).max(0) as u64
    }
}

/// What one write transaction did to the counter, not yet committed.
#[derive(Debug, Default)]
pub struct Tally {
    shared: Pending,
    delta: i64,
    marks: Vec<(u64, i64)>,
}

impl Tally {
    pub fn new(shared: Pending) -> Self {
        Self {
            shared,
            ..Default::default()
        }
    }

    /// A memory enters at `stage` (intake).
    pub fn insert(&mut self, stage: i64) {
        self.delta += i64::from(stage < DONE);
    }

    /// The memory at `rid` is about to move to stage `new`, or to be deleted (`None`). Call it
    /// before the statement: it reads the stage the transaction sees now.
    pub fn change(&mut self, c: &Connection, rid: i64, new: Option<i64>) -> Result<(), StoreError> {
        let old: Option<i64> = c
            .prepare_cached("SELECT stage FROM memories WHERE rid = ?")
            .and_then(|mut st| st.query_row([rid], |r| r.get(0)).optional())
            .map_err(|e| err("pending", e))?;
        if let Some(old) = old {
            self.delta += i64::from(new.is_some_and(|n| n < DONE)) - i64::from(old < DONE);
        }
        Ok(())
    }

    /// Every memory is about to be deleted.
    pub fn purge(&mut self, c: &Connection) -> Result<(), StoreError> {
        let n: i64 = c.query_row(COUNT, [], |r| r.get(0)).map_err(|e| err("pending", e))?;
        self.delta -= n;
        Ok(())
    }

    pub fn savepoint(&mut self, sp: u64) {
        self.marks.push((sp, self.delta));
    }

    pub fn rollback_to(&mut self, sp: u64) {
        if let Some(i) = self.marks.iter().rposition(|m| m.0 == sp) {
            self.delta = self.marks[i].1;
            // The savepoint stays valid for another rollback; the later ones are gone.
            self.marks.truncate(i + 1);
        }
    }

    /// The commit succeeded: the change is visible.
    pub fn apply(&mut self) {
        if self.delta != 0 {
            self.shared.0.fetch_add(self.delta, Ordering::AcqRel);
            self.delta = 0;
        }
    }

    /// The change so far, for the durable commit closure that outlives the transaction.
    pub fn take(&mut self) -> Tally {
        Tally {
            shared: self.shared.clone(),
            delta: std::mem::take(&mut self.delta),
            marks: Vec::new(),
        }
    }
}
