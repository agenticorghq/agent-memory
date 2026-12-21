//! Output-vectorized SIMD matrix projections over pre-packed BF16-pair / F32 weights.
//!
//! Every architecture uses `NH = 1` (`tile_n = 2 * S::F32_LANES`):
//! - AVX-512 (`F32_LANES = 16`): `tile_n = 32`, `MR = 12` (24 ZMM accs + 2 weight vecs)
//! - AVX2    (`F32_LANES = 8`):  `tile_n = 16`, `MR = 6`  (12 YMM accs + 2 weight vecs)
//! - NEON    (`F32_LANES = 4`):  `tile_n = 8`,  `MR = 12` (24 V-reg accs + 2 weight vecs)
//!
//! For BF16 checkpoints, two BF16 weights `(out[j], out[j + half])` are packed into one `u32`
//! `(hi << 16) | lo`. Each `k` step loads ONE SIMD `u32s` vector, widens it into `whi` and `wlo`
//! via one bitwise AND (`0xFFFF_0000`) and one 16-bit shift left, and executes `2 * MR` FMAs
//! against a contiguous pre-packed activation panel `x_pack: [depth, MR]` (zero strided loads,
//! zero bounds checks, zero stack spills, and `tile` stays L1-hot across all token panels).

use pulp::{Arch, Simd, WithSimd};

/// Minimum multiply-adds before splitting output tiles across the 2-thread query pool.
const PARALLEL_THRESHOLD: usize = 1_500_000;

#[derive(Clone, Copy)]
pub(super) enum Act {
    Silu,
    GeluErf,
}

impl Act {
    #[inline(always)]
    fn apply(self, x: f32) -> f32 {
        match self {
            Self::Silu => x / (1.0 + (-x).exp()),
            Self::GeluErf => 0.5 * x * (1.0 + erff_approx(x * std::f32::consts::FRAC_1_SQRT_2)),
        }
    }
}

/// Abramowitz & Stegun 7.1.26 (`|err| <= 1.5e-7`).
#[inline(always)]
pub(crate) fn erff_approx(x: f32) -> f32 {
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let a = x.abs();
    let t = 1.0 / (1.0 + 0.3275911 * a);
    let poly = t * (0.254829592 + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))));
    sign * (1.0 - poly * (-a * a).exp())
}

struct QueryLanes;
impl WithSimd for QueryLanes {
    type Output = usize;
    #[inline(always)]
    fn with_simd<S: Simd>(self, _simd: S) -> usize {
        S::F32_LANES
    }
}

/// Runtime-dispatched SIMD f32 lane width (`16` AVX-512, `8` AVX2+FMA, `4` NEON, `1` scalar).
pub fn simd_f32_lanes() -> usize {
    Arch::new().dispatch(QueryLanes)
}

/// Preferred output tile width (`2 * F32_LANES`: 32 on AVX-512, 16 on AVX2, 8 on NEON/scalar).
pub(super) fn preferred_tile_n() -> usize {
    match simd_f32_lanes() {
        16 => 32,
        8 => 16,
        _ => 8,
    }
}

/// Preferred max token panel `MR` for packing `x` once per matmul.
#[inline(always)]
fn preferred_mr() -> usize {
    match Arch::new().dispatch(QueryLanes) {
        16 | 4 => 12,
        8 => 6,
        _ => 4,
    }
}

/// Pre-packed linear weight matrix (`tile_n = 2 * F32_LANES`).
/// - `Bf16Pairs`: `[outputs / tile_n, depth, tile_n / 2]` of `u32`, word `j` = `(hi << 16) | lo`.
/// - `F32`: `[outputs / tile_n, depth, tile_n]` of `f32`.
pub(crate) enum PackedWeight {
    Bf16Pairs {
        data: Vec<u32>,
        outputs: usize,
        depth: usize,
        tile_n: usize,
    },
    F32 {
        data: Vec<f32>,
        outputs: usize,
        depth: usize,
        tile_n: usize,
    },
}

