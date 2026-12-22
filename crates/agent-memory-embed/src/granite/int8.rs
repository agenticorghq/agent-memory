//! Per-output symmetric INT8 weights: `scale[o] = max_k |W[o, k]| / 127`, quantized when the model
//! loads, so the files on disk and their hashes do not change. Activations stay f32.
//!
//! Layout: `[outputs / tile_n, ceil(depth / 2), L]` words of `u32`, `L = tile_n / 2` SIMD lanes.
//! Lane `j` of a word holds four weights as bytes `q + 128`, from the lowest byte up:
//! `W[j, k]`, `W[j + L, k]`, `W[j, k + 1]`, `W[j + L, k + 1]`. One load feeds two depth steps.
//!
//! The byte goes straight into an f32 mantissa: `0x3F80_0000 | byte << 15` is `1.5 + q / 256`, so a
//! weight costs a shift, an `and` and an `or`, with no integer-to-float conversion. The kernel sums
//! `x * (1.5 + q / 256)`; the epilogue takes `1.5 * sum(x)` off and multiplies by `256 * scale`.
//! x86-64 multiplies the same words in integers instead: see [`super::pairs`].

use pulp::{Arch, Simd, WithSimd};

use super::pack::PackedInput;
use super::pairs::{self, Matmul};

const BYTE: u32 = 0x007F_8000;
const ONE: u32 = 0x3F80_0000;
const BIAS: f32 = 1.5;

pub(crate) struct Int8Weight {
    data: Vec<u32>,
    scale: Vec<f32>,
    /// `Some` when the integer kernel runs these weights: see [`pairs::input_limit`].
    pub(super) input_limit: Option<f32>,
    pub(super) outputs: usize,
    pub(super) depth: usize,
    pub(super) tile_n: usize,
}

impl Int8Weight {
    /// Quantizes `outputs` rows of `depth` weights; `fill(o, row)` writes row `o` as f32.
    pub(super) fn quantize(outputs: usize, depth: usize, tile_n: usize, mut fill: impl FnMut(usize, &mut [f32])) -> Self {
        assert!(matches!(tile_n, 8 | 16 | 32));
        assert_eq!(outputs % tile_n, 0, "outputs {outputs} must be a multiple of {tile_n}");
        let (half, steps) = (tile_n / 2, depth.div_ceil(2));
        // 0x80 is q = 0: the padding of an odd depth.
        let mut data = vec![0x8080_8080u32; outputs / tile_n * steps * half];
        let mut scales = Vec::with_capacity(outputs);
        let mut largest = 0u64;
        let mut row = vec![0.0f32; depth];
        for o in 0..outputs {
            fill(o, &mut row);
            let scale = pairs::step(&row, 127.0);
            scales.push(scale);
            let mut squares = 0u64;
            let (block, j) = (o / tile_n, o % tile_n);
            let words = &mut data[block * steps * half..(block + 1) * steps * half];
            for (k, &w) in row.iter().enumerate() {
                let q = (w / scale).round().clamp(-127.0, 127.0) as i32;
                squares += u64::from(q.unsigned_abs()).pow(2);
                let byte = (q + 128) as u32;
                let shift = 8 * (2 * (k % 2) + j / half);
                let word = &mut words[k / 2 * half + j % half];
                *word = *word & !(0xFF << shift) | byte << shift;
            }
            largest = largest.max(squares);
        }
        Self {
            data,
            scale: scales,
            input_limit: pairs::supports(tile_n).then(|| pairs::input_limit(largest)),
            outputs,
            depth,
            tile_n,
        }
    }

    /// `y[t, blocks] (+)= x * W^T` for a contiguous range of output tiles.
    pub(super) fn run_block_range(&self, xp: &PackedInput, blocks: std::ops::Range<usize>, y: &mut [f32], y_stride: usize, add: bool) {
        let tile_len = self.depth.div_ceil(2) * self.tile_n / 2;
        let matmul = Matmul {
            xp,
            tiles: &self.data[blocks.start * tile_len..blocks.end * tile_len],
            gain: &self.scale[blocks.start * self.tile_n..blocks.end * self.tile_n],
            depth: self.depth,
            tile_n: self.tile_n,
            y,
            y_stride,
            add,
        };
        if xp.rounded() {
            pairs::run::<true>(matmul);
        } else {
            Arch::new().dispatch(matmul);
        }
    }
}

