//! Do two memories answer the same question, and if so, does the later one say the same, say that it
//! changed, or disagree?
//!
//! The verifier's own five scores do not tell: they were trained on questions with memories, and call many
//! unrelated facts about one person a replacement. So its weights get a small [`Addition`] for this one
//! task, trained on labelled statements (`tools/train-slots`), and what comes out of the last layers is
//! weighed in one step. There are no word lists or cutoffs here, only what [`reordered`] says no model of this size can tell. Recall uses the verifier as it is.
//! An addition only fits the weights that it was trained on, so it carries their hash.

use agent_memory_core::ports::{EmbedError, Relation};

use crate::manifest::{Manifest, VERIFIER_V5, VERIFIER_V5_MULTILINGUAL, WEIGHTS};
use crate::word_emb::err;

/// How many states [`crate::verifier`] gives for one text pair.
pub(crate) const STATES: usize = 3;
/// The thin side of the matrices of an [`Addition`].
const RANK: usize = 16;

/// Little-endian BF16. First what is added to the vector of every token that both texts have. Then for every matrix of
/// every layer, in the order in which the layers read them, `[inputs, RANK]` and `[RANK, outputs]`. Last
/// `[unrelated, same, replaces, conflicts]`, each with a weight for every value of the states of `(later, earlier)`, and a bias.
const TRAINED: [(&Manifest, &[u8]); 2] = [
    (&VERIFIER_V5_MULTILINGUAL, include_bytes!("relation_verifier_v5_multilingual.bin")),
    (&VERIFIER_V5, include_bytes!("relation_verifier_v5.bin")),
];

