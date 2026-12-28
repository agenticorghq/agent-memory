//! Deeper second-stage answerability checker (T-A678) built as a runtime low-rank (LoRA) adapter
//! over the already-loaded [`GraniteEmbedder`] search encoder.
//!
//! Why runtime LoRA on Granite instead of a second base model:
//! - Every server already loads `granite-embedding-97m-multilingual-r2` (12 layers, ModernBERT).
//! - Applying the low-rank delta on the fly during the 2nd-stage pass never mutates the shared
//!   embedding weights and adds zero base-model RAM (~0.5–3 MiB for the adapter itself).
//! - Stage 2 only re-reads the top 1–3 candidates above the minimum Stage-1 floor, keeping recall
//!   within the `<= 99 ms` end-to-end budget.
//!
//! Binary format (`AM2C` v1, all little-endian):
//! - Header (80 bytes):
//!   - `[0..4]`   magic `b"AM2C"`
//!   - `[4..8]`   version `u32 = 1`
//!   - `[8..12]`  `hidden: u32`
//!   - `[12..16]` `intermediate: u32`
//!   - `[16..20]` `first_layer: u32`
//!   - `[20..24]` `num_layers: u32`
//!   - `[24..28]` `rank: u32`
//!   - `[28..32]` `targets_mask: u32` (bit 0: `wqkv`, bit 1: `wo`, bit 2: `wi`, bit 3: `mlp_wo`)
//!   - `[32..36]` `num_states: u32` (trailing layers whose CLS states feed the readout head)
//!   - `[36..40]` `max_tokens: u32` (max combined `[CLS] q [SEP] m [SEP]` sequence length)
//!   - `[40..44]` `query_max_tokens: u32` (max query tokens before truncation)
//!   - `[44..48]` `reserved: u32 = 0`
//!   - `[48..80]` `weights_blake3: [u8; 32]` (blake3 digest of base `model.safetensors`)
//! - Payload:
//!   - For each adapted layer `first_layer .. first_layer + num_layers`, for each set bit in
//!     `targets_mask` (0..=3): `A: [in_dim, rank]` BF16 LE, `B: [rank, out_dim]` BF16 LE
//!     (with `alpha / rank` already folded into `B` at export time).
//!   - Readout head (F32 LE): `weights: [num_states * hidden]`, `bias: f32`.

use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use agent_memory_core::ports::{EmbedError, Embedder, EmbedderState, SecondStageChecker};
use pulp::{Arch, Simd, WithSimd};

use crate::managed::ManagedEmbedder;
use crate::word_emb::err;
use crate::GraniteEmbedder;

/// Environment variable naming an opt-in `AM2C` second-stage adapter file.
pub const SECOND_STAGE_ADAPTER_ENV: &str = "AGENT_MEMORY_SECOND_STAGE_ADAPTER";

pub const MAGIC: &[u8; 4] = b"AM2C";
pub const VERSION: u32 = 1;
const HEADER_LEN: usize = 80;

pub const TARGET_WQKV: u32 = 1 << 0;
pub const TARGET_WO: u32 = 1 << 1;
pub const TARGET_WI: u32 = 1 << 2;
pub const TARGET_MLP_WO: u32 = 1 << 3;
const KNOWN_TARGETS: u32 = TARGET_WQKV | TARGET_WO | TARGET_WI | TARGET_MLP_WO;

/// One low-rank matrix pair `(A: [in_dim, rank], B: [rank, out_dim])` stored in `f32` after
/// widening from on-disk BF16 so runtime `(x @ A) @ B` stays fast and exact.
#[derive(Debug, Clone)]
pub(crate) struct LoraPair {
    pub in_dim: usize,
    pub out_dim: usize,
    pub rank: usize,
    /// Row-major `[in_dim, rank]`.
    pub a: Vec<f32>,
    /// Row-major `[rank, out_dim]`.
    pub b: Vec<f32>,
}

