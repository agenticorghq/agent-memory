//! Matrix products that are split by their columns, for the pass of the opt-in second-stage adapter. The other passes
//! split them by rows ([`super::short::shares`]).

use super::math::{self, Act, Activate};
use super::short::{PackedInput, PackedWeight};

/// Multiply-adds that are worth a part of their own.
const PARALLEL_THRESHOLD: usize = 750_000;

impl PackedWeight {
    /// Packs `x: [tokens, depth]` for [`PackedWeight::columns`].
    pub(super) fn packed(&self, x: &[f32], tokens: usize) -> PackedInput {
        let mut xp = PackedInput::new();
        xp.pack(x, tokens, self.depth(), self.input_limit());
        xp
    }

    /// Part `part` of `of` of `x * W^T`: some of its columns, for all tokens.
    pub(super) fn columns(&self, xp: &PackedInput, tokens: usize, part: usize, of: usize) -> Vec<f32> {
        let blocks = share(self.blocks(), part, of);
        let width = blocks.len() * self.tile_n();
        let mut y = vec![0.0f32; tokens * width];
        self.run_block_range_packed(xp, blocks, &mut y, width, false);
        y
    }

    /// How many parts of [`PackedWeight::columns`] are worth computing apart, at most `most`.
    pub(super) fn parts(&self, tokens: usize, most: usize) -> usize {
        (tokens * self.outputs() * self.depth() / PARALLEL_THRESHOLD).clamp(1, most.min(self.blocks()))
    }
}

/// Part `part` of `of` of `n` things in a row.
fn share(n: usize, part: usize, of: usize) -> std::ops::Range<usize> {
    n * part / of..n * (part + 1) / of
}

/// Puts the parts of a matrix of `tokens` rows, each some of its columns, side by side.
pub(super) fn side_by_side(mut parts: Vec<Vec<f32>>, tokens: usize) -> Vec<f32> {
    if parts.len() == 1 {
        return parts.swap_remove(0);
    }
    let mut out = Vec::with_capacity(parts.iter().map(Vec::len).sum());
    for t in 0..tokens {
        for part in &parts {
            let width = part.len() / tokens;
            out.extend_from_slice(&part[t * width..(t + 1) * width]);
        }
    }
    out
}

/// Packs `x: [tokens, depth]` once for both projections of [`glu_columns`].
pub(super) fn packed_for_glu(x: &[f32], tokens: usize, wi_act: &PackedWeight, wi_gate: &PackedWeight) -> PackedInput {
    let limit = wi_act.input_limit().zip(wi_gate.input_limit()).map(|(a, b)| a.min(b));
    let mut xp = PackedInput::new();
    xp.pack(x, tokens, wi_act.depth(), limit);
    xp
}

/// Part `part` of `of` of `act(x * W_act^T) * (x * W_gate^T)`: some of its columns, for all tokens. Goes tile
/// by tile (`tile_n` columns), so the gate projection never leaves the L1 cache.
pub(super) fn glu_columns(
    xp: &PackedInput,
    tokens: usize,
    (wi_act, wi_gate): (&PackedWeight, &PackedWeight),
    act: Act,
    part: usize,
    of: usize,
) -> Vec<f32> {
    let tile_n = wi_act.tile_n();
    debug_assert_eq!((wi_act.outputs(), tile_n), (wi_gate.outputs(), wi_gate.tile_n()));
    let blocks = share(wi_act.blocks(), part, of);
    let width = blocks.len() * tile_n;
    let mut out = vec![0.0f32; tokens * width];
    let mut a_buf = vec![0.0f32; tokens * tile_n];
    let mut g_buf = vec![0.0f32; tokens * tile_n];
    for (idx, b) in blocks.enumerate() {
        wi_act.run_block_range_packed(xp, b..(b + 1), &mut a_buf, tile_n, false);
        wi_gate.run_block_range_packed(xp, b..(b + 1), &mut g_buf, tile_n, false);
        math::run(Activate {
            act,
            rows: &mut a_buf,
            bias: None,
        });
        let col = idx * tile_n;
        for t in 0..tokens {
            let dst = &mut out[t * width + col..t * width + col + tile_n];
            let a_row = &a_buf[t * tile_n..(t + 1) * tile_n];
            let g_row = &g_buf[t * tile_n..(t + 1) * tile_n];
            for j in 0..tile_n {
                dst[j] = a_row[j] * g_row[j];
            }
        }
    }
    out
}
