//! Stage consolidate (ingestion §6): the memory enters tier `hot` and reaches `consolidated`. The
//! decay sweep that moves tiers, activation, detail archiving and extraction of long details
//! arrive with P1b and P2.

use crate::error::ApiError;
use crate::model::enums::{Stage, Tier};
use crate::storage::{Lease, MemoryChange, Millis, WriteTxn};

use super::jobs;

pub fn run(txn: &mut dyn WriteTxn, lease: &Lease, now: Millis) -> Result<(), ApiError> {
    let Some(m) = jobs::target_memory(txn, lease)? else { return Ok(()) };
    if m.stage >= Stage::Consolidated {
        return Ok(());
    }
    if m.tier != Tier::Hot {
        txn.update_memories(&[MemoryChange {
            rid: m.rid,
            tier: Some(Tier::Hot),
            ..Default::default()
        }])?;
    }
    jobs::advance(txn, &m, Stage::Consolidated, now)
}
