//! REMINDERS (recall §14): the watchpoints a call fires, as rendered lines. `context`, `recall`
//! and `about` ask with what they touched or spotted; firing does not complete a watchpoint
//! (`watch done` does).

use crate::model::notes::{fired, Touch};
use crate::read::privacy::Privacy;
use crate::sanitize::for_render;
use crate::storage::*;

/// At most this many reminders are shown (recall §10 step 2).
pub const MAX_REMINDERS: usize = 5;

/// The lines `- <text> (w-…)` of the active watchpoints that match, oldest first.
pub fn lines(txn: &dyn ReadTxn, entities: &[NodeRid], files: &[String], tools: &[String]) -> Result<Vec<String>, StoreError> {
    scoped_lines(txn, entities, files, tools, &Privacy::default())
}

pub fn scoped_lines(
    txn: &dyn ReadTxn,
    entities: &[NodeRid],
    files: &[String],
    tools: &[String],
    privacy: &Privacy,
) -> Result<Vec<String>, StoreError> {
    let mut all = txn.watchpoints(true)?;
    all.retain(|w| !w.on_entity.is_some_and(|n| privacy.hides_node(n)) && !privacy.hides_text(&w.text));
    if all.is_empty() {
        return Ok(vec![]);
    }
    let touch = Touch { entities, files, tools };
    Ok(fired(&all, &touch, MAX_REMINDERS)
        .into_iter()
        .map(|w| format!("- {} ({})", for_render(&w.text), w.r#ref))
        .collect())
}
