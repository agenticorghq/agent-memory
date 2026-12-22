//! Two linear read-outs of the curator's state after it has read a sentence: is it worth keeping, and
//! does it lean on what was said before? They were fitted on labelled sentences
//! (`tools/train-keeper`), so there is no list of words here and no cutoff set by hand.
//!
//! A read-out only fits the weights whose states it was fitted on, so it carries their hash.

use agent_memory_core::ports::Reading;

use crate::manifest::{CURATOR_0_5B_V3_Q8, GGUF_WEIGHTS};

/// `[keep, leans]`, each `hidden` weights and a bias, as little-endian f32.
const CURATOR_0_5B_V3: &[u8] = include_bytes!("readout_curator_0_5b_v3.bin");

/// What the model reads before the first sentence.
pub(crate) const SYSTEM: &str = "<|im_start|>system\nYou decide what an assistant should remember for later.<|im_end|>\n<|im_start|>user\n";

/// What it reads for one sentence. The state after the last token is what the read-outs look at.
pub(crate) fn question(speaker: &str, text: &str) -> String {
    format!(
        "The {speaker} said: {text}\n\nDoes this state a lasting fact, decision, preference, instruction or plan worth \
         remembering?<|im_end|>\n<|im_start|>assistant\n"
    )
}

pub(crate) struct ReadOut {
    keep: Vec<f32>,
    leans: Vec<f32>,
}

impl ReadOut {
    /// The read-out for the model with this hash and width, if there is one.
    pub(crate) fn of(weights: &blake3::Hash, hidden: usize) -> Option<Self> {
        let pinned = CURATOR_0_5B_V3_Q8.files.iter().find(|f| f.name == GGUF_WEIGHTS)?;
        let values: Vec<f32> = CURATOR_0_5B_V3
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        if weights.to_hex().as_str() != pinned.blake3 || values.len() != 2 * (hidden + 1) {
            return None;
        }
        let (keep, leans) = values.split_at(hidden + 1);
        Some(Self {
            keep: keep.to_vec(),
            leans: leans.to_vec(),
        })
    }

    pub(crate) fn read(&self, state: &[f32]) -> Reading {
        let yes = |w: &[f32]| {
            let (w, bias) = w.split_at(w.len() - 1);
            w.iter().zip(state).map(|(a, b)| a * b).sum::<f32>() + bias[0] > 0.0
        };
        Reading {
            keep: yes(&self.keep),
            leans: yes(&self.leans),
        }
    }
}
