//! The commit split of the write transaction (storage §7.3): design A hands the durable `COMMIT` to
//! the commit pool; design B commits `NORMAL` here and hands the core a WAL-sync ticket; a
//! background batch commits here with `NORMAL` and nothing waits for it.

use agent_memory_core::storage::*;

use crate::rows::{self, err};
use crate::write::SqliteWriteTxn;

impl SqliteWriteTxn {
    /// Everything but the durable part of the commit, on the lane thread.
    pub(crate) fn prepare(mut self: Box<Self>) -> Result<CommitStep, StoreError> {
        if self.background {
            return self.commit().map(CommitStep::Committed);
        }
        let rev = self.reads().revision()?;
        if self.knowledge_clock {
            crate::history::advance(self.reads().0)?;
        }
        if let Some(stage) = self.stage.clone() {
            // Design B: commit here with NORMAL, free the writer, and hand the core a ticket.
            let Some(c) = self.conn.take() else {
                return Err(rows::integrity("transaction"));
            };
            let r = c.execute_batch("COMMIT").map_err(|e| err("commit", e));
            if r.is_err() {
                let _ = c.execute_batch("ROLLBACK");
            } else {
                self.tally.apply();
            }
            self.slot.put(c);
            r?;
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
            let r = c.execute_batch("COMMIT").map_err(|e| err("commit", e));
            if r.is_err() {
                let _ = c.execute_batch("ROLLBACK");
            } else {
                tally.apply();
            }
            slot.put(c);
            r.map(|_| rev)
        })))
    }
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