/// Reusable pre-packed activations (`[panel_offsets, depth, panel_mr]`) shared across threads
/// without per-block repacking or strided cache-line misses.
pub(crate) struct PackedInput {
    buf: Vec<f32>,
    panels: Vec<(usize, usize, usize)>, // (token_start, mr, buf_offset)
}

impl PackedInput {
    pub(crate) fn new() -> Self {
        Self {
            buf: Vec::new(),
            panels: Vec::new(),
        }
    }

    pub(super) fn pack(&mut self, x: &[f32], tokens: usize, depth: usize) {
        let max_mr = preferred_mr();
        self.buf.clear();
        self.buf.reserve(tokens * depth);
        self.panels.clear();
        let mut t = 0usize;
        while t < tokens {
            let rem = tokens - t;
            let mr = if max_mr >= 12 && rem >= 12 {
                12
            } else if max_mr >= 8 && rem >= 8 {
                8
            } else if max_mr >= 6 && rem >= 6 {
                6
            } else if rem >= 4 {
                4
            } else if rem >= 2 {
                2
            } else {
                1
            };
            let off = self.buf.len();
            self.panels.push((t, mr, off));
            if mr == 1 {
                self.buf.extend_from_slice(&x[t * depth..(t + 1) * depth]);
            } else {
                let start = self.buf.len();
                self.buf.resize(start + depth * mr, 0.0);
                let dst = &mut self.buf[start..];
                for r in 0..mr {
                    let row = &x[(t + r) * depth..(t + r + 1) * depth];
                    for (k, &val) in row.iter().enumerate() {
                        dst[k * mr + r] = val;
                    }
                }
            }
            t += mr;
        }
    }
}

impl PackedWeight {
    pub(super) fn from_bf16_le_bytes(raw: &[u8], outputs: usize, depth: usize) -> Self {
        let pref = preferred_tile_n();
        let tile_n = if outputs % pref == 0 {
            pref
        } else if outputs % 16 == 0 {
            16
        } else {
            8
        };
        Self::from_bf16_le_bytes_tiled(raw, outputs, depth, tile_n)
    }

    pub(super) fn from_bf16_le_bytes_tiled(raw: &[u8], outputs: usize, depth: usize, tile_n: usize) -> Self {
        assert!(matches!(tile_n, 8 | 16 | 32));
        assert_eq!(outputs % tile_n, 0, "outputs {outputs} must be a multiple of {tile_n}");
        assert_eq!(raw.len(), outputs * depth * 2);
        let half = tile_n / 2;
        let blocks = outputs / tile_n;
        let row_bytes = depth * 2;
        let mut data = vec![0u32; blocks * depth * half];
        for b in 0..blocks {
            let block_dst = &mut data[b * depth * half..(b + 1) * depth * half];
            // Write cache-friendly k-chunks (64) to avoid strided write misses during load.
            let mut k0 = 0usize;
            while k0 < depth {
                let k1 = (k0 + 64).min(depth);
                for j in 0..half {
                    let hi_row = &raw[(b * tile_n + j) * row_bytes + k0 * 2..(b * tile_n + j) * row_bytes + k1 * 2];
                    let lo_row = &raw[(b * tile_n + half + j) * row_bytes + k0 * 2..(b * tile_n + half + j) * row_bytes + k1 * 2];
                    for (dk, (hb, lb)) in hi_row.chunks_exact(2).zip(lo_row.chunks_exact(2)).enumerate() {
                        let hi = u32::from(u16::from_le_bytes([hb[0], hb[1]]));
                        let lo = u32::from(u16::from_le_bytes([lb[0], lb[1]]));
                        block_dst[(k0 + dk) * half + j] = (hi << 16) | lo;
                    }
                }
                k0 = k1;
            }
        }
        Self::Bf16Pairs {
            data,
            outputs,
            depth,
            tile_n,
        }
    }