impl WithSimd for Matmul<'_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, simd: S) {
        if S::F32_LANES >= 4 && self.tile_n == 2 * S::F32_LANES {
            tiled(simd, self);
        } else {
            scalar(self);
        }
    }
}

#[inline(always)]
fn tiled<S: Simd>(simd: S, m: Matmul<'_>) {
    let tile_len = m.depth.div_ceil(2) * m.tile_n / 2;
    for (b, (tile, gain)) in m.tiles.chunks_exact(tile_len).zip(m.gain.chunks_exact(m.tile_n)).enumerate() {
        let tile = S::as_simd_u32s(tile).0;
        let gain = S::as_simd_f32s(gain).0;
        for &(t, mr, off) in &m.xp.panels {
            let x = &m.xp.buf[off..off + m.depth * mr];
            let y = &mut m.y[t * m.y_stride + b * m.tile_n..];
            match mr {
                12 => micro::<12, S>(simd, x, tile, gain, y, m.y_stride, m.add),
                8 => micro::<8, S>(simd, x, tile, gain, y, m.y_stride, m.add),
                6 => micro::<6, S>(simd, x, tile, gain, y, m.y_stride, m.add),
                4 => micro::<4, S>(simd, x, tile, gain, y, m.y_stride, m.add),
                2 => micro::<2, S>(simd, x, tile, gain, y, m.y_stride, m.add),
                _ => micro::<1, S>(simd, x, tile, gain, y, m.y_stride, m.add),
            }
        }
    }
}

/// `MR` tokens by one tile (two vectors of outputs).
#[inline(always)]
fn micro<const MR: usize, S: Simd>(simd: S, x: &[f32], tile: &[S::u32s], gain: &[S::f32s], y: &mut [f32], y_stride: usize, add: bool) {
    let mut lo = [simd.splat_f32s(0.0); MR];
    let mut hi = [simd.splat_f32s(0.0); MR];
    let mut sum = [0.0f32; MR];
    let (byte, one) = (simd.splat_u32s(BYTE), simd.splat_u32s(ONE));
    let (s15, s7, s1, s9) = (simd.splat_u32s(15), simd.splat_u32s(7), simd.splat_u32s(1), simd.splat_u32s(9));
    // Macros, not closures: a closure the compiler does not inline leaves the SIMD context.
    macro_rules! widen {
        ($bits:expr) => {
            simd.transmute_f32s_u32s(simd.or_u32s(simd.and_u32s($bits, byte), one))
        };
    }
    macro_rules! step {
        ($xk:expr, $w0:expr, $w1:expr $(,)?) => {{
            let (xk, w0, w1): (&[f32], _, _) = ($xk, $w0, $w1);
            for r in 0..MR {
                let v = simd.splat_f32s(xk[r]);
                lo[r] = simd.mul_add_f32s(v, w0, lo[r]);
                hi[r] = simd.mul_add_f32s(v, w1, hi[r]);
                sum[r] += xk[r];
            }
        }};
    }
    let mut pairs = x.chunks_exact(2 * MR);
    for (&word, xk) in tile.iter().zip(pairs.by_ref()) {
        let (x0, x1) = xk.split_at(MR);
        step!(
            x0,
            widen!(simd.wrapping_dyn_shl_u32s(word, s15)),
            widen!(simd.wrapping_dyn_shl_u32s(word, s7))
        );
        step!(
            x1,
            widen!(simd.wrapping_dyn_shr_u32s(word, s1)),
            widen!(simd.wrapping_dyn_shr_u32s(word, s9))
        );
    }
    let x0 = pairs.remainder();
    if let (false, Some(&word)) = (x0.is_empty(), tile.last()) {
        step!(
            x0,
            widen!(simd.wrapping_dyn_shl_u32s(word, s15)),
            widen!(simd.wrapping_dyn_shl_u32s(word, s7))
        );
    }
    for r in 0..MR {
        let dst = S::as_mut_simd_f32s(&mut y[r * y_stride..r * y_stride + 2 * S::F32_LANES]).0;
        let (bias, rescale) = (simd.splat_f32s(BIAS * sum[r]), simd.splat_f32s(256.0));
        for (i, acc) in [lo[r], hi[r]].into_iter().enumerate() {
            let v = simd.mul_f32s(simd.mul_f32s(simd.sub_f32s(acc, bias), rescale), gain[i]);
            dst[i] = if add { simd.add_f32s(dst[i], v) } else { v };
        }
    }
}

