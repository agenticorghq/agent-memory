//! Linear read-outs of the curator's state after it has read a sentence: is it worth keeping, does it
//! lean on what was said before, and, read after what came before it, is it somebody else's text? Another one
//! tells from the first reading whether that second one is needed. They
//! were fitted on labelled sentences (`tools/train-keeper`), so there is no list of words here. How sure each
//! has to be is part of its bias.
//!
//! A read-out only fits the weights whose states it was fitted on, so it carries their hash.

use agent_memory_core::ports::Reading;

use crate::manifest::{CURATOR_0_5B_V3_Q8, GGUF_WEIGHTS};

/// `[keep, leans, may be quoted, quoted]`, each its weights and a bias, as little-endian f32: twice `hidden`
/// weights for the first two, and three times as many for the others, which see the neighbours too.
const CURATOR_0_5B_V3: &[u8] = include_bytes!("readout_curator_0_5b_v3.bin");

/// `[wish]`, as the first two: does a user say here how the assistant should work from now on (`tools/train-wishes`)?
const WISH_CURATOR_0_5B_V3: &[u8] = include_bytes!("wish_curator_0_5b_v3.bin");

/// How many of the model's layers read. Halfway through, its states show more of what a sentence says than at the
/// end, where they are about the next word.
pub(crate) const LAYERS: usize = 12;

/// How many sentences before a doubtful one are read with it.
pub(crate) const NEAR: usize = 6;

/// What the model reads first.
pub(crate) const SYSTEM: &str = "<|im_start|>system\nYou decide what an assistant should remember for later.<|im_end|>\n<|im_start|>user\n";

/// Then this, and the sentences that one speaker says in a row, each on its own line.
pub(crate) fn said_by(speaker: &str) -> String {
    format!("The {speaker} said:")
}

pub(crate) struct ReadOut {
    keep: Vec<f32>,
    leans: Vec<f32>,
    may_be_quoted: Vec<f32>,
    quoted: Vec<f32>,
    wish: Vec<f32>,
}

/// Whether the state is on the "yes" side of a read-out.
fn yes(readout: &[f32], state: &[f32]) -> bool {
    let (w, bias) = readout.split_at(readout.len() - 1);
    w.iter().zip(state).map(|(a, b)| a * b).sum::<f32>() + bias[0] > 0.0
}

impl ReadOut {
    /// The read-out for the model with this hash and width, if there is one.
    pub(crate) fn of(weights: &blake3::Hash, hidden: usize) -> Option<Self> {
        let pinned = CURATOR_0_5B_V3_Q8.files.iter().find(|f| f.name == GGUF_WEIGHTS)?;
        let floats = |b: &[u8]| -> Vec<f32> { b.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect() };
        let (values, wish) = (floats(CURATOR_0_5B_V3), floats(WISH_CURATOR_0_5B_V3));
        if wish.len() != 2 * hidden + 1
            || weights.to_hex().as_str() != pinned.blake3
            || values.len() != 2 * (2 * hidden + 1) + 2 * (6 * hidden + 1)
        {
            return None;
        }
        let (keep, rest) = values.split_at(2 * hidden + 1);
        let (leans, rest) = rest.split_at(2 * hidden + 1);
        let (may_be_quoted, quoted) = rest.split_at(6 * hidden + 1);
        Some(Self {
            keep: keep.to_vec(),
            leans: leans.to_vec(),
            may_be_quoted: may_be_quoted.to_vec(),
            quoted: quoted.to_vec(),
            wish,
        })
    }

    /// Reads what `LocalSlmCurator::sentence_state` gives.
    pub(crate) fn sentence(&self, speaker: &str, state: &[f32]) -> Reading {
        let wish = speaker == "user" && yes(&self.wish, state);
        Reading {
            keep: wish || yes(&self.keep, state),
            leans: yes(&self.leans, state),
            quoted: false,
            wish,
        }
    }

    /// Whether a sentence of a stretch is worth reading in its place, from the states of the sentences read alone.
    pub(crate) fn may_be_quoted(&self, state: &[f32]) -> bool {
        yes(&self.may_be_quoted, state)
    }

    /// Reads what `LocalSlmCurator::stretch_states` gives for a sentence.
    pub(crate) fn quoted(&self, state: &[f32]) -> bool {
        yes(&self.quoted, state)
    }
}
