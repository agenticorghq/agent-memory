//! Stage appraise (ingestion §6): E1 gathers signals and computes salience, valence, surprise and emotion labels. E0 advances the stage only.

use crate::error::ApiError;
use crate::model::enums::Stage;
use crate::storage::{Lease, Millis, WriteTxn};

use super::jobs;

pub fn run(txn: &mut dyn WriteTxn, lease: &Lease, now: Millis) -> Result<(), ApiError> {
    let Some(m) = jobs::target_memory(txn, lease)? else { return Ok(()) };
    jobs::advance(txn, &m, Stage::Appraised, now)
}
