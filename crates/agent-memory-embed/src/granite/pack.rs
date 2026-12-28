//! Activation panels shared by every weight kernel: `x` is packed once per projection.

use pulp::{Simd, WithSimd};

use super::math;
use super::short::simd_f32_lanes;

/// Preferred max token panel `MR` for packing `x` once per matmul.
#[inline(always)]
fn preferred_mr() -> usize {
    match simd_f32_lanes() {
        16 | 4 => 12,
        8 => 6,
        _ => 4,
    }
}

/// Reusable pre-packed activations (`[panel_offsets, depth, panel_mr]`) shared across threads
/// without per-block repacking or strided cache-line misses. Holds f32 activations in `buf`, or
/// rounded ones in `pairs` with the sum and the scale of each token in `rows`.
#[derive(Default)]
pub(crate) struct PackedInput {
    pub(super) buf: Vec<f32>,
    /// `[panel_offsets, ceil(depth / 2), panel_mr]` words of two signed 16-bit activations.
    pub(super) pairs: Vec<u32>,
    pub(super) rows: Vec<(i32, f32)>,
    pub(super) panels: Vec<(usize, usize, usize)>, // (token_start, mr, buf_offset)
}

impl PackedInput {
    pub(crate) fn new() -> Self {
        Self {
            buf: Vec::new(),
            pairs: Vec::new(),
            rows: Vec::new(),
            panels: Vec::new(),
        }
    }

    /// Whether the activations were rounded for the integer kernel.
    pub(super) fn rounded(&self) -> bool {
        !self.rows.is_empty()
    }

    /// Packs `tokens` rows of `depth`. With a `limit` they are rounded to 16-bit
    /// integers, as a vector of at most that length.
    pub(super) fn pack(&mut self, x: &[f32], tokens: usize, depth: usize, limit: Option<f32>) {
        let max_mr = preferred_mr();
        self.buf.clear();
        self.rows.clear();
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
            if let Some(limit) = limit {
                let off = t * depth.div_ceil(2);
                self.pairs.resize(tokens * depth.div_ceil(2), 0);
                self.panels.push((t, mr, off));
                math::run(Round {
                    x: &x[t * depth..(t + mr) * depth],
                    depth,
                    limit,
                    pairs: &mut self.pairs[off..off + depth.div_ceil(2) * mr],
                    rows: &mut self.rows,
                });
                t += mr;
                continue;
            }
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

/// One panel of rounded activations: `q = round(x * up)`, with the largest `up` per token that keeps
/// every `q` in 16 bits and their length within `limit`.
struct Round<'a> {
    x: &'a [f32],
    depth: usize,
    limit: f32,
    pairs: &'a mut [u32],
    rows: &'a mut Vec<(i32, f32)>,
}

impl WithSimd for Round<'_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, _: S) {
        // Adding 1.5 * 2^23 rounds to an integer in the low mantissa bits, in two's complement.
        const ROUND: f32 = 12_582_912.0;
        let mr = self.x.len() / self.depth;
        for (r, row) in self.x.chunks_exact(self.depth).enumerate() {
            let mut most = [0.0f32; 16];
            for chunk in row.chunks(16) {
                for (m, v) in most.iter_mut().zip(chunk) {
                    *m = m.max(v.abs());
                }
            }
            let max = most.iter().fold(0.0f32, |a, &b| a.max(b));
            let length = math::dot(row, row).sqrt();
            let up = if max > 0.0 {
                (f32::from(i16::MAX) / max).min(self.limit / length)
            } else {
                1.0
            };
            let mut sum = 0i32;
            // An even number of values at a time, so that a pair never crosses two chunks.
            for (at, chunk) in row.chunks(64).enumerate() {
                let mut rounded = [0i32; 64];
                for (q, v) in rounded.iter_mut().zip(chunk) {
                    *q = i32::from((v * up + ROUND).to_bits() as i16);
                }
                sum = rounded.iter().fold(sum, |sum, &q| sum.wrapping_add(q));
                let words = self.pairs[r + at * 32 * mr..].iter_mut().step_by(mr);
                for (word, pair) in words.zip(rounded.as_chunks::<2>().0) {
                    *word = pair[0] as u32 & 0xFFFF | (pair[1] as u32) << 16;
                }
            }
            self.rows.push((sum, 1.0 / up));
        }
    }
}
