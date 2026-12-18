//! Stage consolidate (ingestion §6): the memory's activation starts with its creation event, its
//! tier is settled (`hot` for a new memory) and the next tier check solved, the detail's archive
//! time is set by salience (model §4.6), and the memory reaches `consolidated`. The decay sweep
//! (`pipeline/decay.rs`) moves tiers later; extraction of long details arrives with P2.

use crate::error::ApiError;
use crate::model::activation::{Activation, Use};
use crate::model::enums::Stage;
use crate::storage::{Lease, Memory, Millis, WriteTxn};

use super::{decay, jobs};

/// Gives a memory its first activation (the creation event at `recorded_at`), tier, next check and
/// archive time. Returns whether anything was written (a memory with events is left alone).
pub fn init_activation(txn: &mut dyn WriteTxn, m: &Memory, now: Millis) -> Result<bool, ApiError> {
    let have = txn.activations(&[m.rid])?;
    if have.first().is_some_and(|a| !a.1.events.is_empty()) {
        return Ok(false);
    }
    let mut act = Activation::default();
    act.record(m.recorded_at, Use::Creation);
    let protection = decay::protections(txn, std::slice::from_ref(m), now)?
        .get(&m.rid)
        .copied()
        .unwrap_or_default();
    decay::settle(txn, m, act, protection != decay::Protection::None, now)?;
    if m.has_detail {
        let at = decay::archive_check_at(m, protection, now);
        txn.set_archive(m.rid, at, false)?;
    }
    Ok(true)
}

pub fn run(txn: &mut dyn WriteTxn, lease: &Lease, now: Millis) -> Result<(), ApiError> {
    let Some(m) = jobs::target_memory(txn, lease)? else { return Ok(()) };
    if m.stage >= Stage::Consolidated {
        return Ok(());
    }
    init_activation(txn, &m, now)?;
    jobs::advance(txn, &m, Stage::Consolidated, now)
}