    pub(crate) fn from_f32_rows(raw: &[f32], outputs: usize, depth: usize) -> Self {
        let pref = preferred_tile_n();
        let tile_n = if outputs % pref == 0 {
            pref
        } else if outputs % 16 == 0 {
            16
        } else {
            8
        };
        assert_eq!(outputs % tile_n, 0, "outputs {outputs} must be a multiple of {tile_n}");
        assert_eq!(raw.len(), outputs * depth);
        let blocks = outputs / tile_n;
        let mut data = vec![0.0f32; outputs * depth];
        for b in 0..blocks {
            let block_dst = &mut data[b * depth * tile_n..(b + 1) * depth * tile_n];
            let mut k0 = 0usize;
            while k0 < depth {
                let k1 = (k0 + 64).min(depth);
                for j in 0..tile_n {
                    let row = &raw[(b * tile_n + j) * depth + k0..(b * tile_n + j) * depth + k1];
                    for (dk, &val) in row.iter().enumerate() {
                        block_dst[(k0 + dk) * tile_n + j] = val;
                    }
                }
                k0 = k1;
            }
        }
        Self::F32 {
            data,
            outputs,
            depth,
            tile_n,
        }
    }

    pub(super) fn outputs(&self) -> usize {
        match self {
            Self::Bf16Pairs { outputs, .. } | Self::F32 { outputs, .. } => *outputs,
        }
    }

    pub(super) fn depth(&self) -> usize {
        match self {
            Self::Bf16Pairs { depth, .. } | Self::F32 { depth, .. } => *depth,
        }
    }

    pub(super) fn tile_n(&self) -> usize {
        match self {
            Self::Bf16Pairs { tile_n, .. } | Self::F32 { tile_n, .. } => *tile_n,
        }
    }

    pub(super) fn blocks(&self) -> usize {
        self.outputs() / self.tile_n()
    }

    /// Single-threaded SIMD matmul (zero nested rayon splitting or scratch allocation), ideal when
    /// outer callers already parallelize across batch items.
    pub(crate) fn matmul_single(&self, x: &[f32], tokens: usize, y: &mut [f32], add: bool, xp: &mut PackedInput) {
        let outputs = self.outputs();
        let depth = self.depth();
        debug_assert_eq!(x.len(), tokens * depth);
        debug_assert_eq!(y.len(), tokens * outputs);
        xp.pack(x, tokens, depth);
        self.run_block_range_packed(xp, 0..self.blocks(), y, outputs, add);
    }

    /// Computes `y = x * W^T` (or `y += x * W^T` when `add == true`) for `x: [tokens, depth]`
    /// and `y: [tokens, outputs]`. Packs `x` once into `xp`.
    pub(crate) fn matmul(&self, x: &[f32], tokens: usize, y: &mut [f32], add: bool, xp: &mut PackedInput, scratch: &mut Vec<f32>) {
        let outputs = self.outputs();
        let depth = self.depth();
        let tile_n = self.tile_n();
        debug_assert_eq!(x.len(), tokens * depth);
        debug_assert_eq!(y.len(), tokens * outputs);
        xp.pack(x, tokens, depth);
        let blocks = self.blocks();
        let work = tokens * outputs * depth;
        if blocks >= 2 && work >= PARALLEL_THRESHOLD && rayon::current_num_threads() > 1 {
            let mid_blocks = blocks / 2;
            let mid_out = mid_blocks * tile_n;
            let rest_out = outputs - mid_out;
            scratch.resize(tokens * outputs, 0.0);
            let (y0, y1) = scratch.split_at_mut(tokens * mid_out);
            let xp_ref: &PackedInput = xp;
            rayon::join(
                || self.run_block_range_packed(xp_ref, 0..mid_blocks, y0, mid_out, false),
                || self.run_block_range_packed(xp_ref, mid_blocks..blocks, y1, rest_out, false),
            );
            if add {
                for t in 0..tokens {
                    let dst = &mut y[t * outputs..(t + 1) * outputs];
                    for (d, &v) in dst[..mid_out].iter_mut().zip(&y0[t * mid_out..(t + 1) * mid_out]) {
                        *d += v;
                    }
                    for (d, &v) in dst[mid_out..].iter_mut().zip(&y1[t * rest_out..(t + 1) * rest_out]) {
                        *d += v;
                    }
                }
            } else {
                for t in 0..tokens {
                    let dst = &mut y[t * outputs..(t + 1) * outputs];
                    dst[..mid_out].copy_from_slice(&y0[t * mid_out..(t + 1) * mid_out]);
                    dst[mid_out..].copy_from_slice(&y1[t * rest_out..(t + 1) * rest_out]);
                }
            }
        } else {
            self.run_block_range_packed(xp, 0..blocks, y, outputs, add);
        }
    }

