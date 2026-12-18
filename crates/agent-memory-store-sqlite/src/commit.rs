//! The commit split of the write transaction (storage §7.3): design A hands the durable `COMMIT` to
//! the commit pool; design B commits `NORMAL` here and hands the core a WAL-sync ticket; a
//! background batch commits here with `NORMAL` and nothing waits for it.

use agent_memory_core::storage::*;
use rusqlite::Connection;

use crate::pending::Tally;
use crate::rows::{self, err};
use crate::store::WriterSlot;
use crate::write::SqliteWriteTxn;

impl SqliteWriteTxn {
    fn commit_revision(&self) -> Result<Revision, StoreError> {
        let rev = self.reads().revision()?;
        if self.knowledge_clock {
            crate::history::advance(self.reads().0)?;
        }
        Ok(rev)
    }

    pub(crate) fn commit_now(mut self: Box<Self>) -> Result<Revision, StoreError> {
        let rev = self.commit_revision()?;
        let Some(c) = self.conn.take() else {
            return Err(rows::integrity("transaction"));
        };
        finish(c, &self.slot, &mut self.tally)?;
        Ok(rev)
    }

    /// Everything but the durable part of the commit, on the lane thread.
    pub(crate) fn prepare(mut self: Box<Self>) -> Result<CommitStep, StoreError> {
        if self.background {
            return self.commit_now().map(CommitStep::Committed);
        }
        let rev = self.commit_revision()?;
        if let Some(stage) = self.stage.clone() {
            // Design B: commit here with NORMAL, free the writer, and hand the core a ticket.
            let Some(c) = self.conn.take() else {
                return Err(rows::integrity("transaction"));
            };
            finish(c, &self.slot, &mut self.tally)?;
            let seq = stage.commit_seq();
            return Ok(CommitStep::Synced {
                revision: rev,
                wal: WalTicket { stage, seq },
            });
        }
        let Some(c) = self.conn.take() else {
            return Err(rows::integrity("transaction"));
        };
        let slot = self.slot.clone();
        let mut tally = self.tally.take();
        Ok(CommitStep::Durable(Box::new(move || {
            finish(c, &slot, &mut tally)?;
            Ok(rev)
        })))
    }
}

/// Apply the backlog change only after COMMIT, before another writer can take the connection.
fn finish(c: Connection, slot: &WriterSlot, tally: &mut Tally) -> Result<(), StoreError> {
    let result = c
        .prepare_cached("COMMIT")
        .and_then(|mut s| s.execute([]))
        .map_err(|e| err("commit", e));
    if result.is_err() {
        let _ = c.execute_batch("ROLLBACK");
    } else {
        tally.apply();
    }
    slot.put(c);
    result.map(|_| ())
}

/// Drop = rollback: the writer connection goes back to its slot.
impl Drop for crate::write::SqliteWriteTxn {
    fn drop(&mut self) {
        if let Some(c) = self.conn.take() {
            let _ = c.execute_batch("ROLLBACK");
            self.slot.put(c);
        }
    }
}
