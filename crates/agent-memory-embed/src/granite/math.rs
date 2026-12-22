//! The work between the matrix products: attention, layer norm and activations.
//!
//! x86-64 builds target the baseline CPU, where `f32::mul_add` is a call into libm and loops use
//! 4-lane SSE2. Every kernel here is a [`WithSimd`] operation, so its body is compiled for the CPU
//! found at run time and the plain loops vectorize to AVX2 or AVX-512 with real FMA. The helpers
//! must stay `#[inline(always)]`: a call that is not inlined leaves that context.

use pulp::{Arch, Simd, WithSimd};

/// Accumulators of a reduction; a fixed width lets the compiler vectorize it on every CPU.
const W: usize = 16;

/// `e^x` to about 2 ulp (Cephes `expf`), branch-free so that loops over it vectorize. Inputs are
/// clamped to where the result is a normal f32.
#[inline(always)]
pub(crate) fn exp(x: f32) -> f32 {
    let x = x.clamp(-87.0, 88.0);
    // Adding 1.5 * 2^23 rounds to an integer in the low mantissa bits.
    const ROUND: f32 = 12_582_912.0;
    let shifted = x.mul_add(std::f32::consts::LOG2_E, ROUND);
    let n = shifted - ROUND;
    let r = n.mul_add(-0.693_359_4, x);
    let r = n.mul_add(2.121_944_4e-4, r);
    let p = 1.987_569_1e-4f32
        .mul_add(r, 1.398_199_9e-3)
        .mul_add(r, 8.333_452e-3)
        .mul_add(r, 4.166_579_6e-2)
        .mul_add(r, 1.666_666_5e-1)
        .mul_add(r, 0.5);
    let y = (p * r).mul_add(r, r) + 1.0;
    let pow2 = f32::from_bits(shifted.to_bits().wrapping_sub(ROUND.to_bits()).wrapping_add(127) << 23);
    y * pow2
}

/// Abramowitz & Stegun 7.1.26 (`|err| <= 1.5e-7`).
#[inline(always)]
fn erf(x: f32) -> f32 {
    let a = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * a);
    let poly = t * (0.254_829_6 + t * (-0.284_496_74 + t * (1.421_413_8 + t * (-1.453_152_1 + t * 1.061_405_4))));
    (1.0 - poly * exp(-a * a)).copysign(x)
}

#[derive(Clone, Copy)]
pub(crate) enum Act {
    Silu,
    GeluErf,
}

/// `row[i] = act(row[i] + bias[i])` for every row, or without a bias.
pub(crate) struct Activate<'a> {
    pub act: Act,
    pub rows: &'a mut [f32],
    pub bias: Option<&'a [f32]>,
}

impl WithSimd for Activate<'_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, _: S) {
        if let Some(bias) = self.bias {
            for row in self.rows.chunks_exact_mut(bias.len()) {
                for (v, &b) in row.iter_mut().zip(bias) {
                    *v += b;
                }
            }
        }
        match self.act {
            Act::Silu => {
                for v in self.rows {
                    *v /= 1.0 + exp(-*v);
                }
            }
            Act::GeluErf => {
                for v in self.rows {
                    *v = 0.5 * *v * (1.0 + erf(*v * std::f32::consts::FRAC_1_SQRT_2));
                }
            }
        }
    }
}

#[inline(always)]
fn sum(acc: [f32; W]) -> f32 {
    let mut n = W / 2;
    let mut acc = acc;
    while n > 0 {
        for i in 0..n {
            acc[i] += acc[i + n];
        }
        n /= 2;
    }
    acc[0]
}

#[inline(always)]
pub(super) fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0.0f32; W];
    let (mut ca, mut cb) = (a.chunks_exact(W), b.chunks_exact(W));
    for (xa, xb) in ca.by_ref().zip(cb.by_ref()) {
        for i in 0..W {
            acc[i] = xa[i].mul_add(xb[i], acc[i]);
        }
    }
    for (i, (&xa, &xb)) in ca.remainder().iter().zip(cb.remainder()).enumerate() {
        acc[i] = xa.mul_add(xb, acc[i]);
    }
    sum(acc)
}

/// `dst = (src - mean) / sqrt(var + eps) * gain + bias` per row of `gain.len()`.
pub(crate) struct LayerNorm<'a> {
    pub rows: &'a mut [f32],
    pub gain: &'a [f32],
    pub bias: Option<&'a [f32]>,
    pub eps: f32,
}

impl WithSimd for LayerNorm<'_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, _: S) {
        let h = self.gain.len();
        let inv_h = 1.0 / h as f32;
        for row in self.rows.chunks_exact_mut(h) {
            let mut acc = [0.0f32; W];
            let mut chunks = row.chunks_exact(W);
            for c in chunks.by_ref() {
                for i in 0..W {
                    acc[i] += c[i];
                }
            }
            for (a, &v) in acc.iter_mut().zip(chunks.remainder()) {
                *a += v;
            }
            let mean = sum(acc) * inv_h;
            for v in row.iter_mut() {
                *v -= mean;
            }
            let inv = 1.0 / (dot(row, row) * inv_h + self.eps).sqrt();
            match self.bias {
                Some(bias) => {
                    for ((v, &g), &b) in row.iter_mut().zip(self.gain).zip(bias) {
                        *v = (*v * inv).mul_add(g, b);
                    }
                }
                None => {
                    for (v, &g) in row.iter_mut().zip(self.gain) {
                        *v *= inv * g;
                    }
                }
            }
        }
    }
}