#[inline(always)]
fn axpy_simd<S: Simd>(simd: S, scale: f32, src: &[f32], dst: &mut [f32]) {
    let s = simd.splat_f32s(scale);
    let (src_v, src_rem) = S::as_simd_f32s(src);
    let (dst_v, dst_rem) = S::as_mut_simd_f32s(dst);
    for (d, &v) in dst_v.iter_mut().zip(src_v) {
        *d = simd.mul_add_f32s(s, v, *d);
    }
    for (d, &v) in dst_rem.iter_mut().zip(src_rem) {
        *d = scale.mul_add(v, *d);
    }
}

struct ProjectA<'a> {
    x: &'a [f32],
    a: &'a [f32],
    mid: &'a mut [f32],
    tokens: usize,
    in_dim: usize,
    rank: usize,
}

impl WithSimd for ProjectA<'_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, simd: S) {
        let rank = self.rank;
        let in_dim = self.in_dim;
        for t in 0..self.tokens {
            let x_row = &self.x[t * in_dim..(t + 1) * in_dim];
            let m_row = &mut self.mid[t * rank..(t + 1) * rank];
            let (dst_v, dst_rem) = S::as_mut_simd_f32s(m_row);
            match (dst_v.len(), dst_rem.is_empty()) {
                (1, true) => {
                    let mut a0 = simd.splat_f32s(0.0);
                    for (i, &xv) in x_row.iter().enumerate() {
                        let s = simd.splat_f32s(xv);
                        let (src_v, _) = S::as_simd_f32s(&self.a[i * rank..(i + 1) * rank]);
                        a0 = simd.mul_add_f32s(s, src_v[0], a0);
                    }
                    dst_v[0] = a0;
                }
                (2, true) => {
                    let mut a0 = simd.splat_f32s(0.0);
                    let mut a1 = simd.splat_f32s(0.0);
                    for (i, &xv) in x_row.iter().enumerate() {
                        let s = simd.splat_f32s(xv);
                        let (src_v, _) = S::as_simd_f32s(&self.a[i * rank..(i + 1) * rank]);
                        a0 = simd.mul_add_f32s(s, src_v[0], a0);
                        a1 = simd.mul_add_f32s(s, src_v[1], a1);
                    }
                    dst_v[0] = a0;
                    dst_v[1] = a1;
                }
                (4, true) => {
                    let mut a0 = simd.splat_f32s(0.0);
                    let mut a1 = simd.splat_f32s(0.0);
                    let mut a2 = simd.splat_f32s(0.0);
                    let mut a3 = simd.splat_f32s(0.0);
                    for (i, &xv) in x_row.iter().enumerate() {
                        let s = simd.splat_f32s(xv);
                        let (src_v, _) = S::as_simd_f32s(&self.a[i * rank..(i + 1) * rank]);
                        a0 = simd.mul_add_f32s(s, src_v[0], a0);
                        a1 = simd.mul_add_f32s(s, src_v[1], a1);
                        a2 = simd.mul_add_f32s(s, src_v[2], a2);
                        a3 = simd.mul_add_f32s(s, src_v[3], a3);
                    }
                    dst_v[0] = a0;
                    dst_v[1] = a1;
                    dst_v[2] = a2;
                    dst_v[3] = a3;
                }
                _ => {
                    for (i, &xv) in x_row.iter().enumerate() {
                        axpy_simd(simd, xv, &self.a[i * rank..(i + 1) * rank], m_row);
                    }
                }
            }
        }
    }
}

struct AddMidToSlice<'a> {
    mid: &'a [f32],
    b: &'a [f32],
    out: &'a mut [f32],
    tokens: usize,
    rank: usize,
    out_dim: usize,
    col_start: usize,
    width: usize,
    valid: usize,
}

impl WithSimd for AddMidToSlice<'_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, simd: S) {
        for t in 0..self.tokens {
            let mid_row = &self.mid[t * self.rank..(t + 1) * self.rank];
            let out_row = &mut self.out[t * self.width..t * self.width + self.valid];
            for (r, &mv) in mid_row.iter().enumerate() {
                let b_base = r * self.out_dim + self.col_start;
                axpy_simd(simd, mv, &self.b[b_base..b_base + self.valid], out_row);
            }
        }
    }
}

