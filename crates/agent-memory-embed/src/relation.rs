//! A linear read-out of what a verifier holds about two memories: do they answer the same question,
//! and if so, does the later one say the same, say that it changed, or disagree?
//!
//! The verifier's own five scores do not tell: they were trained mostly on questions with passages, and
//! call many unrelated facts about one person a replacement. Its inner states do. The read-out was
//! fitted on labelled statements (`tools/train-slots`), so there are no word lists or cutoffs here.
//! It only fits the weights whose states it was fitted on, so it carries their hash.

use agent_memory_core::ports::Relation;

use crate::manifest::{
    Manifest, VERIFIER_TINY_V3, VERIFIER_V3, VERIFIER_V4, VERIFIER_V4_1_MULTILINGUAL, VERIFIER_V4_2, VERIFIER_V4_3,
    VERIFIER_V4_4_MULTILINGUAL, VERIFIER_V4_5_MULTILINGUAL, VERIFIER_V4_MULTILINGUAL, VERIFIER_V5, WEIGHTS,
};

/// How many states [`crate::verifier`] gives for one text pair.
pub(crate) const STATES: usize = 3;

/// `[unrelated, same, replaces, conflicts]`, each with a weight for every value of the states of
/// `(later, earlier)` and then `(earlier, later)`, and a bias, as little-endian f32.
const FITTED: [(&Manifest, &[u8]); 10] = [
    (&VERIFIER_V5, include_bytes!("relation_verifier_v5.bin")),
    (
        &VERIFIER_V4_5_MULTILINGUAL,
        include_bytes!("relation_verifier_v4_5_multilingual.bin"),
    ),
    (
        &VERIFIER_V4_4_MULTILINGUAL,
        include_bytes!("relation_verifier_v4_4_multilingual.bin"),
    ),
    (&VERIFIER_V4_3, include_bytes!("relation_verifier_v4_3.bin")),
    (&VERIFIER_V4_2, include_bytes!("relation_verifier_v4_2.bin")),
    (
        &VERIFIER_V4_1_MULTILINGUAL,
        include_bytes!("relation_verifier_v4_1_multilingual.bin"),
    ),
    (&VERIFIER_V4_MULTILINGUAL, include_bytes!("relation_verifier_v4_multilingual.bin")),
    (&VERIFIER_V4, include_bytes!("relation_verifier_v4.bin")),
    (&VERIFIER_V3, include_bytes!("relation_verifier_v3.bin")),
    (&VERIFIER_TINY_V3, include_bytes!("relation_verifier_tiny_v3.bin")),
];

pub(crate) struct RelationReadOut {
    /// Values in the states of one memory pair, read both ways round.
    width: usize,
    weights: Vec<f32>,
}

impl RelationReadOut {
    /// The read-out for the verifier with this hash and hidden width, if there is one.
    pub(crate) fn of(weights: &blake3::Hash, hidden: usize) -> Option<Self> {
        let hash = weights.to_hex();
        let pinned = |m: &Manifest| m.files.iter().any(|f| f.name == WEIGHTS && f.blake3 == hash.as_str());
        let (_, bytes) = FITTED.iter().find(|(m, _)| pinned(m))?;
        let width = 2 * STATES * hidden;
        let weights: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        (weights.len() == 4 * (width + 1)).then_some(Self { width, weights })
    }

    /// One relation per memory pair. `states` holds each pair both ways round.
    pub(crate) fn read(&self, states: &[f32]) -> Vec<Relation> {
        states.chunks_exact(self.width).map(|s| self.one(s)).collect()
    }

    fn one(&self, states: &[f32]) -> Relation {
        let scores: Vec<f32> = self
            .weights
            .chunks_exact(self.width + 1)
            .map(|w| w.iter().zip(states).map(|(w, s)| w * s).sum::<f32>() + w[self.width])
            .collect();
        let max = scores.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let odds: Vec<f32> = scores.iter().map(|s| (s - max).exp()).collect();
        let all: f32 = odds.iter().sum();
        Relation {
            same: odds[1] / all,
            replaces: odds[2] / all,
            conflicts: odds[3] / all,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_fitted_verifier_has_a_read_out_of_its_width() {
        for (m, _) in FITTED {
            let hidden = if m.model == VERIFIER_TINY_V3.model { 128 } else { 384 };
            let pinned = m.files.iter().find(|f| f.name == WEIGHTS).unwrap();
            let hash = blake3::Hash::from_hex(pinned.blake3).unwrap();
            let read_out = RelationReadOut::of(&hash, hidden).unwrap_or_else(|| panic!("{}", m.model));
            let odds = read_out.read(&vec![0.0; 2 * read_out.width]);
            assert_eq!(odds.len(), 2);
            assert!(odds.iter().all(|r| (0.0..=1.0).contains(&r.related())), "{odds:?}");
        }
        assert!(RelationReadOut::of(&blake3::hash(b"other weights"), 384).is_none());
    }
}