    /// Computes a contiguous subset of output tiles into `y` (`[tokens, y_stride]`) from a
    /// pre-packed input.
    pub(super) fn run_block_range_packed(
        &self,
        xp: &PackedInput,
        blocks: std::ops::Range<usize>,
        y: &mut [f32],
        y_stride: usize,
        add: bool,
    ) {
        let arch = Arch::new();
        match self {
            Self::Bf16Pairs { data, depth, tile_n, .. } => {
                let half = *tile_n / 2;
                let stride = *depth * half;
                let tiles = &data[blocks.start * stride..blocks.end * stride];
                arch.dispatch(Bf16PairsMatmul {
                    xp,
                    tiles,
                    depth: *depth,
                    blocks: blocks.len(),
                    tile_n: *tile_n,
                    y,
                    y_stride,
                    add,
                });
            }
            Self::F32 { data, depth, tile_n, .. } => {
                let stride = *depth * *tile_n;
                let tiles = &data[blocks.start * stride..blocks.end * stride];
                arch.dispatch(F32Matmul {
                    xp,
                    tiles,
                    depth: *depth,
                    blocks: blocks.len(),
                    tile_n: *tile_n,
                    y,
                    y_stride,
                    add,
                });
            }
        }
    }
}

/// Computes `mid = act(x * W_act^T) * (x * W_gate^T)` packing `x` ONCE and fusing each tile
/// (`tile_n` columns) in L1 cache so the gate projection never spills to L2/RAM.
#[allow(clippy::too_many_arguments)]
pub(super) fn fused_glu(
    x: &[f32],
    tokens: usize,
    wi_act: &PackedWeight,
    wi_gate: &PackedWeight,
    act: Act,
    mid: &mut [f32],
    xp: &mut PackedInput,
    scratch: &mut Vec<f32>,
) {
    let inter = wi_act.outputs();
    let depth = wi_act.depth();
    let tile_n = wi_act.tile_n();
    debug_assert_eq!(inter, wi_gate.outputs());
    debug_assert_eq!(tile_n, wi_gate.tile_n());
    debug_assert_eq!(mid.len(), tokens * inter);
    xp.pack(x, tokens, depth);
    let blocks = wi_act.blocks();
    let work = tokens * inter * depth * 2;
    if blocks >= 2 && work >= PARALLEL_THRESHOLD && rayon::current_num_threads() > 1 {
        let mid_blocks = blocks / 2;
        let mid_out = mid_blocks * tile_n;
        let rest_out = inter - mid_out;
        scratch.resize(tokens * inter, 0.0);
        let (y0, y1) = scratch.split_at_mut(tokens * mid_out);
        let xp_ref: &PackedInput = xp;
        rayon::join(
            || run_fused_glu_range(xp_ref, tokens, wi_act, wi_gate, 0..mid_blocks, act, y0, mid_out),
            || run_fused_glu_range(xp_ref, tokens, wi_act, wi_gate, mid_blocks..blocks, act, y1, rest_out),
        );
        for t in 0..tokens {
            let dst = &mut mid[t * inter..(t + 1) * inter];
            dst[..mid_out].copy_from_slice(&y0[t * mid_out..(t + 1) * mid_out]);
            dst[mid_out..].copy_from_slice(&y1[t * rest_out..(t + 1) * rest_out]);
        }
    } else {
        run_fused_glu_range(xp, tokens, wi_act, wi_gate, 0..blocks, act, mid, inter);
    }
}