struct AddMidToGluSlice<'a> {
    mid: &'a [f32],
    b: &'a [f32],
    act_out: &'a mut [f32],
    gate_out: &'a mut [f32],
    tokens: usize,
    rank: usize,
    out_dim: usize,
    col_start: usize,
    width: usize,
    inter: usize,
    valid: usize,
}

impl WithSimd for AddMidToGluSlice<'_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, simd: S) {
        for t in 0..self.tokens {
            let mid_row = &self.mid[t * self.rank..(t + 1) * self.rank];
            let act_row = &mut self.act_out[t * self.width..t * self.width + self.valid];
            let gate_row = &mut self.gate_out[t * self.width..t * self.width + self.valid];
            for (r, &mv) in mid_row.iter().enumerate() {
                let b_base = r * self.out_dim;
                let b_act = &self.b[b_base + self.col_start..b_base + self.col_start + self.valid];
                let b_gate = &self.b[b_base + self.inter + self.col_start..b_base + self.inter + self.col_start + self.valid];
                axpy_simd(simd, mv, b_act, act_row);
                axpy_simd(simd, mv, b_gate, gate_row);
            }
        }
    }
}

impl LoraPair {
    /// Computes `out[t, o] += sum_r (sum_i x[t, i] * A[i, r]) * B[r, o]` for `tokens` rows.
    #[cfg(test)]
    pub(crate) fn add_to(&self, x: &[f32], tokens: usize, out: &mut [f32]) {
        debug_assert_eq!(x.len(), tokens * self.in_dim);
        debug_assert_eq!(out.len(), tokens * self.out_dim);
        let mid = self.project_a(x, tokens);
        self.add_mid_to_slice(&mid, tokens, 0, self.out_dim, out);
    }

    /// Computes `mid[t, r] = sum_i x[t, i] * A[i, r]` (`[tokens, rank]`) once per layer so
    /// multi-threaded column slices share the `x @ A` projection without recomputing it.
    pub(crate) fn project_a(&self, x: &[f32], tokens: usize) -> Vec<f32> {
        debug_assert_eq!(x.len(), tokens * self.in_dim);
        let mut mid = vec![0.0f32; tokens * self.rank];
        Arch::new().dispatch(ProjectA {
            x,
            a: &self.a,
            mid: &mut mid,
            tokens,
            in_dim: self.in_dim,
            rank: self.rank,
        });
        mid
    }

    /// Adds a column slice `[col_start .. col_start + width)` from precomputed `mid = x @ A`
    /// (`[tokens, rank]`) directly into `out` (`[tokens, width]`) so `Crew` can parallelize
    /// `wqkv`/`wo`/`mlp_wo` LoRA across threads without repeating `x @ A`.
    pub(crate) fn add_mid_to_slice(&self, mid: &[f32], tokens: usize, col_start: usize, width: usize, out: &mut [f32]) {
        debug_assert_eq!(mid.len(), tokens * self.rank);
        debug_assert_eq!(out.len(), tokens * width);
        let valid = width.min(self.out_dim.saturating_sub(col_start));
        if valid == 0 {
            return;
        }
        Arch::new().dispatch(AddMidToSlice {
            mid,
            b: &self.b,
            out,
            tokens,
            rank: self.rank,
            out_dim: self.out_dim,
            col_start,
            width,
            valid,
        });
    }

