//! Linear read-outs of the curator's state after it has read a sentence: is it worth keeping, does it
//! lean on what was said before, and, read after what came before it, is it somebody else's text? And,
//! read after an older memory: does that still hold? They were fitted on labelled sentences
//! (`tools/train-keeper`), so there is no list of words here and no cutoff set by hand.
//!
//! A read-out only fits the weights whose states it was fitted on, so it carries their hash.

use agent_memory_core::ports::Reading;

use crate::manifest::{CURATOR_0_5B_V3_Q8, GGUF_WEIGHTS};

/// `[keep, leans, quoted, outdated]`, each its weights and a bias, as little-endian f32: `hidden` weights
/// for the first two, six times as many for "quoted" and twice as many for "outdated".
const CURATOR_0_5B_V3: &[u8] = include_bytes!("readout_curator_0_5b_v3.bin");

/// What the model reads before the first sentence.
pub(crate) const SYSTEM: &str = "<|im_start|>system\nYou decide what an assistant should remember for later.<|im_end|>\n<|im_start|>user\n";

/// What it reads for one sentence. The state after the last token is what "keep" and "leans" look at.
pub(crate) fn question(speaker: &str, text: &str) -> String {
    format!(
        "The {speaker} said: {text}\n\nDoes this state a lasting fact, decision, preference, instruction or plan worth \
         remembering?<|im_end|>\n<|im_start|>assistant\n"
    )
}

/// What it reads before the sentences that one speaker says in a row, each on its own line.
pub(crate) fn said_by(speaker: &str) -> String {
    format!("The {speaker} said:")
}

/// What it reads before the words that are held against an older memory. They follow after a space.
pub(crate) fn noted(older: &str) -> String {
    format!("An older note says: {older}\nLater somebody said:")
}

/// How many layers "outdated" needs. The later ones turn to what the model would say next, and tell less.
pub(crate) const OUTDATED_LAYERS: usize = 12;

pub(crate) struct ReadOut {
    keep: Vec<f32>,
    leans: Vec<f32>,
    quoted: Vec<f32>,
    outdated: Vec<f32>,
}

fn log_odds(readout: &[f32], state: &[f32]) -> f32 {
    let (w, bias) = readout.split_at(readout.len() - 1);
    w.iter().zip(state).map(|(a, b)| a * b).sum::<f32>() + bias[0]
}

/// Whether the state is on the "yes" side of a read-out.
fn yes(readout: &[f32], state: &[f32]) -> bool {
    log_odds(readout, state) > 0.0
}

impl ReadOut {
    /// The read-out for the model with this hash and width, if there is one.
    pub(crate) fn of(weights: &blake3::Hash, hidden: usize) -> Option<Self> {
        let pinned = CURATOR_0_5B_V3_Q8.files.iter().find(|f| f.name == GGUF_WEIGHTS)?;
        let values: Vec<f32> = CURATOR_0_5B_V3
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        if weights.to_hex().as_str() != pinned.blake3 || values.len() != 10 * hidden + 4 {
            return None;
        }
        let (keep, rest) = values.split_at(hidden + 1);
        let (leans, rest) = rest.split_at(hidden + 1);
        let (quoted, outdated) = rest.split_at(6 * hidden + 1);
        Some(Self {
            keep: keep.to_vec(),
            leans: leans.to_vec(),
            quoted: quoted.to_vec(),
            outdated: outdated.to_vec(),
        })
    }

    /// Reads the state after [`question`].
    pub(crate) fn sentence(&self, state: &[f32]) -> Reading {
        Reading {
            keep: yes(&self.keep, state),
            leans: yes(&self.leans, state),
            quoted: false,
        }
    }

    /// Reads what `LocalSlmCurator::stretch_states` gives for a sentence.
    pub(crate) fn quoted(&self, state: &[f32]) -> bool {
        yes(&self.quoted, state)
    }

    /// Reads what `LocalSlmCurator::outdated_state` gives for an older memory: how likely it is that it
    /// no longer holds.
    pub(crate) fn outdated(&self, state: &[f32]) -> f32 {
        1.0 / (1.0 + (-log_odds(&self.outdated, state)).exp())
    }
}