/// Any tile width on any CPU, from the same packed words.
fn scalar(m: Matmul<'_>) {
    let half = m.tile_n / 2;
    let tile_len = m.depth.div_ceil(2) * half;
    for (b, (tile, gain)) in m.tiles.chunks_exact(tile_len).zip(m.gain.chunks_exact(m.tile_n)).enumerate() {
        for &(t, mr, off) in &m.xp.panels {
            let x = &m.xp.buf[off..off + m.depth * mr];
            for r in 0..mr {
                for j in 0..m.tile_n {
                    let mut acc = 0.0f32;
                    for k in 0..m.depth {
                        let word = tile[k / 2 * half + j % half];
                        let q = (word >> (8 * (2 * (k % 2) + j / half)) & 0xFF) as i32 - 128;
                        acc = x[k * mr + r].mul_add(q as f32, acc);
                    }
                    let v = acc * gain[j];
                    let dst = &mut m.y[(t + r) * m.y_stride + b * m.tile_n + j];
                    *dst = if m.add { *dst + v } else { v };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(n: usize, mut state: u32) -> Vec<f32> {
        (0..n)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((state >> 16) as f32 - 32_768.0) / 65_536.0
            })
            .collect()
    }

    /// `x * round(W / scale)^T * scale`, computed without packing.
    fn reference(x: &[f32], w: &[f32], tokens: usize, outputs: usize, depth: usize) -> Vec<f32> {
        let mut y = vec![0.0f32; tokens * outputs];
        for o in 0..outputs {
            let row = &w[o * depth..(o + 1) * depth];
            let scale = row.iter().fold(0.0f32, |m, v| m.max(v.abs())) / 127.0;
            for t in 0..tokens {
                let dot: f64 = (0..depth)
                    .map(|k| f64::from(x[t * depth + k]) * f64::from((row[k] / scale).round()))
                    .sum();
                y[t * outputs + o] = (dot * f64::from(scale)) as f32;
            }
        }
        y
    }

    #[test]
    fn int8_kernels_match_the_scalar_reference_for_every_tile_and_token_count() {
        let outputs = 64;
        for depth in [31, 384] {
            let w = values(outputs * depth, 7);
            for tile_n in [8, 16, 32] {
                let packed = Int8Weight::quantize(outputs, depth, tile_n, |o, row| row.copy_from_slice(&w[o * depth..(o + 1) * depth]));
                for tokens in [1, 2, 3, 5, 6, 8, 11, 12, 13, 32] {
                    let x = values(tokens * depth, 19);
                    let want = reference(&x, &w, tokens, outputs, depth);
                    let mut xp = PackedInput::new();
                    let mut limits = vec![None];
                    limits.extend(packed.input_limit.map(Some));
                    for limit in limits {
                        xp.pack(&x, tokens, depth, limit);
                        let mut got = vec![1.0f32; tokens * outputs];
                        packed.run_block_range(&xp, 0..outputs / tile_n, &mut got, outputs, true);
                        for (g, r) in got.iter().zip(&want) {
                            assert!(
                                (g - 1.0 - r).abs() < 1e-3,
                                "tile {tile_n} tokens {tokens} depth {depth} limit {limit:?}: {g} vs {r}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_row_of_zeros_stays_zero() {
        let w = Int8Weight::quantize(8, 3, 8, |_, row| row.fill(0.0));
        let mut xp = PackedInput::new();
        xp.pack(&[3.0, -7.0, 11.0], 1, 3, w.input_limit);
        let mut y = vec![9.0f32; 8];
        w.run_block_range(&xp, 0..1, &mut y, 8, false);
        assert!(y.iter().all(|v| v.abs() < 1e-2), "{y:?}");
    }
}