    /// Adds a column slice `[col_start .. col_start + width)` of a fused GLU `[act | gate]`
    /// projection (`out_dim == 2 * inter`) from precomputed `mid = x @ A` (`[tokens, rank]`)
    /// directly into `act_out` and `gate_out` (`[tokens, width]` each) so `Crew` can parallelize
    /// `wi` across threads without repeating `x @ A`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add_mid_to_glu_slice(
        &self,
        mid: &[f32],
        tokens: usize,
        col_start: usize,
        width: usize,
        inter: usize,
        act_out: &mut [f32],
        gate_out: &mut [f32],
    ) {
        debug_assert_eq!(self.out_dim, 2 * inter);
        debug_assert_eq!(mid.len(), tokens * self.rank);
        debug_assert_eq!(act_out.len(), tokens * width);
        debug_assert_eq!(gate_out.len(), tokens * width);
        let valid = width.min(inter.saturating_sub(col_start));
        if valid == 0 {
            return;
        }
        Arch::new().dispatch(AddMidToGluSlice {
            mid,
            b: &self.b,
            act_out,
            gate_out,
            tokens,
            rank: self.rank,
            out_dim: self.out_dim,
            col_start,
            width,
            inter,
            valid,
        });
    }

    /// Convenience wrapper computing `mid = x @ A` and applying [`Self::add_mid_to_glu_slice`].
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add_to_glu_slice(
        &self,
        x: &[f32],
        tokens: usize,
        col_start: usize,
        width: usize,
        inter: usize,
        act_out: &mut [f32],
        gate_out: &mut [f32],
    ) {
        let mid = self.project_a(x, tokens);
        self.add_mid_to_glu_slice(&mid, tokens, col_start, width, inter, act_out, gate_out);
    }
}

/// Optional LoRA deltas for one ModernBERT layer.
#[derive(Debug, Clone, Default)]
pub(crate) struct LayerAdapter {
    pub wqkv: Option<LoraPair>,
    pub wo: Option<LoraPair>,
    pub wi: Option<LoraPair>,
    pub mlp_wo: Option<LoraPair>,
}

/// Parsed `AM2C` v1 second-stage answerability adapter.
#[derive(Debug, Clone)]
pub struct SecondStageAdapter {
    pub hidden: usize,
    pub intermediate: usize,
    pub first_layer: usize,
    pub num_layers: usize,
    pub rank: usize,
    pub targets_mask: u32,
    pub num_states: usize,
    pub max_tokens: usize,
    pub query_max_tokens: usize,
    pub weights_blake3: [u8; 32],
    pub(crate) layers: Vec<LayerAdapter>,
    pub(crate) readout_weights: Vec<f32>,
    pub(crate) readout_bias: f32,
}

impl SecondStageAdapter {
    /// Loads and validates an `AM2C` v1 adapter from disk.
    pub fn load_file(path: &Path) -> Result<Self, EmbedError> {
        let bytes = std::fs::read(path).map_err(|e| err("second_stage", format!("{}: {e}", path.display())))?;
        Self::from_bytes(&bytes)
    }

