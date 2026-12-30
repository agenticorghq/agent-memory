//! What a memory replaced, read once nothing else answers. "Where was the office before Porto?" has no answer in "The
//! office is in Porto now", and the memory that this one closed is not searched.

use std::time::Instant;

use super::wording::{format_memory, Clock};
use super::{ask, grounds, has_budget, max_wait, HOP_SUPPORT_FLOOR};
use crate::ports::Verifier;
use crate::read::recall::decision::scope::Scoped;
use crate::storage::*;

/// The memory whose earlier state answers the question, with that state behind it: `The office is in Porto now.
/// (before 2031-07-01: The office is in Lisbon.)`. `None` too when there is no time to read them.
pub(super) fn answers<'m>(
    asked: &str,
    clock: Clock,
    scoped: &Scoped<'_>,
    memories: &[&'m Memory],
    verifier: &dyn Verifier,
    budget_ms: u64,
    deadline: Option<Instant>,
) -> Option<&'m Memory> {
    let mut read: Vec<(&Memory, String)> = memories
        .iter()
        .filter_map(|&m| Some((m, format!("{} {}", format_memory(m, clock, scoped), scoped.replaced.get(&m.rid)?))))
        .collect();
    for reader in std::iter::once(verifier).chain(verifier.deeper()) {
        if read.is_empty() || !has_budget(budget_ms, deadline) {
            return None;
        }
        let pairs: Vec<(&str, &str)> = read.iter().map(|(_, text)| (asked, text.as_str())).collect();
        let scores = ask(reader, &pairs, max_wait(deadline)).ok()?;
        let mut answers: Vec<_> = read
            .into_iter()
            .zip(scores)
            .filter(|(_, score)| grounds(score) && score.support >= HOP_SUPPORT_FLOOR)
            .collect();
        answers.sort_by(|a, b| b.1.support.total_cmp(&a.1.support));
        read = answers.into_iter().map(|(m, _)| m).take(2).collect();
    }
    read.first().map(|(m, _)| *m)
}