#[allow(clippy::too_many_arguments)]
fn run_fused_glu_range(
    xp: &PackedInput,
    tokens: usize,
    wi_act: &PackedWeight,
    wi_gate: &PackedWeight,
    blocks: std::ops::Range<usize>,
    act: Act,
    out: &mut [f32],
    out_stride: usize,
) {
    let tile_n = wi_act.tile_n();
    let mut a_buf = vec![0.0f32; tokens * tile_n];
    let mut g_buf = vec![0.0f32; tokens * tile_n];
    for (idx, b) in blocks.enumerate() {
        wi_act.run_block_range_packed(xp, b..(b + 1), &mut a_buf, tile_n, false);
        wi_gate.run_block_range_packed(xp, b..(b + 1), &mut g_buf, tile_n, false);
        let col = idx * tile_n;
        for t in 0..tokens {
            let dst = &mut out[t * out_stride + col..t * out_stride + col + tile_n];
            let a_row = &a_buf[t * tile_n..(t + 1) * tile_n];
            let g_row = &g_buf[t * tile_n..(t + 1) * tile_n];
            for j in 0..tile_n {
                dst[j] = act.apply(a_row[j]) * g_row[j];
            }
        }
    }
}

struct Bf16PairsMatmul<'a> {
    xp: &'a PackedInput,
    tiles: &'a [u32],
    depth: usize,
    blocks: usize,
    tile_n: usize,
    y: &'a mut [f32],
    y_stride: usize,
    add: bool,
}

impl WithSimd for Bf16PairsMatmul<'_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, simd: S) {
        if self.tile_n == 2 * S::F32_LANES && S::F32_LANES >= 4 {
            match S::F32_LANES {
                16 => dispatch_bf16_pairs::<32, S>(simd, self),
                8 => dispatch_bf16_pairs::<16, S>(simd, self),
                4 => dispatch_bf16_pairs::<8, S>(simd, self),
                _ => bf16_pairs_scalar(self),
            }
        } else {
            bf16_pairs_scalar(self);
        }
    }
}

#[inline(always)]
fn dispatch_bf16_pairs<const TN: usize, S: Simd>(simd: S, m: Bf16PairsMatmul<'_>) {
    let Bf16PairsMatmul {
        xp,
        tiles,
        depth,
        blocks,
        y,
        y_stride,
        add,
        ..
    } = m;
    let half = TN / 2;
    let tile_len = depth * half;
    for b in 0..blocks {
        let tile = &tiles[b * tile_len..(b + 1) * tile_len];
        let (tile_v, _) = S::as_simd_u32s(tile);
        let tile_v = &tile_v[..depth];
        let col = b * TN;
        for &(t, mr, off) in &xp.panels {
            let x_panel = &xp.buf[off..off + depth * mr];
            let y_base = &mut y[t * y_stride..];
            match mr {
                12 => bf16_pairs_micro::<TN, 12, S>(simd, x_panel, tile_v, y_base, y_stride, col, add),
                8 => bf16_pairs_micro::<TN, 8, S>(simd, x_panel, tile_v, y_base, y_stride, col, add),
                6 => bf16_pairs_micro::<TN, 6, S>(simd, x_panel, tile_v, y_base, y_stride, col, add),
                4 => bf16_pairs_micro::<TN, 4, S>(simd, x_panel, tile_v, y_base, y_stride, col, add),
                2 => bf16_pairs_micro::<TN, 2, S>(simd, x_panel, tile_v, y_base, y_stride, col, add),
                _ => bf16_pairs_micro::<TN, 1, S>(simd, x_panel, tile_v, y_base, y_stride, col, add),
            }
        }
    }
}