    /// Parses and validates an `AM2C` v1 adapter from raw bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, EmbedError> {
        if bytes.len() < HEADER_LEN {
            return Err(err("second_stage", "adapter file shorter than 80-byte header"));
        }
        if &bytes[0..4] != MAGIC {
            return Err(err("second_stage", "bad adapter magic (expected AM2C)"));
        }
        let u32_at = |off: usize| u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]);
        let version = u32_at(4);
        if version != VERSION {
            return Err(err("second_stage", format!("unsupported adapter version {version}")));
        }
        let hidden = u32_at(8) as usize;
        let intermediate = u32_at(12) as usize;
        let first_layer = u32_at(16) as usize;
        let num_layers = u32_at(20) as usize;
        let rank = u32_at(24) as usize;
        let targets_mask = u32_at(28);
        let num_states = u32_at(32) as usize;
        let max_tokens = u32_at(36) as usize;
        let query_max_tokens = u32_at(40) as usize;
        let reserved = u32_at(44);
        if reserved != 0 {
            return Err(err("second_stage", format!("non-zero reserved header field {reserved}")));
        }
        if hidden == 0 || intermediate == 0 || num_states == 0 || max_tokens < 4 || query_max_tokens == 0 {
            return Err(err("second_stage", "invalid zero or undersized dimension in header"));
        }
        if targets_mask & !KNOWN_TARGETS != 0 {
            return Err(err("second_stage", format!("unknown targets_mask bits {targets_mask:#x}")));
        }
        if num_layers > 0 && (rank == 0 || targets_mask == 0) {
            return Err(err("second_stage", "adapted layers require rank > 0 and non-empty targets_mask"));
        }
        let mut weights_blake3 = [0u8; 32];
        weights_blake3.copy_from_slice(&bytes[48..80]);

        // Pre-validate exact payload byte length with checked arithmetic before any allocation
        // so malformed headers (e.g. `num_layers = u32::MAX`) fail closed without OOM panics.
        first_layer
            .checked_add(num_layers)
            .ok_or_else(|| err("second_stage", "adapter layer range overflow"))?;
        let hidden3 = hidden
            .checked_mul(3)
            .ok_or_else(|| err("second_stage", "adapter hidden*3 overflow"))?;
        let inter2 = intermediate
            .checked_mul(2)
            .ok_or_else(|| err("second_stage", "adapter intermediate*2 overflow"))?;
        let pair_elems = |in_d: usize, out_d: usize| -> Result<usize, EmbedError> {
            let a = in_d.checked_mul(rank).ok_or_else(|| err("second_stage", "adapter size overflow"))?;
            let b = rank
                .checked_mul(out_d)
                .ok_or_else(|| err("second_stage", "adapter size overflow"))?;
            a.checked_add(b).ok_or_else(|| err("second_stage", "adapter size overflow"))
        };
        let mut per_layer_elems = 0usize;
        if targets_mask & TARGET_WQKV != 0 {
            per_layer_elems = per_layer_elems
                .checked_add(pair_elems(hidden, hidden3)?)
                .ok_or_else(|| err("second_stage", "adapter size overflow"))?;
        }
        if targets_mask & TARGET_WO != 0 {
            per_layer_elems = per_layer_elems
                .checked_add(pair_elems(hidden, hidden)?)
                .ok_or_else(|| err("second_stage", "adapter size overflow"))?;
        }
        if targets_mask & TARGET_WI != 0 {
            per_layer_elems = per_layer_elems
                .checked_add(pair_elems(hidden, inter2)?)
                .ok_or_else(|| err("second_stage", "adapter size overflow"))?;
        }
        if targets_mask & TARGET_MLP_WO != 0 {
            per_layer_elems = per_layer_elems
                .checked_add(pair_elems(intermediate, hidden)?)
                .ok_or_else(|| err("second_stage", "adapter size overflow"))?;
        }
        let lora_bytes = per_layer_elems
            .checked_mul(num_layers)
            .and_then(|v| v.checked_mul(2))
            .ok_or_else(|| err("second_stage", "adapter size overflow"))?;
        let readout_elems = num_states
            .checked_mul(hidden)
            .and_then(|v| v.checked_add(1))
            .ok_or_else(|| err("second_stage", "readout size overflow"))?;
        let readout_bytes = readout_elems
            .checked_mul(4)
            .ok_or_else(|| err("second_stage", "readout byte overflow"))?;
        let expected_payload = lora_bytes
            .checked_add(readout_bytes)
            .ok_or_else(|| err("second_stage", "adapter byte length overflow"))?;
        let actual_payload = bytes.len() - HEADER_LEN;
        if actual_payload != expected_payload {
            return Err(err(
                "second_stage",
                format!("adapter payload length {actual_payload} does not match expected {expected_payload} bytes"),
            ));
        }

        let mut cursor = &bytes[HEADER_LEN..];
        let mut next_bf16 = |count: usize| -> Result<Vec<f32>, EmbedError> {
            let nbytes = count.checked_mul(2).ok_or_else(|| err("second_stage", "adapter size overflow"))?;
            let (own, rest) = cursor
                .split_at_checked(nbytes)
                .ok_or_else(|| err("second_stage", "unexpected EOF in LoRA weights"))?;
            cursor = rest;
            let mut vals = Vec::with_capacity(count);
            for b in own.as_chunks::<2>().0 {
                let v = f32::from_bits(u32::from(u16::from_le_bytes(*b)) << 16);
                if !v.is_finite() {
                    return Err(err("second_stage", "non-finite LoRA weight in adapter"));
                }
                vals.push(v);
            }
            Ok(vals)
        };
        let mut next_pair = |in_dim: usize, out_dim: usize| -> Result<LoraPair, EmbedError> {
            let a = next_bf16(in_dim.checked_mul(rank).ok_or_else(|| err("second_stage", "size overflow"))?)?;
            let b = next_bf16(rank.checked_mul(out_dim).ok_or_else(|| err("second_stage", "size overflow"))?)?;
            Ok(LoraPair {
                in_dim,
                out_dim,
                rank,
                a,
                b,
            })
        };

        let mut layers = Vec::with_capacity(num_layers);
        for _ in 0..num_layers {
            let wqkv = if targets_mask & TARGET_WQKV != 0 {
                Some(next_pair(hidden, hidden3)?)
            } else {
                None
            };
            let wo = if targets_mask & TARGET_WO != 0 {
                Some(next_pair(hidden, hidden)?)
            } else {
                None
            };
            let wi = if targets_mask & TARGET_WI != 0 {
                Some(next_pair(hidden, inter2)?)
            } else {
                None
            };
            let mlp_wo = if targets_mask & TARGET_MLP_WO != 0 {
                Some(next_pair(intermediate, hidden)?)
            } else {
                None
            };
            layers.push(LayerAdapter { wqkv, wo, wi, mlp_wo });
        }

        let (ro_slice, rest) = cursor
            .split_at_checked(readout_bytes)
            .ok_or_else(|| err("second_stage", "unexpected EOF in readout head"))?;
        if !rest.is_empty() {
            return Err(err("second_stage", format!("{} trailing bytes in adapter", rest.len())));
        }
        let mut readout = Vec::with_capacity(readout_elems);
        for b in ro_slice.as_chunks::<4>().0 {
            let v = f32::from_le_bytes(*b);
            if !v.is_finite() {
                return Err(err("second_stage", "non-finite readout weight or bias in adapter"));
            }
            readout.push(v);
        }
        let readout_bias = readout.pop().unwrap_or(0.0);

        Ok(Self {
            hidden,
            intermediate,
            first_layer,
            num_layers,
            rank,
            targets_mask,
            num_states,
            max_tokens,
            query_max_tokens,
            weights_blake3,
            layers,
            readout_weights: readout,
            readout_bias,
        })
    }

    /// Returns the layer adapter for 0-indexed `layer`, if adapted.
    pub(crate) fn layer(&self, layer: usize) -> Option<&LayerAdapter> {
        layer.checked_sub(self.first_layer).and_then(|idx| self.layers.get(idx))
    }

    /// Verifies that this adapter's `weights_blake3` matches `expected_hex`.
    pub fn verify_weights_hash(&self, expected_hex: &str) -> Result<(), EmbedError> {
        let got = blake3::Hash::from_bytes(self.weights_blake3).to_hex();
        if got.as_str() != expected_hex {
            return Err(err(
                "second_stage",
                format!("adapter weights hash {got} does not match base model {expected_hex}"),
            ));
        }
        Ok(())
    }

    /// Computes calibrated answerability probability `sigmoid(w · states + b)` from concatenated
    /// layer-normalized CLS states (`[num_states * hidden]`).
    pub(crate) fn score_states(&self, states: &[f32]) -> f32 {
        debug_assert_eq!(states.len(), self.readout_weights.len());
        let logit = self.readout_weights.iter().zip(states).map(|(w, s)| w * s).sum::<f32>() + self.readout_bias;
        1.0 / (1.0 + (-logit).exp())
    }
}

