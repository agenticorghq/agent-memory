//! Activation panels shared by every weight kernel: `x` is packed once per projection.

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
/// without per-block repacking or strided cache-line misses.
pub(crate) struct PackedInput {
    pub(super) buf: Vec<f32>,
    pub(super) panels: Vec<(usize, usize, usize)>, // (token_start, mr, buf_offset)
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