/// `NH = 1` packed-activation microkernel: 1 SIMD load + 2 unpack ops (`and`, `shl`) + `2 * MR` FMAs
/// per `k` step, zero bounds checks via `.zip()`, zero strided loads.
#[inline(always)]
fn bf16_pairs_micro<const TN: usize, const MR: usize, S: Simd>(
    simd: S,
    x_panel: &[f32],
    tile_v: &[S::u32s],
    y: &mut [f32],
    y_stride: usize,
    col: usize,
    add: bool,
) {
    let zero = simd.splat_f32s(0.0);
    let mut acc_hi = [zero; MR];
    let mut acc_lo = [zero; MR];
    let mask_hi = simd.splat_u32s(0xFFFF_0000);
    let sh16 = simd.splat_u32s(16);
    for (&pv, xk) in tile_v.iter().zip(x_panel.chunks_exact(MR)) {
        let whi = simd.transmute_f32s_u32s(simd.and_u32s(pv, mask_hi));
        let wlo = simd.transmute_f32s_u32s(simd.wrapping_dyn_shl_u32s(pv, sh16));
        for r in 0..MR {
            let xr = simd.splat_f32s(xk[r]);
            acc_hi[r] = simd.mul_add_f32s(xr, whi, acc_hi[r]);
            acc_lo[r] = simd.mul_add_f32s(xr, wlo, acc_lo[r]);
        }
    }
    let half = TN / 2;
    for r in 0..MR {
        let dst = &mut y[r * y_stride + col..r * y_stride + col + TN];
        let (dst_hi, dst_lo) = dst.split_at_mut(half);
        let dhi = S::as_mut_simd_f32s(dst_hi).0;
        let dlo = S::as_mut_simd_f32s(dst_lo).0;
        if add {
            dhi[0] = simd.add_f32s(dhi[0], acc_hi[r]);
            dlo[0] = simd.add_f32s(dlo[0], acc_lo[r]);
        } else {
            dhi[0] = acc_hi[r];
            dlo[0] = acc_lo[r];
        }
    }
}

fn bf16_pairs_scalar(m: Bf16PairsMatmul<'_>) {
    let half = m.tile_n / 2;
    let tile_len = m.depth * half;
    for b in 0..m.blocks {
        let tile = &m.tiles[b * tile_len..(b + 1) * tile_len];
        let col = b * m.tile_n;
        for &(t0, mr, off) in &m.xp.panels {
            let x_panel = &m.xp.buf[off..off + m.depth * mr];
            for r in 0..mr {
                let mut sum = [0.0f32; 32];
                for (pk, xk) in tile.chunks_exact(half).zip(x_panel.chunks_exact(mr)) {
                    let xv = xk[r];
                    for j in 0..half {
                        let word = pk[j];
                        let w_hi = f32::from_bits(word & 0xFFFF_0000);
                        let w_lo = f32::from_bits(word << 16);
                        sum[j] = xv.mul_add(w_hi, sum[j]);
                        sum[half + j] = xv.mul_add(w_lo, sum[half + j]);
                    }
                }
                let dst = &mut m.y[(t0 + r) * m.y_stride + col..(t0 + r) * m.y_stride + col + m.tile_n];
                if m.add {
                    for (d, &s) in dst.iter_mut().zip(&sum[..m.tile_n]) {
                        *d += s;
                    }
                } else {
                    dst.copy_from_slice(&sum[..m.tile_n]);
                }
            }
        }
    }
}

struct F32Matmul<'a> {
    xp: &'a PackedInput,
    tiles: &'a [f32],
    depth: usize,
    blocks: usize,
    tile_n: usize,
    y: &'a mut [f32],
    y_stride: usize,
    add: bool,
}

impl WithSimd for F32Matmul<'_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, simd: S) {
        if self.tile_n == 2 * S::F32_LANES && S::F32_LANES >= 4 {
            match S::F32_LANES {
                16 => dispatch_f32::<32, S>(simd, self),
                8 => dispatch_f32::<16, S>(simd, self),
                4 => dispatch_f32::<8, S>(simd, self),
                _ => f32_scalar(self),
            }
        } else {
            f32_scalar(self);
        }
    }
}