/// Mean 0 and variance 1, matching PyTorch's parameter-free `F.layer_norm(x, (hidden,))`.
pub(crate) fn normalize_state(state: &mut [f32]) {
    let n = state.len() as f32;
    let mean = state.iter().sum::<f32>() / n;
    let var = state.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n;
    let inv = 1.0 / (var + 1e-5).sqrt();
    for v in state.iter_mut() {
        *v = (*v - mean) * inv;
    }
}

/// Single-flight gate so concurrent `check_within` calls wait up to `max_wait` and shed cleanly
/// without queuing behind other recalls.
struct Gate {
    busy: Mutex<bool>,
    cv: Condvar,
}

impl Gate {
    fn new() -> Self {
        Self {
            busy: Mutex::new(false),
            cv: Condvar::new(),
        }
    }

    fn try_acquire(&self, max_wait: Duration) -> Option<GateGuard<'_>> {
        let deadline = Instant::now() + max_wait;
        let mut g = self.busy.lock().unwrap_or_else(|e| e.into_inner());
        while *g {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return None;
            }
            let (next, res) = self.cv.wait_timeout(g, rem).unwrap_or_else(|e| e.into_inner());
            g = next;
            if res.timed_out() && *g {
                return None;
            }
        }
        *g = true;
        Some(GateGuard(self))
    }
}

