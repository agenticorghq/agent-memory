//! The kernel of [`super`], once for AVX2 and once for AVX-512.

use pulp::x86::{V3, V4};
use pulp::{Arch, NullaryFnOnce, Simd};

use super::Matmul;

pulp::simd_type! {
    /// [`V4`] and the instructions for neural networks. There the compiler makes one instruction of `mul_pairs` and the
    /// addition that follows it, with the same result.
    struct Vnni {
        avx512f: "avx512f",
        avx512bw: "avx512bw",
        avx512cd: "avx512cd",
        avx512dq: "avx512dq",
        avx512vl: "avx512vl",
        avx512vnni: "avx512vnni",
        avx2: "avx2",
        fma: "fma",
        bmi1: "bmi1",
        bmi2: "bmi2",
        lzcnt: "lzcnt",
        popcnt: "popcnt",
    }
}

/// What the kernel needs beyond [`Simd`].
trait Pairs: Simd {
    /// The even and the odd bytes of each word, as 16-bit pairs.
    fn split(self, word: Self::u32s) -> (Self::u32s, Self::u32s);
    /// `a.lo * b.lo + a.hi * b.hi` for each word of two signed 16-bit numbers.
    fn mul_pairs(self, a: Self::u32s, b: Self::u32s) -> Self::u32s;
    /// Signed integers to f32.
    fn to_f32s(self, a: Self::u32s) -> Self::f32s;
}

impl Pairs for V3 {
    #[inline(always)]
    fn split(self, word: Self::u32s) -> (Self::u32s, Self::u32s) {
        (
            self.and_u32s(word, self.splat_u32s(0x00FF_00FF)),
            pulp::cast(self.shr_const_u16x16::<8>(pulp::cast(word))),
        )
    }

    #[inline(always)]
    fn mul_pairs(self, a: Self::u32s, b: Self::u32s) -> Self::u32s {
        pulp::cast(self.multiply_wrapping_add_adjacent_i16x16(pulp::cast(a), pulp::cast(b)))
    }

    #[inline(always)]
    fn to_f32s(self, a: Self::u32s) -> Self::f32s {
        self.convert_i32x8_to_f32x8(pulp::cast(a))
    }
}

impl Pairs for V4 {
    #[inline(always)]
    fn split(self, word: Self::u32s) -> (Self::u32s, Self::u32s) {
        (
            self.and_u32s(word, self.splat_u32s(0x00FF_00FF)),
            pulp::cast(self.shr_const_u16x32::<8>(pulp::cast(word))),
        )
    }

    #[inline(always)]
    fn mul_pairs(self, a: Self::u32s, b: Self::u32s) -> Self::u32s {
        pulp::cast(self.multiply_wrapping_add_adjacent_i16x32(pulp::cast(a), pulp::cast(b)))
    }

    #[inline(always)]
    fn to_f32s(self, a: Self::u32s) -> Self::f32s {
        self.convert_i32x16_to_f32x16(pulp::cast(a))
    }
}

/// Whether this CPU has the integer kernel for tiles of `tile_n` outputs.
pub(in crate::granite) fn supports(tile_n: usize) -> bool {
    matches!((Arch::new(), tile_n), (Arch::V4(_), 16 | 32) | (Arch::V3(_), 16))
}

/// Runs `m`, whose input was packed as pairs. `BYTES`: the tiles are INT8 words. [`supports`] must
/// hold for the tile width.
pub(in crate::granite) fn run<const BYTES: bool>(m: Matmul<'_>) {
    match (Arch::new(), m.tile_n) {
        (Arch::V4(simd), 32) => match Vnni::try_new() {
            Some(vnni) => vnni.vectorize(Tiles::<BYTES, _> { simd, m }),
            _ => simd.vectorize(Tiles::<BYTES, _> { simd, m }),
        },
        (Arch::V4(simd), 16) => simd.vectorize(Tiles::<BYTES, _> { simd: *simd, m }),
        (Arch::V3(simd), 16) => simd.vectorize(Tiles::<BYTES, _> { simd, m }),
        _ => unreachable!("integer kernel without CPU support"),
    }
}

struct Tiles<'a, const BYTES: bool, S> {
    simd: S,
    m: Matmul<'a>,
}

impl<const BYTES: bool, S: Pairs> NullaryFnOnce for Tiles<'_, BYTES, S> {
    type Output = ();

    #[inline(always)]
    fn call(self) {
        let Self { simd, m } = self;
        let steps = m.depth.div_ceil(2);
        for (b, (tile, gain)) in m
            .tiles
            .chunks_exact(steps * m.tile_n / if BYTES { 2 } else { 1 })
            .zip(m.gain.chunks_exact(m.tile_n))
            .enumerate()
        {
            let tile = S::as_simd_u32s(tile).0;
            let gain = S::as_simd_f32s(gain).0;
            for &(t, mr, off) in &m.xp.panels {
                let x = &m.xp.pairs[off..off + steps * mr];
                let rows = &m.xp.rows[t..t + mr];
                let y = &mut m.y[t * m.y_stride + b * m.tile_n..];
                match mr {
                    12 => micro::<BYTES, 12, S>(simd, x, rows, tile, gain, y, m.y_stride, m.add),
                    8 => micro::<BYTES, 8, S>(simd, x, rows, tile, gain, y, m.y_stride, m.add),
                    6 => micro::<BYTES, 6, S>(simd, x, rows, tile, gain, y, m.y_stride, m.add),
                    4 => micro::<BYTES, 4, S>(simd, x, rows, tile, gain, y, m.y_stride, m.add),
                    2 => micro::<BYTES, 2, S>(simd, x, rows, tile, gain, y, m.y_stride, m.add),
                    _ => micro::<BYTES, 1, S>(simd, x, rows, tile, gain, y, m.y_stride, m.add),
                }
            }
        }
    }
}

/// `MR` tokens by one tile (two vectors of outputs).
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn micro<const BYTES: bool, const MR: usize, S: Pairs>(
    simd: S,
    x: &[u32],
    rows: &[(i32, f32)],
    tile: &[S::u32s],
    gain: &[S::f32s],
    y: &mut [f32],
    y_stride: usize,
    add: bool,
) {
    let mut lo = [simd.splat_u32s(0); MR];
    let mut hi = [simd.splat_u32s(0); MR];
    for (w, xk) in tile.chunks_exact(if BYTES { 1 } else { 2 }).zip(x.as_chunks::<MR>().0) {
        let (w0, w1) = if BYTES { simd.split(w[0]) } else { (w[0], w[1]) };
        for r in 0..MR {
            let v = simd.splat_u32s(xk[r]);
            lo[r] = simd.add_u32s(lo[r], simd.mul_pairs(v, w0));
            hi[r] = simd.add_u32s(hi[r], simd.mul_pairs(v, w1));
        }
    }
    for r in 0..MR {
        let (sum, scale) = rows[r];
        let dst = S::as_mut_simd_f32s(&mut y[r * y_stride..r * y_stride + 2 * S::F32_LANES]).0;
        // Takes the `+ 128` of INT8 weights off again. Sums wrap on the way and fit at the end.
        let bias = simd.splat_u32s(if BYTES { sum.wrapping_mul(128) as u32 } else { 0 });
        let scale = simd.splat_f32s(scale);
        for (i, acc) in [lo[r], hi[r]].into_iter().enumerate() {
            let v = simd.to_f32s(simd.sub_u32s(acc, bias));
            let v = simd.mul_f32s(simd.mul_f32s(v, scale), gain[i]);
            dst[i] = if add { simd.add_f32s(dst[i], v) } else { v };
        }
    }
}