#[inline(always)]
fn dispatch_f32<const TN: usize, S: Simd>(simd: S, m: F32Matmul<'_>) {
    let F32Matmul {
        xp,
        tiles,
        depth,
        blocks,
        y,
        y_stride,
        add,
        ..
    } = m;
    let tile_len = depth * TN;
    for b in 0..blocks {
        let tile = &tiles[b * tile_len..(b + 1) * tile_len];
        let (tile_v, _) = S::as_simd_f32s(tile);
        let tile_v = &tile_v[..depth * 2];
        let col = b * TN;
        for &(t, mr, off) in &xp.panels {
            let x_panel = &xp.buf[off..off + depth * mr];
            let y_base = &mut y[t * y_stride..];
            match mr {
                12 => f32_micro::<TN, 12, S>(simd, x_panel, tile_v, y_base, y_stride, col, add),
                8 => f32_micro::<TN, 8, S>(simd, x_panel, tile_v, y_base, y_stride, col, add),
                6 => f32_micro::<TN, 6, S>(simd, x_panel, tile_v, y_base, y_stride, col, add),
                4 => f32_micro::<TN, 4, S>(simd, x_panel, tile_v, y_base, y_stride, col, add),
                2 => f32_micro::<TN, 2, S>(simd, x_panel, tile_v, y_base, y_stride, col, add),
                _ => f32_micro::<TN, 1, S>(simd, x_panel, tile_v, y_base, y_stride, col, add),
            }
        }
    }
}

#[inline(always)]
fn f32_micro<const TN: usize, const MR: usize, S: Simd>(
    simd: S,
    x_panel: &[f32],
    tile_v: &[S::f32s],
    y: &mut [f32],
    y_stride: usize,
    col: usize,
    add: bool,
) {
    let zero = simd.splat_f32s(0.0);
    let mut acc0 = [zero; MR];
    let mut acc1 = [zero; MR];
    for (w, xk) in tile_v.chunks_exact(2).zip(x_panel.chunks_exact(MR)) {
        let w0 = w[0];
        let w1 = w[1];
        for r in 0..MR {
            let xr = simd.splat_f32s(xk[r]);
            acc0[r] = simd.mul_add_f32s(xr, w0, acc0[r]);
            acc1[r] = simd.mul_add_f32s(xr, w1, acc1[r]);
        }
    }
    for r in 0..MR {
        let dst = &mut y[r * y_stride + col..r * y_stride + col + TN];
        let dst_v = S::as_mut_simd_f32s(dst).0;
        if add {
            dst_v[0] = simd.add_f32s(dst_v[0], acc0[r]);
            dst_v[1] = simd.add_f32s(dst_v[1], acc1[r]);
        } else {
            dst_v[0] = acc0[r];
            dst_v[1] = acc1[r];
        }
    }
}