/// Softmax attention of `queries` over the keys and values of one sequence. Rows hold every head
/// side by side (`h = heads * head_dim`); keys and values are at `k_off` and `v_off` of each row of
/// `kv`. The output is added to `out`, one row of `h` per query.
pub(crate) struct Attention<'a> {
    pub q: &'a [f32],
    pub q_stride: usize,
    pub kv: &'a [f32],
    pub kv_stride: usize,
    pub k_off: usize,
    pub v_off: usize,
    /// Position of the first query, and how many.
    pub q_start: usize,
    pub q_count: usize,
    pub tokens: usize,
    pub h: usize,
    pub head_dim: usize,
    pub scale: f32,
    /// Keys farther than this from the query are left out.
    pub half_window: Option<usize>,
    pub out: &'a mut [f32],
    pub scores: &'a mut [f32],
}

impl WithSimd for Attention<'_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, _: S) {
        let dim = self.head_dim;
        for off in (0..self.h).step_by(dim) {
            for row in 0..self.q_count {
                let at = self.q_start + row;
                let (from, to) = match self.half_window {
                    Some(w) => (at.saturating_sub(w), (at + w + 1).min(self.tokens)),
                    None => (0, self.tokens),
                };
                let q = &self.q[at * self.q_stride + off..][..dim];
                let scores = &mut self.scores[..to - from];
                let mut max = f32::NEG_INFINITY;
                for (s, kv) in scores.iter_mut().zip(self.kv[from * self.kv_stride..].chunks(self.kv_stride)) {
                    *s = dot(q, &kv[self.k_off + off..][..dim]) * self.scale;
                    max = max.max(*s);
                }
                let mut total = 0.0f32;
                for s in scores.iter_mut() {
                    *s = exp(*s - max);
                }
                for s in scores.iter() {
                    total += *s;
                }
                let inv = 1.0 / total;
                let dst = &mut self.out[row * self.h + off..][..dim];
                for (s, kv) in scores.iter().zip(self.kv[from * self.kv_stride..].chunks(self.kv_stride)) {
                    let w = *s * inv;
                    for (d, &v) in dst.iter_mut().zip(&kv[self.v_off + off..][..dim]) {
                        *d = w.mul_add(v, *d);
                    }
                }
            }
        }
    }
}

/// Runs a kernel compiled for this CPU.
#[inline]
pub(crate) fn run(op: impl WithSimd<Output = ()>) {
    Arch::new().dispatch(op)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exp_and_activations_match_libm() {
        for i in -8_700..8_800 {
            let x = i as f32 * 0.01;
            let (got, want) = (f64::from(exp(x)), f64::from(x).exp());
            assert!((got / want - 1.0).abs() < 4e-7, "exp({x}) = {got}, libm {want}");
        }
        assert!(exp(-1e9) < 1e-37 && exp(f32::NEG_INFINITY) < 1e-37);
        let xs: Vec<f32> = (-600..600).map(|i| i as f32 * 0.02).collect();
        let mut silu = xs.clone();
        run(Activate {
            act: Act::Silu,
            rows: &mut silu,
            bias: None,
        });
        for (&x, &y) in xs.iter().zip(&silu) {
            assert!((y - x / (1.0 + (-x).exp())).abs() < 2e-6, "silu({x}) = {y}");
        }
        let mut gelu = vec![0.0f32, 1.0, -1.0, 3.0];
        run(Activate {
            act: Act::GeluErf,
            rows: &mut gelu,
            bias: Some(&[0.0; 4]),
        });
        for (y, want) in gelu.iter().zip([0.0, 0.841_344_7, -0.158_655_3, 2.995_950_3]) {
            assert!((y - want).abs() < 1e-6, "{y} vs {want}");
        }
    }

    #[test]
    fn attention_matches_a_direct_sum_with_and_without_a_window() {
        let (heads, head_dim, tokens) = (3, 20, 9);
        let h = heads * head_dim;
        let rows: Vec<f32> = (0..tokens * 3 * h).map(|i| ((i * 7919 % 1013) as f32 - 506.0) / 700.0).collect();
        for half_window in [None, Some(2)] {
            let mut out = vec![0.0f32; 4 * h];
            run(Attention {
                q: &rows,
                q_stride: 3 * h,
                kv: &rows,
                kv_stride: 3 * h,
                k_off: h,
                v_off: 2 * h,
                q_start: 3,
                q_count: 4,
                tokens,
                h,
                head_dim,
                scale: 0.5,
                half_window,
                out: &mut out,
                scores: &mut vec![0.0; tokens],
            });
            for row in 0..4 {
                for hd in 0..heads {
                    let at = |t: usize, part: usize, d: usize| f64::from(rows[t * 3 * h + part * h + hd * head_dim + d]);
                    let q = row + 3;
                    let keys: Vec<usize> = (0..tokens).filter(|t| half_window.is_none_or(|w| t.abs_diff(q) <= w)).collect();
                    let e: Vec<f64> = keys
                        .iter()
                        .map(|&t| (0..head_dim).map(|d| at(q, 0, d) * at(t, 1, d)).sum::<f64>() * 0.5)
                        .map(f64::exp)
                        .collect();
                    let total: f64 = e.iter().sum();
                    for d in 0..head_dim {
                        let want: f64 = keys.iter().zip(&e).map(|(&t, w)| w / total * at(t, 2, d)).sum();
                        let got = f64::from(out[row * h + hd * head_dim + d]);
                        assert!((got - want).abs() < 1e-5, "{got} vs {want}");
                    }
                }
            }
        }
    }
}
