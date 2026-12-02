//! Stage appraise (ingestion §6): signals, salience, emotion and decay arrive with P1b; until then
//! the stage advances only, so the later stages and reads can rely on `stage`.

use crate::error::ApiError;
use crate::model::enums::Stage;
use crate::storage::{Lease, Millis, WriteTxn};

use super::jobs;

pub fn run(txn: &mut dyn WriteTxn, lease: &Lease, now: Millis) -> Result<(), ApiError> {
    let Some(m) = jobs::target_memory(txn, lease)? else { return Ok(()) };
    jobs::advance(txn, &m, Stage::Appraised, now)
}
