//! The second reading of the best memories by a deeper model.

use std::time::Duration;

use super::grounds;
use crate::ports::{Verifier, VerifierScores};

/// Memories that the larger model reads again, and the `support` that the first reading must leave them.
const READ_AGAIN: usize = 2;
const READ_AGAIN_FLOOR: f32 = 0.05;

/// Has the deeper model read the best pairs again. Its verdict replaces the first one, and what it didn't read is
/// no answer. It starts with those that were an answer at first; the others only matter when none of them stays one.
/// Without such a model the first verdicts stay.
pub(super) fn read_again(verifier: &dyn Verifier, pairs: &[(&str, &str)], scores: &mut [VerifierScores], max_wait: Duration) {
    let mut best: Vec<usize> = (0..scores.len()).filter(|&i| scores[i].support >= READ_AGAIN_FLOOR).collect();
    best.sort_by(|&a, &b| scores[b].support.total_cmp(&scores[a].support));
    best.truncate(READ_AGAIN);
    let (first, then): (Vec<usize>, Vec<usize>) = best.into_iter().partition(|&i| grounds(&scores[i]));
    for round in [first, then].into_iter().filter(|round| !round.is_empty()) {
        let chosen: Vec<(&str, &str)> = round.iter().map(|&i| pairs[i]).collect();
        let Ok(Some(second)) = verifier.read_again(&chosen, max_wait) else {
            return;
        };
        for score in scores.iter_mut() {
            score.support = 0.0;
        }
        for (i, score) in round.into_iter().zip(second) {
            scores[i] = score;
        }
        if scores.iter().any(grounds) {
            return;
        }
    }
}
