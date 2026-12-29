//! The second reading of the best memories by a deeper model.

use std::ops::Range;
use std::time::Instant;

use super::{grounds, has_budget, max_wait};
use crate::ports::{Verifier, VerifierScores};

/// Texts of each kind that the deeper model reads again, and the `support` that the first reading must leave them.
/// The first model gives many a right memory only one percent.
const READ_AGAIN: usize = 4;
const READ_AGAIN_FLOOR: f32 = 0.01;

/// The best of `part` by the first reading.
fn best(scores: &[VerifierScores], part: Range<usize>) -> Vec<usize> {
    let mut best: Vec<usize> = part.filter(|&i| scores[i].support >= READ_AGAIN_FLOOR).collect();
    best.sort_by(|&a, &b| scores[b].support.total_cmp(&scores[a].support));
    best.truncate(READ_AGAIN);
    best
}

/// Has the deeper model read the best pairs again. Its verdict replaces the first one, and what it didn't read is
/// no answer. It reads in rounds, until one leaves an answer: the best of the first `memories` pairs that were an
/// answer at first, then the messages and the pairs of memories that were, then those in doubt. A message that says
/// the same as a memory so never takes the place of another memory that says otherwise.
///
/// Without time for a round (`budget_ms` before the `deadline`), or when the model is busy or fails, the verdicts
/// stay as they are. The name of that goes to `meta.degraded`.
pub(super) fn read_again(
    deeper: &dyn Verifier,
    pairs: &[(&str, &str)],
    memories: usize,
    scores: &mut [VerifierScores],
    budget_ms: u64,
    deadline: Option<Instant>,
) -> Result<(), &'static str> {
    let split = |part| best(scores, part).into_iter().partition::<Vec<_>, _>(|&i| grounds(&scores[i]));
    let (first, mut doubtful) = split(0..memories);
    let (then, others) = split(memories..scores.len());
    doubtful.extend(others);
    for round in [first, then, doubtful].into_iter().filter(|round| !round.is_empty()) {
        if !has_budget(budget_ms, deadline) {
            return Err("second_stage_late");
        }
        let chosen: Vec<(&str, &str)> = round.iter().map(|&i| pairs[i]).collect();
        let second = match deeper.verify_within(&chosen, max_wait(deadline)) {
            Ok(Some(second)) if second.len() == chosen.len() => second,
            Ok(None) => return Err("second_stage_late"),
            Ok(Some(_)) | Err(_) => return Err("second_stage_unavailable"),
        };
        for score in scores.iter_mut() {
            score.support = 0.0;
        }
        for (i, score) in round.into_iter().zip(second) {
            scores[i] = score;
        }
        if scores.iter().any(grounds) {
            break;
        }
    }
    Ok(())
}
