//! An export made before person erasure must not reintroduce an earlier identity.
//! Verify the target's opaque receipts before committing the first batch. Fence the
//! remaining batches against a new request, including after a checkpoint restart.

use std::collections::BTreeMap;

use agent_memory_core::model::export::ExportRecord;
use agent_memory_core::ports::Uuid;
use agent_memory_core::storage::{ForgetState, NodeRid, ReadTxn};
use agent_memory_core::ApiError;

#[derive(Default)]
pub(super) struct Ledger {
    receipts: BTreeMap<u64, Uuid>,
}

fn conflict() -> ApiError {
    ApiError::conflict("the import cannot preserve this agent's person erasures")
        .hint("finish any pending erasure and export a fresh, scrubbed copy with its forget log")
}

impl Ledger {
    pub(super) fn observe(&mut self, record: &ExportRecord) -> Result<(), ApiError> {
        if let ExportRecord::ForgetLog(row) = record {
            // In-progress checkpoints contain local row IDs. They cannot be resumed
            // safely in a different store.
            if row.state != ForgetState::Completed || row.checkpoint.is_some() {
                return Err(conflict());
            }
            let placeholder = row.placeholder.ok_or_else(conflict)?;
            if self.receipts.insert(row.seq, placeholder).is_some() {
                return Err(conflict());
            }
        }
        Ok(())
    }

    pub(super) fn check(&self, txn: &dyn ReadTxn) -> Result<Option<String>, ApiError> {
        let epoch = txn.meta_value("privacy_epoch")?;
        for log in txn.forget_logs()? {
            if log.state != ForgetState::Completed {
                return Err(conflict());
            }
            let placeholder = NodeRid(log.placeholder.ok_or_else(conflict)?);
            let actual = txn.nodes(&[placeholder])?.pop().ok_or_else(conflict)?;
            if self.receipts.get(&log.seq) != Some(&actual.id) {
                return Err(conflict());
            }
        }
        Ok(epoch)
    }
}

pub(super) fn check_batch(txn: &dyn ReadTxn, expected: Option<&str>) -> Result<(), ApiError> {
    if txn.meta_value("privacy_epoch")?.as_deref() != expected {
        return Err(conflict());
    }
    Ok(())
}