fn f32_scalar(m: F32Matmul<'_>) {
    let tile_len = m.depth * m.tile_n;
    for b in 0..m.blocks {
        let tile = &m.tiles[b * tile_len..(b + 1) * tile_len];
        let col = b * m.tile_n;
        for &(t0, mr, off) in &m.xp.panels {
            let x_panel = &m.xp.buf[off..off + m.depth * mr];
            for r in 0..mr {
                let mut sum = [0.0f32; 32];
                for (wk, xk) in tile.chunks_exact(m.tile_n).zip(x_panel.chunks_exact(mr)) {
                    let xv = xk[r];
                    for j in 0..m.tile_n {
                        sum[j] = xv.mul_add(wk[j], sum[j]);
                    }
                }
                let dst = &mut m.y[(t0 + r) * m.y_stride + col..(t0 + r) * m.y_stride + col + m.tile_n];
                if m.add {
                    for (d, &s) in dst.iter_mut().zip(&sum[..m.tile_n]) {
                        *d += s;
                    }
                } else {
                    dst.copy_from_slice(&sum[..m.tile_n]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bf16_values(n: usize, mut state: u32) -> (Vec<u8>, Vec<f32>) {
        let mut raw = Vec::with_capacity(n * 2);
        let mut f32s = Vec::with_capacity(n);
        for _ in 0..n {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let v = ((state >> 16) as f32 - 32_768.0) / 65_536.0;
            let bits = (v.to_bits() >> 16) as u16;
            raw.extend_from_slice(&bits.to_le_bytes());
            f32s.push(f32::from_bits(u32::from(bits) << 16));
        }
        (raw, f32s)
    }

    #[test]
    fn packed_bf16_and_f32_match_scalar_reference_across_token_boundaries() {
        for (depth, outputs) in [(31, 64), (384, 384), (384, 1152), (1536, 384)] {
            let (w_bf16, w_f32) = bf16_values(outputs * depth, 7);
            let packed_bf16 = PackedWeight::from_bf16_le_bytes(&w_bf16, outputs, depth);
            let packed_f32 = PackedWeight::from_f32_rows(&w_f32, outputs, depth);
            let mut xp = PackedInput::new();
            let mut scratch = Vec::new();
            for tokens in [1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 15, 16, 17, 24, 25, 31, 32, 33, 34, 35] {
                let (_, x) = bf16_values(tokens * depth, 19);
                let mut ref_y = vec![0.0f32; tokens * outputs];
                for t in 0..tokens {
                    for o in 0..outputs {
                        let mut acc = 0.0f32;
                        for k in 0..depth {
                            acc = x[t * depth + k].mul_add(w_f32[o * depth + k], acc);
                        }
                        ref_y[t * outputs + o] = acc;
                    }
                }
                let mut got_bf16 = vec![0.0f32; tokens * outputs];
                let mut got_f32 = vec![0.0f32; tokens * outputs];
                packed_bf16.matmul(&x, tokens, &mut got_bf16, false, &mut xp, &mut scratch);
                packed_f32.matmul(&x, tokens, &mut got_f32, false, &mut xp, &mut scratch);
                for (i, ((&r, &a), &b)) in ref_y.iter().zip(&got_bf16).zip(&got_f32).enumerate() {
                    assert!(
                        (r - a).abs() < 1e-4,
                        "bf16 mismatch at {i} ({tokens},{depth},{outputs}): {r} vs {a}"
                    );
                    assert!((r - b).abs() < 1e-4, "f32 mismatch at {i} ({tokens},{depth},{outputs}): {r} vs {b}");
                }
            }
        }
    }

    #[test]
    fn fused_glu_matches_separate_projections_and_silu() {
        let (depth, inter, tokens) = (64, 96, 13);
        let (a_raw, a_f32) = bf16_values(inter * depth, 3);
        let (g_raw, g_f32) = bf16_values(inter * depth, 11);
        let (_, x) = bf16_values(tokens * depth, 29);
        let wa = PackedWeight::from_bf16_le_bytes(&a_raw, inter, depth);
        let wg = PackedWeight::from_bf16_le_bytes(&g_raw, inter, depth);
        let mut got = vec![0.0f32; tokens * inter];
        let mut xp = PackedInput::new();
        let mut scratch = Vec::new();
        fused_glu(&x, tokens, &wa, &wg, Act::Silu, &mut got, &mut xp, &mut scratch);
        for t in 0..tokens {
            for o in 0..inter {
                let mut a = 0.0f32;
                let mut g = 0.0f32;
                for k in 0..depth {
                    a = x[t * depth + k].mul_add(a_f32[o * depth + k], a);
                    g = x[t * depth + k].mul_add(g_f32[o * depth + k], g);
                }
                let want = (a / (1.0 + (-a).exp())) * g;
                assert!((want - got[t * inter + o]).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn runtime_simd_dispatch_uses_native_lanes() {
        let lanes = Arch::new().dispatch(QueryLanes);
        #[cfg(target_arch = "x86_64")]
        if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
            assert!(
                lanes >= 8,
                "x86_64 AVX2+FMA host fell back to {lanes} lanes (check pulp x86-v3 + std features)"
            );
        }
        #[cfg(target_arch = "aarch64")]
        assert!(lanes >= 4, "aarch64 NEON host fell back to {lanes} lanes");
    }
}
