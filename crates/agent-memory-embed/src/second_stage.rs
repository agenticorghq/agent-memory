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
mod tests {
    use super::*;

    fn bf16_bytes(vals: &[f32]) -> Vec<u8> {
        vals.iter().flat_map(|v| ((v.to_bits() >> 16) as u16).to_le_bytes()).collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn build_test_adapter(
        hidden: usize,
        inter: usize,
        first_layer: usize,
        num_layers: usize,
        rank: usize,
        targets_mask: u32,
        num_states: usize,
        weights_hash: [u8; 32],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        for v in [
            VERSION,
            hidden as u32,
            inter as u32,
            first_layer as u32,
            num_layers as u32,
            rank as u32,
            targets_mask,
            num_states as u32,
            256u32,
            64u32,
            0u32,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&weights_hash);
        assert_eq!(out.len(), HEADER_LEN);
        let make_weights =
            |n: usize, seed: usize| -> Vec<f32> { (0..n).map(|i| (((i * 29 + seed * 13 + 7) % 89) as f32 - 44.0) / 100.0).collect() };
        for l in 0..num_layers {
            if targets_mask & TARGET_WQKV != 0 {
                out.extend_from_slice(&bf16_bytes(&make_weights(hidden * rank, 1 + l * 8)));
                out.extend_from_slice(&bf16_bytes(&make_weights(rank * 3 * hidden, 2 + l * 8)));
            }
            if targets_mask & TARGET_WO != 0 {
                out.extend_from_slice(&bf16_bytes(&make_weights(hidden * rank, 3 + l * 8)));
                out.extend_from_slice(&bf16_bytes(&make_weights(rank * hidden, 4 + l * 8)));
            }
            if targets_mask & TARGET_WI != 0 {
                out.extend_from_slice(&bf16_bytes(&make_weights(hidden * rank, 5 + l * 8)));
                out.extend_from_slice(&bf16_bytes(&make_weights(rank * 2 * inter, 6 + l * 8)));
            }
            if targets_mask & TARGET_MLP_WO != 0 {
                out.extend_from_slice(&bf16_bytes(&make_weights(inter * rank, 7 + l * 8)));
                out.extend_from_slice(&bf16_bytes(&make_weights(rank * hidden, 8 + l * 8)));
            }
        }
        for _ in 0..(num_states * hidden) {
            out.extend_from_slice(&0.1f32.to_le_bytes());
        }
        out.extend_from_slice(&0.5f32.to_le_bytes());
        out
    }

    #[test]
    fn round_trips_valid_adapter_and_rejects_corrupt_or_mismatched() {
        let hash = *blake3::hash(b"granite-test").as_bytes();
        let bytes = build_test_adapter(8, 16, 2, 2, 4, TARGET_WQKV | TARGET_WO, 2, hash);
        let parsed = SecondStageAdapter::from_bytes(&bytes).expect("valid AM2C adapter");
        assert_eq!(parsed.hidden, 8);
        assert_eq!(parsed.intermediate, 16);
        assert_eq!(parsed.first_layer, 2);
        assert_eq!(parsed.num_layers, 2);
        assert!(parsed.layer(1).is_none());
        assert!(parsed.layer(2).is_some());
        assert!(parsed.layer(4).is_none());
        assert!(parsed.verify_weights_hash(&blake3::hash(b"granite-test").to_hex()).is_ok());
        assert!(parsed.verify_weights_hash(&blake3::hash(b"other-model").to_hex()).is_err());

        // Truncated or trailing bytes must fail closed.
        assert!(SecondStageAdapter::from_bytes(&bytes[..bytes.len() - 4]).is_err());
        let mut extra = bytes.clone();
        extra.push(0);
        assert!(SecondStageAdapter::from_bytes(&extra).is_err());
        // Bad magic must fail closed.
        let mut bad = bytes.clone();
        bad[0] = b'X';
        assert!(SecondStageAdapter::from_bytes(&bad).is_err());

        // Non-finite BF16 LoRA weight (NaN = 0x7fc0) must fail closed.
        let mut nan_lora = bytes.clone();
        nan_lora[HEADER_LEN..HEADER_LEN + 2].copy_from_slice(&0x7fc0u16.to_le_bytes());
        assert!(SecondStageAdapter::from_bytes(&nan_lora).is_err());

        // Non-finite F32 readout weight and bias must fail closed.
        let mut nan_readout = bytes.clone();
        let ro_bias_off = nan_readout.len() - 4;
        nan_readout[ro_bias_off..].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(SecondStageAdapter::from_bytes(&nan_readout).is_err());
        let mut inf_readout = bytes;
        let ro_w_off = inf_readout.len() - 8;
        inf_readout[ro_w_off..ro_w_off + 4].copy_from_slice(&f32::INFINITY.to_le_bytes());
        assert!(SecondStageAdapter::from_bytes(&inf_readout).is_err());
    }

    #[test]
    fn rejects_malformed_huge_header_dims_without_oom() {
        let mut header = Vec::with_capacity(HEADER_LEN);
        header.extend_from_slice(MAGIC);
        for v in [
            VERSION,
            8u32,
            16u32,
            0u32,
            u32::MAX, // huge num_layers in an 80-byte buffer
            4u32,
            TARGET_WQKV,
            2u32,
            256u32,
            64u32,
            0u32,
        ] {
            header.extend_from_slice(&v.to_le_bytes());
        }
        header.extend_from_slice(&[0u8; 32]);
        assert_eq!(header.len(), HEADER_LEN);
        assert!(SecondStageAdapter::from_bytes(&header).is_err());

        // Overflowing hidden*3 must also fail closed.
        header[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        header[20..24].copy_from_slice(&1u32.to_le_bytes());
        assert!(SecondStageAdapter::from_bytes(&header).is_err());
    }

    #[test]
    fn lora_pair_matches_exact_product() {
        // x = [[1, 2]], A = [[1, 0], [0, 1]] (rank 2), B = [[2, 3, 4], [5, 6, 7]]
        // x @ A = [1, 2]; (x @ A) @ B = [12, 15, 18]
        let pair = LoraPair {
            in_dim: 2,
            out_dim: 3,
            rank: 2,
            a: vec![1.0, 0.0, 0.0, 1.0],
            b: vec![2.0, 3.0, 4.0, 5.0, 6.0, 7.0],
        };
        let mut out = vec![10.0, 20.0, 30.0];
        pair.add_to(&[1.0, 2.0], 1, &mut out);
        assert_eq!(out, vec![22.0, 35.0, 48.0]);
    }

    #[test]
    fn lora_pair_glu_slice_matches_full_add_to_across_uneven_and_padded_slices() {
        let (in_dim, inter, rank, tokens) = (6usize, 19usize, 4usize, 3usize);
        let a: Vec<f32> = (0..in_dim * rank).map(|i| (((i * 19 + 5) % 41) as f32 - 20.0) / 30.0).collect();
        let b: Vec<f32> = (0..rank * 2 * inter).map(|i| (((i * 23 + 11) % 53) as f32 - 26.0) / 40.0).collect();
        let x: Vec<f32> = (0..tokens * in_dim).map(|i| (((i * 17 + 3) % 37) as f32 - 18.0) / 25.0).collect();
        let pair = LoraPair {
            in_dim,
            out_dim: 2 * inter,
            rank,
            a,
            b,
        };

        // Reference full [act | gate] output starting from non-zero base values.
        let base: Vec<f32> = (0..tokens * 2 * inter).map(|i| (i as f32) * 0.01 - 0.5).collect();
        let mut expected = base.clone();
        pair.add_to(&x, tokens, &mut expected);

        // Split inter=19 into tile_n=4 blocks (5 blocks -> padded width 20 > inter=19) across of=2, 3, 5.
        let tile_n = 4usize;
        let blocks = inter.div_ceil(tile_n);
        assert!(blocks * tile_n > inter, "must exercise col_start + width > inter tail");

        for of in [2usize, 3, 5] {
            for part in 0..of {
                let b_start = blocks * part / of;
                let b_end = blocks * (part + 1) / of;
                let col_start = b_start * tile_n;
                let width = (b_end - b_start) * tile_n;
                if width == 0 {
                    continue;
                }
                let sentinel = -999.25f32;
                let mut act_slice = vec![sentinel; tokens * width];
                let mut gate_slice = vec![sentinel; tokens * width];
                let valid = width.min(inter.saturating_sub(col_start));
                for t in 0..tokens {
                    for j in 0..valid {
                        act_slice[t * width + j] = base[t * 2 * inter + col_start + j];
                        gate_slice[t * width + j] = base[t * 2 * inter + inter + col_start + j];
                    }
                }
                pair.add_to_glu_slice(&x, tokens, col_start, width, inter, &mut act_slice, &mut gate_slice);
                for t in 0..tokens {
                    for j in 0..valid {
                        let exp_act = expected[t * 2 * inter + col_start + j];
                        let exp_gate = expected[t * 2 * inter + inter + col_start + j];
                        assert!(
                            (act_slice[t * width + j] - exp_act).abs() <= 1e-5,
                            "act mismatch of={of} part={part} t={t} j={j}: got {} vs {}",
                            act_slice[t * width + j],
                            exp_act
                        );
                        assert!(
                            (gate_slice[t * width + j] - exp_gate).abs() <= 1e-5,
                            "gate mismatch of={of} part={part} t={t} j={j}: got {} vs {}",
                            gate_slice[t * width + j],
                            exp_gate
                        );
                    }
                    // Tail lanes past `inter` must remain untouched.
                    for j in valid..width {
                        assert_eq!(act_slice[t * width + j], sentinel);
                        assert_eq!(gate_slice[t * width + j], sentinel);
                    }
                }
            }
        }
    }

    #[test]
    fn synthetic_granite_scores_with_adapter_without_mutating_embeddings() {
        use crate::crew::Crew;
        use crate::granite::{Config, Granite, TOK_EMB};
        use crate::quant::WeightQuant;
        use crate::stfile::StFile;

        let (vocab, h, inter, layers, heads) = (16usize, 8usize, 16usize, 2usize, 2usize);
        let mut tensors: Vec<(String, Vec<usize>, Vec<f32>)> = Vec::new();
        let make = |n: usize, seed: usize| -> Vec<f32> { (0..n).map(|i| (((i * 31 + seed * 17) % 97) as f32 - 48.0) / 200.0).collect() };
        tensors.push((TOK_EMB.into(), vec![vocab, h], make(vocab * h, 1)));
        tensors.push(("embeddings.norm.weight".into(), vec![h], vec![1.0; h]));
        tensors.push(("final_norm.weight".into(), vec![h], vec![1.0; h]));
        for i in 0..layers {
            if i > 0 {
                tensors.push((format!("layers.{i}.attn_norm.weight"), vec![h], vec![1.0; h]));
            }
            tensors.push((format!("layers.{i}.attn.Wqkv.weight"), vec![3 * h, h], make(3 * h * h, 10 + i)));
            tensors.push((format!("layers.{i}.attn.Wo.weight"), vec![h, h], make(h * h, 20 + i)));
            tensors.push((format!("layers.{i}.mlp_norm.weight"), vec![h], vec![1.0; h]));
            tensors.push((format!("layers.{i}.mlp.Wi.weight"), vec![2 * inter, h], make(2 * inter * h, 30 + i)));
            tensors.push((format!("layers.{i}.mlp.Wo.weight"), vec![h, inter], make(h * inter, 40 + i)));
        }

        // Write a minimal safetensors file to temp dir.
        let mut header_map = serde_json::Map::new();
        let mut data = Vec::<u8>::new();
        for (name, shape, vals) in &tensors {
            let start = data.len();
            for v in vals {
                data.extend_from_slice(&v.to_le_bytes());
            }
            let end = data.len();
            header_map.insert(
                name.clone(),
                serde_json::json!({
                    "dtype": "F32",
                    "shape": shape,
                    "data_offsets": [start, end]
                }),
            );
        }
        let header_bytes = serde_json::to_vec(&serde_json::Value::Object(header_map)).unwrap();
        let path = std::env::temp_dir().join(format!("am-granite-s2-{}.safetensors", std::process::id()));
        let mut file_bytes = Vec::with_capacity(8 + header_bytes.len() + data.len());
        file_bytes.extend_from_slice(&(header_bytes.len() as u64).to_le_bytes());
        file_bytes.extend_from_slice(&header_bytes);
        file_bytes.extend_from_slice(&data);
        std::fs::write(&path, &file_bytes).unwrap();

        let st = Arc::new(StFile::open(&path).unwrap());
        let cfg = Config {
            vocab_size: vocab,
            hidden_size: h,
            num_hidden_layers: layers,
            num_attention_heads: heads,
            intermediate_size: inter,
            norm_eps: 1e-5,
            global_attn_every_n_layers: 1,
            global_rope_theta: 10_000.0,
            local_attention: 128,
            local_rope_theta: 10_000.0,
            hidden_activation: "silu".into(),
            pad_token_id: 0,
            biases: false,
        };
        let granite = Arc::new(Granite::load(st, &cfg, 64, WeightQuant::Bf16).unwrap());
        let crew = Crew::alone();
        let seqs: [&[u32]; 2] = [&[1, 3, 4, 2, 5, 2], &[1, 6, 2, 7, 8, 9, 2]];

        let emb_before = granite.embed_batch(&seqs, &crew).unwrap();
        let hash = *blake3::hash(&file_bytes).as_bytes();
        let adapter_attn = Arc::new(
            SecondStageAdapter::from_bytes(&build_test_adapter(h, inter, 0, layers, 4, TARGET_WQKV | TARGET_WO, 2, hash)).unwrap(),
        );
        let scores_attn = granite.score_batch_with_adapter(&seqs, &adapter_attn, &crew).unwrap();
        assert_eq!(scores_attn.len(), 2);
        assert!(scores_attn.iter().all(|s| s.is_finite() && (0.0..=1.0).contains(s)));

        // Also test full targets (wqkv + wo + wi + mlp_wo).
        let adapter_all = Arc::new(
            SecondStageAdapter::from_bytes(&build_test_adapter(
                h,
                inter,
                0,
                layers,
                4,
                TARGET_WQKV | TARGET_WO | TARGET_WI | TARGET_MLP_WO,
                2,
                hash,
            ))
            .unwrap(),
        );
        let scores_all = granite.score_batch_with_adapter(&seqs, &adapter_all, &crew).unwrap();
        assert_eq!(scores_all.len(), 2);
        assert!(scores_all.iter().all(|s| s.is_finite() && (0.0..=1.0).contains(s)));

        // Multi-threaded Crew must match single-threaded scores for --targets all (including wi).
        let mt_crew = Crew::new(4, "s2-mt").unwrap();
        let scores_all_mt = granite.score_batch_with_adapter(&seqs, &adapter_all, &mt_crew).unwrap();
        assert_eq!(scores_all_mt.len(), scores_all.len());
        for (a, b) in scores_all.iter().zip(&scores_all_mt) {
            assert!((a - b).abs() <= 1e-5, "single-thread {a} vs multi-thread {b}");
        }

        // Shared embedding weights must remain bit-identical after adapted passes.
        let emb_after = granite.embed_batch(&seqs, &crew).unwrap();
        assert_eq!(emb_before, emb_after);

        // Startup dimension validation rejects mismatched hidden, intermediate, layer range, and num_states.
        let bad_hidden = SecondStageAdapter::from_bytes(&build_test_adapter(h + 2, inter, 0, layers, 4, TARGET_WO, 2, hash)).unwrap();
        assert!(granite.validate_adapter(&bad_hidden).is_err());
        let bad_inter = SecondStageAdapter::from_bytes(&build_test_adapter(h, inter + 2, 0, layers, 4, TARGET_WO, 2, hash)).unwrap();
        assert!(granite.validate_adapter(&bad_inter).is_err());
        let bad_layers = SecondStageAdapter::from_bytes(&build_test_adapter(h, inter, 1, layers, 4, TARGET_WO, 2, hash)).unwrap();
        assert!(granite.validate_adapter(&bad_layers).is_err());
        let bad_states = SecondStageAdapter::from_bytes(&build_test_adapter(h, inter, 0, layers, 4, TARGET_WO, layers + 1, hash)).unwrap();
        assert!(granite.validate_adapter(&bad_states).is_err());

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn synthetic_granite_multithread_wi_lora_splits_and_matches_single_thread() {
        use crate::crew::Crew;
        use crate::granite::{Config, Granite, TOK_EMB};
        use crate::quant::WeightQuant;
        use crate::stfile::StFile;

        // Dimensions chosen so 2 * total_tokens * inter * h > PARALLEL_THRESHOLD (750_000),
        // forcing `wi_act.parts(2 * s.count, 4) > 1` on Crew::new(4).
        let (vocab, h, inter, layers, heads) = (32usize, 64usize, 256usize, 2usize, 4usize);
        let mut tensors: Vec<(String, Vec<usize>, Vec<f32>)> = Vec::new();
        let make = |n: usize, seed: usize| -> Vec<f32> { (0..n).map(|i| (((i * 31 + seed * 17) % 97) as f32 - 48.0) / 200.0).collect() };
        tensors.push((TOK_EMB.into(), vec![vocab, h], make(vocab * h, 1)));
        tensors.push(("embeddings.norm.weight".into(), vec![h], vec![1.0; h]));
        tensors.push(("final_norm.weight".into(), vec![h], vec![1.0; h]));
        for i in 0..layers {
            if i > 0 {
                tensors.push((format!("layers.{i}.attn_norm.weight"), vec![h], vec![1.0; h]));
            }
            tensors.push((format!("layers.{i}.attn.Wqkv.weight"), vec![3 * h, h], make(3 * h * h, 10 + i)));
            tensors.push((format!("layers.{i}.attn.Wo.weight"), vec![h, h], make(h * h, 20 + i)));
            tensors.push((format!("layers.{i}.mlp_norm.weight"), vec![h], vec![1.0; h]));
            tensors.push((format!("layers.{i}.mlp.Wi.weight"), vec![2 * inter, h], make(2 * inter * h, 30 + i)));
            tensors.push((format!("layers.{i}.mlp.Wo.weight"), vec![h, inter], make(h * inter, 40 + i)));
        }

        let mut header_map = serde_json::Map::new();
        let mut data = Vec::<u8>::new();
        for (name, shape, vals) in &tensors {
            let start = data.len();
            for v in vals {
                data.extend_from_slice(&v.to_le_bytes());
            }
            let end = data.len();
            header_map.insert(
                name.clone(),
                serde_json::json!({
                    "dtype": "F32",
                    "shape": shape,
                    "data_offsets": [start, end]
                }),
            );
        }
        let header_bytes = serde_json::to_vec(&serde_json::Value::Object(header_map)).unwrap();
        let path = std::env::temp_dir().join(format!("am-granite-s2-mt-{}.safetensors", std::process::id()));
        let mut file_bytes = Vec::with_capacity(8 + header_bytes.len() + data.len());
        file_bytes.extend_from_slice(&(header_bytes.len() as u64).to_le_bytes());
        file_bytes.extend_from_slice(&header_bytes);
        file_bytes.extend_from_slice(&data);
        std::fs::write(&path, &file_bytes).unwrap();

        let st = Arc::new(StFile::open(&path).unwrap());
        let cfg = Config {
            vocab_size: vocab,
            hidden_size: h,
            num_hidden_layers: layers,
            num_attention_heads: heads,
            intermediate_size: inter,
            norm_eps: 1e-5,
            global_attn_every_n_layers: 1,
            global_rope_theta: 10_000.0,
            local_attention: 128,
            local_rope_theta: 10_000.0,
            hidden_activation: "silu".into(),
            pad_token_id: 0,
            biases: false,
        };
        let granite = Arc::new(Granite::load(st, &cfg, 64, WeightQuant::Bf16).unwrap());
        let seq1: Vec<u32> = (0..50).map(|i| ((i * 7 + 1) % (vocab - 2) + 1) as u32).collect();
        let seq2: Vec<u32> = (0..50).map(|i| ((i * 11 + 3) % (vocab - 2) + 1) as u32).collect();
        let seqs: [&[u32]; 2] = [&seq1, &seq2];
        let total_tokens = seq1.len() + seq2.len();

        // Must actually split `wi` across multiple Crew parts (not degenerate `of == 1`).
        assert!(
            granite.wi_parts(total_tokens, 4) > 1,
            "expected wi_act.parts(2 * {total_tokens}, 4) > 1"
        );

        let hash = *blake3::hash(&file_bytes).as_bytes();
        let adapter_all = Arc::new(
            SecondStageAdapter::from_bytes(&build_test_adapter(
                h,
                inter,
                0,
                layers,
                4,
                TARGET_WQKV | TARGET_WO | TARGET_WI | TARGET_MLP_WO,
                2,
                hash,
            ))
            .unwrap(),
        );
        let st_scores = granite.score_batch_with_adapter(&seqs, &adapter_all, &Crew::alone()).unwrap();
        let mt_crew = Crew::new(4, "s2-wi-mt").unwrap();
        let mt_scores = granite.score_batch_with_adapter(&seqs, &adapter_all, &mt_crew).unwrap();
        assert_eq!(st_scores.len(), mt_scores.len());
        for (a, b) in st_scores.iter().zip(&mt_scores) {
            assert!((a - b).abs() <= 1e-5, "single-thread {a} vs multi-thread {b}");
        }

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn trained_granite_r2_adapter_loads_and_matches_manifest_when_present() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../artifacts/second_stage_granite_r2.bin");
        if !path.is_file() {
            return;
        }
        let adapter = SecondStageAdapter::load_file(&path).expect("trained AM2C adapter must parse cleanly");
        assert_eq!(adapter.hidden, 384);
        assert_eq!(adapter.intermediate, 1536);
        assert_eq!(adapter.first_layer, 0);
        assert_eq!(adapter.num_layers, 12);
        assert_eq!(adapter.rank, 16);
        assert!(
            adapter.targets_mask == (TARGET_WQKV | TARGET_WO)
                || adapter.targets_mask == (TARGET_WQKV | TARGET_WO | TARGET_WI | TARGET_MLP_WO),
            "unexpected targets_mask: {}",
            adapter.targets_mask
        );
        assert_eq!(adapter.num_states, 3);
        assert_eq!(adapter.max_tokens, 256);
        assert_eq!(adapter.query_max_tokens, 64);

        let expected_hex = crate::manifest::GRANITE_R2
            .files
            .iter()
            .find(|f| f.name == crate::manifest::WEIGHTS)
            .expect("GRANITE_R2 weights entry")
            .blake3;
        let actual_hex: String = adapter.weights_blake3.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(actual_hex, expected_hex, "adapter weights_blake3 must match pinned GRANITE_R2");
    }
}
