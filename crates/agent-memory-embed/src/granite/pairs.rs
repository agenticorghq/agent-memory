//! Matrix products in integers, for x86-64. `vpmaddwd` multiplies pairs of 16-bit numbers and adds each
//! pair, so one instruction does twice the multiply-adds of an FMA.
//!
//! Two kinds of weights use it, both with one scale per output:
//! - [`Int8Weight`](super::int8): the even bytes of a packed word are two weights of output `j`, the
//!   odd bytes two of output `j + L`, all as `q + 128`.
//! - [`Int16Weight`]: 14-bit weights in 16-bit lanes. Twice the size and 64 times finer.
//!
//! Activations are rounded to at most 16 bits, one scale per token: as fine as [`input_limit`] allows,
//! so that no sum can leave an `i32`.
//! NEON has no such gain over its FMA and keeps the f32 kernels.

use super::pack::PackedInput;

#[cfg(target_arch = "x86_64")]
mod x86;
#[cfg(target_arch = "x86_64")]
pub(super) use x86::{run, supports};

/// The largest rounded weight of [`Int16Weight`]. Larger weights leave less room for the activations;
/// scores are closest to exact when both keep about 14 bits.
const MAX_WEIGHT: f32 = 8191.0;

/// `[outputs / tile_n, ceil(depth / 2), tile_n]` words of two weights: `W[o, k]` in the low half,
/// `W[o, k + 1]` in the high half.
#[cfg_attr(test, derive(PartialEq))]
pub(crate) struct Int16Weight {
    data: Vec<u32>,
    scale: Vec<f32>,
    pub(super) outputs: usize,
    pub(super) depth: usize,
    pub(super) tile_n: usize,
    pub(super) input_limit: f32,
}

impl Int16Weight {
    pub(super) fn quantize(raw: &[f32], outputs: usize, depth: usize, tile_n: usize) -> Self {
        assert_eq!(outputs % tile_n, 0, "outputs {outputs} must be a multiple of {tile_n}");
        assert_eq!(raw.len(), outputs * depth);
        let tile_len = depth.div_ceil(2) * tile_n;
        let mut data = vec![0u32; outputs / tile_n * tile_len];
        let mut scale = Vec::with_capacity(outputs);
        let mut largest = 0u64;
        for (o, row) in raw.chunks_exact(depth).enumerate() {
            let step = step(row, MAX_WEIGHT);
            scale.push(step);
            let mut squares = 0u64;
            let words = &mut data[o / tile_n * tile_len + o % tile_n..];
            for (pair, word) in row.chunks(2).zip(words.iter_mut().step_by(tile_n)) {
                for (half, w) in pair.iter().enumerate() {
                    let q = (w / step).round() as i16;
                    squares += u64::from(q.unsigned_abs()).pow(2);
                    *word |= u32::from(q as u16) << (16 * half);
                }
            }
            largest = largest.max(squares);
        }
        Self {
            data,
            scale,
            outputs,
            depth,
            tile_n,
            input_limit: input_limit(largest),
        }
    }

    /// `y[t, blocks] (+)= x * W^T` for a contiguous range of output tiles.
    pub(super) fn run_block_range(&self, xp: &PackedInput, blocks: std::ops::Range<usize>, y: &mut [f32], y_stride: usize, add: bool) {
        let tile_len = self.depth.div_ceil(2) * self.tile_n;
        run::<false>(Matmul {
            xp,
            tiles: &self.data[blocks.start * tile_len..blocks.end * tile_len],
            gain: &self.scale[blocks.start * self.tile_n..blocks.end * self.tile_n],
            depth: self.depth,
            tile_n: self.tile_n,
            y,
            y_stride,
            add,
        });
    }
}

/// The step that rounds `row` to integers of at most `max`.
pub(super) fn step(row: &[f32], max: f32) -> f32 {
    let mut most = [0.0f32; 16];
    for chunk in row.chunks(16) {
        for (m, v) in most.iter_mut().zip(chunk) {
            *m = m.max(v.abs());
        }
    }
    let largest = most.into_iter().fold(0.0f32, f32::max);
    if largest > 0.0 {
        largest / max
    } else {
        1.0
    }
}

/// How long the vector of a token's rounded activations may be, when the squares of an output's
/// rounded weights add up to at most `squares`: `|sum(x * w)| <= |x| * |w| < 2^31`. The 1% is for the
/// rounding of `x` itself.
pub(super) fn input_limit(squares: u64) -> f32 {
    0.99 * i32::MAX as f32 / (squares.max(1) as f32).sqrt()
}

pub(super) struct Matmul<'a> {
    pub xp: &'a PackedInput,
    pub tiles: &'a [u32],
    pub gain: &'a [f32],
    pub depth: usize,
    pub tile_n: usize,
    pub y: &'a mut [f32],
    pub y_stride: usize,
    pub add: bool,
}

/// Whether this CPU has the integer kernel for tiles of `tile_n` outputs.
#[cfg(not(target_arch = "x86_64"))]
pub(super) fn supports(_tile_n: usize) -> bool {
    false
}

#[cfg(not(target_arch = "x86_64"))]
pub(super) fn run<const BYTES: bool>(_: Matmul<'_>) {
    unreachable!("integer kernel without CPU support");
}

#[cfg(test)]
mod tests {
    use super::super::short::PackedWeight;
    use super::*;

    fn values(n: usize, mut state: u32) -> Vec<f32> {
        (0..n)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((state >> 16) as f32 - 32_768.0) / 65_536.0
            })
            .collect()
    }

    #[test]
    fn int16_weights_match_the_exact_product() {
        let outputs = 64;
        for depth in [31, 384, 1536] {
            let w = values(outputs * depth, 7);
            // The uniform values have a mean square of 1/12, so each vector is this long, squared.
            let lengths = depth as f64 / 12.0;
            for tile_n in [16, 32] {
                if !supports(tile_n) {
                    continue;
                }
                let packed = PackedWeight::Int16(Int16Weight::quantize(&w, outputs, depth, tile_n));
                for tokens in [1, 2, 3, 5, 6, 8, 11, 12, 13, 32] {
                    let x = values(tokens * depth, 19);
                    let mut xp = PackedInput::new();
                    let mut got = vec![1.0f32; tokens * outputs];
                    packed.matmul_single(&x, tokens, &mut got, true, &mut xp);
                    for t in 0..tokens {
                        for o in 0..outputs {
                            let want: f64 = (0..depth).map(|k| f64::from(x[t * depth + k]) * f64::from(w[o * depth + k])).sum();
                            let got = f64::from(got[t * outputs + o]) - 1.0;
                            assert!(
                                (got - want).abs() < 1e-4 * lengths,
                                "tile {tile_n} tokens {tokens} depth {depth}: {got} vs {want}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Every activation and weight at its largest, with the same sign: the sums the limit allows for.
    #[test]
    fn the_largest_possible_sums_fit() {
        for depth in [384, 1536] {
            let (w, x) = (vec![-0.7f32; 32 * depth], vec![-123.0f32; depth]);
            let want = 0.7 * 123.0 * depth as f32;
            for packed in [
                PackedWeight::from_f32_rows_int16(&w, 32, depth),
                PackedWeight::from_f32_rows_int8(&w, 32, depth),
            ] {
                let mut y = vec![0.0f32; 32];
                packed.matmul_single(&x, 1, &mut y, false, &mut PackedInput::new());
                assert!(y.iter().all(|v| (v / want - 1.0).abs() < 1e-3), "{y:?} vs {want}");
            }
        }
    }
}