/// The values that are still to be used.
pub(crate) struct Addition(&'static [u8]);

impl Addition {
    /// The one for the verifier with this hash, if there is one.
    pub(crate) fn of(weights: &blake3::Hash) -> Option<Self> {
        let hash = weights.to_hex();
        let pinned = |m: &Manifest| m.files.iter().any(|f| f.name == WEIGHTS && f.blake3 == hash.as_str());
        TRAINED.iter().find(|(m, _)| pinned(m)).map(|&(_, bytes)| Self(bytes))
    }

    fn next(&mut self, values: usize) -> Result<Vec<f32>, EmbedError> {
        let (own, rest) = self
            .0
            .split_at_checked(2 * values)
            .ok_or_else(|| err("relation", "too few values"))?;
        self.0 = rest;
        let value = |b: &[u8; 2]| f32::from_bits(u32::from(u16::from_le_bytes(*b)) << 16);
        Ok(own.as_chunks::<2>().0.iter().map(value).collect())
    }

    /// What tells the verifier which words both texts have. Without it two names of the same kind look much
    /// alike to it.
    pub(crate) fn shared(&mut self, hidden: usize) -> Result<Vec<f32>, EmbedError> {
        self.next(hidden)
    }

    /// Adds the product of the next two thin matrices to `weight`, which has a row of `inputs` per output.
    pub(crate) fn add_to(&mut self, weight: &mut [f32], inputs: usize) -> Result<(), EmbedError> {
        let outputs = weight.len() / inputs;
        let (a, b) = (self.next(inputs * RANK)?, self.next(RANK * outputs)?);
        for (o, row) in weight.chunks_exact_mut(inputs).enumerate() {
            for (w, a) in row.iter_mut().zip(a.as_chunks::<RANK>().0) {
                *w += a.iter().zip(b[o..].iter().step_by(outputs)).map(|(a, b)| a * b).sum::<f32>();
            }
        }
        Ok(())
    }

    /// What is left once all layers have theirs.
    pub(crate) fn read_out(mut self, hidden: usize) -> Result<ReadOut, EmbedError> {
        let width = STATES * hidden;
        let weights = self.next(4 * (width + 1))?;
        if !self.0.is_empty() {
            return Err(err("relation", "values left over"));
        }
        Ok(ReadOut { hidden, weights })
    }
}

pub(crate) struct ReadOut {
    hidden: usize,
    weights: Vec<f32>,
}

impl ReadOut {
    /// One relation per memory pair, from the states of each.
    pub(crate) fn read(&self, mut states: Vec<f32>) -> Vec<Relation> {
        states.chunks_exact_mut(self.hidden).for_each(normalize);
        states.chunks_exact(STATES * self.hidden).map(|s| self.one(s)).collect()
    }

    fn one(&self, states: &[f32]) -> Relation {
        let score = |w: &[f32]| w.iter().zip(states).map(|(w, s)| w * s).sum::<f32>() + w[states.len()];
        let scores: Vec<f32> = self.weights.chunks_exact(states.len() + 1).map(score).collect();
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

/// Whether one text has all the words of the other in another order: "Ada owes Ivar 40 euros", "Ivar owes Ada 40 euros".
/// Then only the order says what they mean, which so small a model reads poorly, so it can't tell that they say the same.
pub(crate) fn reordered(a: &str, b: &str) -> bool {
    let words = |text: &str| -> Vec<String> {
        let words = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
        words.map(str::to_lowercase).collect()
    };
    let (mut few, mut many) = (words(a), words(b));
    if few.len() > many.len() {
        std::mem::swap(&mut few, &mut many);
    }
    // Every word is looked for behind the one before it.
    let within = |few: &[String], many: &[String]| {
        let mut rest = many.iter();
        few.iter().all(|w| rest.any(|other| other == w))
    };
    if within(&few, &many) {
        return false;
    }
    few.sort_unstable();
    many.sort_unstable();
    within(&few, &many)
}

/// Mean 0 and variance 1, as PyTorch's `layer_norm`.
fn normalize(state: &mut [f32]) {
    let n = state.len() as f32;
    let mean = state.iter().sum::<f32>() / n;
    let spread = (state.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n + 1e-5).sqrt();
    state.iter_mut().for_each(|v| *v = (*v - mean) / spread);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_value_of_an_addition_has_its_place() {
        // Both verifiers: 6 layers, 8 heads of 32, a third of the feed-forward neurons.
        let (hidden, heads, inner) = (384, 256, 512);
        for (m, _) in TRAINED {
            let pinned = m.files.iter().find(|f| f.name == WEIGHTS).unwrap();
            let mut addition = Addition::of(&blake3::Hash::from_hex(pinned.blake3).unwrap()).unwrap_or_else(|| panic!("{}", m.model));
            assert_eq!(addition.shared(hidden).unwrap().len(), hidden);
            for _ in 0..6 {
                let qkv = [(hidden, heads); 3];
                for (inputs, outputs) in qkv.into_iter().chain([(heads, hidden), (hidden, inner), (inner, hidden)]) {
                    addition.add_to(&mut vec![0.0; inputs * outputs], inputs).unwrap();
                }
            }
            let read_out = addition.read_out(hidden).unwrap_or_else(|e| panic!("{}: {e}", m.model));
            let odds = read_out.read(vec![0.0; 2 * STATES * hidden]);
            assert_eq!(odds.len(), 2);
            assert!(odds.iter().all(|r| (0.0..=1.0).contains(&r.related())), "{odds:?}");
        }
        assert!(Addition::of(&blake3::hash(b"another model")).is_none());
    }

    #[test]
    fn the_same_words_in_another_order_are_told_from_a_repeated_sentence() {
        for (a, b) in [
            ("Ada owes Ivar 40 euros.", "Ivar owes Ada 40 euros."),
            ("In August Ivar still covers for Ada.", "Ada covers for Ivar in August."),
            (
                "Usa Merle para las cartas y Tern para las facturas.",
                "Usa Tern para las cartas y Merle para las facturas.",
            ),
        ] {
            assert!(reordered(a, b) && reordered(b, a), "{a} | {b}");
        }
        for (a, b) in [
            ("Ada owes Ivar 40 euros.", "ada owes ivar 40 euros"),
            ("For the diary: Ada owes Ivar 40 euros.", "Ada owes Ivar 40 euros."),
            ("Ada owes Ivar 50 euros.", "Ivar owes Ada 40 euros."),
            ("The desk is by the door.", "The desk is by the window."),
            ("", "Ada owes Ivar 40 euros."),
        ] {
            assert!(!reordered(a, b) && !reordered(b, a), "{a} | {b}");
        }
    }

    #[test]
    fn an_addition_is_the_product_of_its_two_matrices() {
        // One input whose thin row is 1, 2, .. and two outputs whose thin columns are all 1 and all 2.
        let bf16 = |v: f32| ((v.to_bits() >> 16) as u16).to_le_bytes();
        let a = (1..=RANK).map(|v| v as f32);
        let b = (0..RANK).flat_map(|_| [1.0, 2.0]);
        let bytes: Vec<u8> = a.chain(b).flat_map(bf16).collect();
        let mut weight = [10.0, 20.0];
        Addition(bytes.leak()).add_to(&mut weight, 1).unwrap();
        let sum = (RANK * (RANK + 1) / 2) as f32;
        assert_eq!(weight, [10.0 + sum, 20.0 + 2.0 * sum]);
    }
}