struct GateGuard<'a>(&'a Gate);

impl Drop for GateGuard<'_> {
    fn drop(&mut self) {
        let mut g = self.0.busy.lock().unwrap_or_else(|e| e.into_inner());
        *g = false;
        self.0.cv.notify_one();
    }
}

enum Backbone {
    Direct(Arc<GraniteEmbedder>),
    Managed(Arc<ManagedEmbedder>),
}

/// [`SecondStageChecker`] backed by the server's already-loaded [`GraniteEmbedder`] or
/// [`ManagedEmbedder`] plus an `AM2C` v1 LoRA adapter.
pub struct GraniteSecondStage {
    backbone: Backbone,
    adapter: Arc<SecondStageAdapter>,
    gate: Gate,
}

impl GraniteSecondStage {
    /// Attaches an `AM2C` v1 adapter to a directly loaded [`GraniteEmbedder`].
    pub fn from_embedder(embedder: Arc<GraniteEmbedder>, adapter: SecondStageAdapter) -> Result<Self, EmbedError> {
        adapter.verify_weights_hash(&embedder.space().weights_hash)?;
        embedder.validate_second_stage_adapter(&adapter)?;
        Ok(Self {
            backbone: Backbone::Direct(embedder),
            adapter: Arc::new(adapter),
            gate: Gate::new(),
        })
    }

    /// Attaches an `AM2C` v1 adapter to a [`ManagedEmbedder`] (supports idle unload/reload).
    pub fn from_managed(embedder: Arc<ManagedEmbedder>, adapter: SecondStageAdapter) -> Result<Self, EmbedError> {
        adapter.verify_weights_hash(&embedder.space().weights_hash)?;
        let expected_dims = embedder.space().dims as usize;
        if adapter.hidden != expected_dims {
            return Err(err(
                "second_stage",
                format!("adapter hidden {} does not match embedder dims {expected_dims}", adapter.hidden),
            ));
        }
        Ok(Self {
            backbone: Backbone::Managed(embedder),
            adapter: Arc::new(adapter),
            gate: Gate::new(),
        })
    }
}

impl SecondStageChecker for GraniteSecondStage {
    fn ready(&self) -> bool {
        match &self.backbone {
            Backbone::Direct(_) => true,
            Backbone::Managed(m) => m.state() == EmbedderState::Ready,
        }
    }

    fn check(&self, pairs: &[(&str, &str)]) -> Result<Vec<f32>, EmbedError> {
        if pairs.is_empty() {
            return Ok(Vec::new());
        }
        match &self.backbone {
            Backbone::Direct(e) => e.score_second_stage(&self.adapter, pairs),
            Backbone::Managed(m) => m.score_second_stage(&self.adapter, pairs),
        }
    }

    fn check_within(&self, pairs: &[(&str, &str)], max_wait: Duration) -> Result<Option<Vec<f32>>, EmbedError> {
        if pairs.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let Some(_guard) = self.gate.try_acquire(max_wait) else {
            return Ok(None);
        };
        self.check(pairs).map(Some)
    }
}

#[cfg(test)]
mod tests;
