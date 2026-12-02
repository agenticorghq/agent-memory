//! Stage link (ingestion §6): E1 resolves mentions (the `about` names and kind hints in `link_hints`), writes the claim edge, applies cardinality-one supersession or `CONTRADICTS` (storage §3.3, AM-ADR-57), dedupes and links. E0 advances the stage only.

use crate::error::ApiError;
use crate::model::enums::Stage;
use crate::storage::{Lease, Millis, WriteTxn};

use super::jobs;

pub fn run(txn: &mut dyn WriteTxn, lease: &Lease, now: Millis) -> Result<(), ApiError> {
    let Some(m) = jobs::target_memory(txn, lease)? else { return Ok(()) };
    jobs::advance(txn, &m, Stage::Linked, now)
}
