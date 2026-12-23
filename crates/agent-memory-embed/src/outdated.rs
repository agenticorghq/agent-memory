//! Does an older memory still hold, now that somebody has said something else? "She has quit coffee"
//! ends "she drinks two coffees every morning", but not "her brother drinks two coffees every morning".
//!
//! That takes knowledge of the world, which the curator's model has and the verifiers lack. Its own
//! states do not show it well enough, so the upper half of the layers it reads with gets a small
//! [`Adapter`], trained on labelled pairs of statements (`tools/train-keeper/outdated.py`). There is no
//! list of words here. An adapter only fits the weights it was trained with, so it carries their hash.

use candle_core::{DType, Device, Result, Tensor};

use crate::manifest::{CURATOR_0_5B_V3_Q8, GGUF_WEIGHTS};
use crate::qwen_gguf::{Adapter, QwenConfig};

/// The first layer with an adapter, how many have one, and the thin side of its matrices.
const FIRST: usize = 8;
const LAYERS: usize = 8;
const RANK: usize = 8;

/// Little-endian f16. Per layer `[hidden, RANK]` and `[RANK, hidden]` for `q`, the same for `v` with the
/// width of the values in place of the last `hidden`. Then `hidden` weights for the state after
/// [`question`], and a bias.
const CURATOR_0_5B_V3: &[u8] = include_bytes!("outdated_curator_0_5b_v3.bin");

pub(crate) struct Outdated {
    adapter: Adapter,
    weights: Tensor,
    bias: f32,
}

/// What the model reads. The state after the last token holds the answer.
pub(crate) fn question(said: &str, older: &str) -> String {
    format!("An older note says: {older}\nLater somebody said: {said}\nIs the older note still true? Answer:")
}

impl Outdated {
    /// The adapter for the model with this hash, if one was trained.
    pub(crate) fn of(weights: &blake3::Hash, cfg: &QwenConfig) -> Option<Self> {
        let pinned = CURATOR_0_5B_V3_Q8.files.iter().find(|f| f.name == GGUF_WEIGHTS)?;
        if weights.to_hex().as_str() != pinned.blake3 {
            return None;
        }
        Self::load(cfg.hidden_size, cfg.num_key_value_heads * cfg.head_dim()).ok()
    }

    fn load(hidden: usize, value: usize) -> Result<Self> {
        let all = Tensor::from_raw_buffer(CURATOR_0_5B_V3, DType::F16, &[CURATOR_0_5B_V3.len() / 2], &Device::Cpu)?;
        let all = all.to_dtype(DType::F32)?;
        let mut at = 0;
        let mut next = |rows: usize, columns: usize| {
            at += rows * columns;
            all.narrow(0, at - rows * columns, rows * columns)?.reshape((rows, columns))
        };
        let mut layers = Vec::with_capacity(LAYERS);
        for _ in 0..LAYERS {
            let of_q = (next(hidden, RANK)?, next(RANK, hidden)?);
            layers.push([of_q, (next(hidden, RANK)?, next(RANK, value)?)]);
        }
        let weights = next(1, hidden)?.squeeze(0)?;
        let bias = next(1, 1)?.to_vec2::<f32>()?[0][0];
        if at != all.elem_count() {
            candle_core::bail!("{} values left over", all.elem_count() - at);
        }
        let adapter = Adapter { first: FIRST, layers };
        Ok(Self { adapter, weights, bias })
    }

    pub(crate) fn adapter(&self) -> &Adapter {
        &self.adapter
    }

    /// How likely it is that the older memory no longer holds, from the state after [`question`].
    pub(crate) fn odds(&self, state: &Tensor) -> Result<f32> {
        let log_odds = (state * &self.weights)?.sum_all()?.to_scalar::<f32>()? + self.bias;
        Ok(1.0 / (1.0 + (-log_odds).exp()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_adapter_fits_the_model() {
        let outdated = Outdated::load(896, 128).expect("every value has its place");
        let state = Tensor::zeros(896, DType::F32, &Device::Cpu).unwrap();
        let odds = outdated.odds(&state).unwrap();
        assert!((0.0..=1.0).contains(&odds), "{odds}");
        assert!(Outdated::load(1024, 128).is_err(), "another model");
    }
}
