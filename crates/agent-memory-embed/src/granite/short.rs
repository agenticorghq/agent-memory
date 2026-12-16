//! CPU projections for a single short query. SIMD lanes hold independent tokens,
//! leaving the dot product in source order. The original weights stay in place.
//! Other processors, document batches and larger shapes keep Candle's general path.

use std::sync::OnceLock;

use candle_core::{DType, Result, Storage, Tensor};
use candle_nn::Linear;
use pulp::{
    x86::{V3_128b, V3, V4},
    Simd, WithSimd,
};
use rayon::prelude::*;

use super::SHORT_QUERY_TOKENS;

#[derive(Clone, Copy)]
enum Kernel {
    Avx2(V3),
    Avx512(V4),
}

impl Kernel {
    fn detect() -> Option<Self> {
        V4::try_new().map(Self::Avx512).or_else(|| V3::try_new().map(Self::Avx2))
    }
}

pub(super) fn project(layer: &Linear, input: &Tensor) -> Result<Option<Tensor>> {
    static SIMD: OnceLock<Option<Kernel>> = OnceLock::new();
    project_on(layer, input, *SIMD.get_or_init(Kernel::detect))
}

fn project_on(layer: &Linear, input: &Tensor, kernel: Option<Kernel>) -> Result<Option<Tensor>> {
    let Some(kernel) = kernel else {
        return Ok(None);
    };
    let [1, tokens, depth] = *input.dims() else {
        return Ok(None);
    };
    let [outputs, inputs] = *layer.weight().dims() else {
        return Ok(None);
    };
    if !(1..=SHORT_QUERY_TOKENS).contains(&tokens)
        || depth != inputs
        || depth == 0
        || outputs == 0
        || outputs % 24 != 0
        || layer.bias().is_some()
        || input.dtype() != DType::F32
        || layer.weight().dtype() != DType::F32
    {
        return Ok(None);
    }
    let (w, wl) = layer.weight().storage_and_layout();
    let (x, xl) = input.storage_and_layout();
    let (Storage::Cpu(w), Storage::Cpu(x)) = (&*w, &*x) else {
        return Ok(None);
    };
    let (Some((wa, wb)), Some((xa, xb))) = (wl.contiguous_offsets(), xl.contiguous_offsets()) else {
        return Ok(None);
    };
    let projection = Projection {
        weights: &w.as_slice::<f32>()?[wa..wb],
        x: &x.as_slice::<f32>()?[xa..xb],
        tokens,
        depth,
        outputs,
    };
    let y = match kernel {
        Kernel::Avx2(simd) => projection.avx2(simd),
        Kernel::Avx512(simd) => projection.avx512(simd),
    };
    Tensor::from_vec(y, (1, tokens, outputs), input.device()).map(Some)
}

struct Projection<'a> {
    weights: &'a [f32],
    x: &'a [f32],
    tokens: usize,
    depth: usize,
    outputs: usize,
}

impl Projection<'_> {
    fn avx2(&self, simd: V3) -> Vec<f32> {
        match self.tokens {
            1..=8 => self.multiply::<1, 6, _>(simd),
            9..=16 => self.multiply::<2, 6, _>(simd),
            17..=24 => self.multiply::<3, 4, _>(simd),
            25..=32 => self.multiply::<4, 2, _>(simd),
            _ => self.multiply::<5, 2, _>(simd),
        }
    }

    fn avx512(&self, simd: V4) -> Vec<f32> {
        // AVX2 avoids a partly empty 16-lane vector at 1–8 and 17–24 tokens.
        match self.tokens {
            9..=16 => self.multiply::<1, 8, _>(simd),
            25..=32 => self.multiply::<2, 8, _>(simd),
            33..=34 => self.multiply_rows(TAIL_TILE_WIDTH, TAIL_TILE_ROWS, |depth, x, w, y| {
                simd.vectorize(|| multiply_tail(simd, depth, x, w, y));
            }),
            _ => self.avx2(*simd),
        }
    }

    // B counts vectors of tokens and N counts output rows. Wider token tiles use fewer
    // output rows to fit their accumulators in the SIMD registers.
    fn multiply<const B: usize, const N: usize, S: Simd>(&self, simd: S) -> Vec<f32> {
        self.multiply_rows(B * S::F32_LANES, N, |depth, x, w, y| {
            Simd::vectorize(simd, Block::<B, N> { depth, x, w, y });
        })
    }

    // Only scratch rows are padded. Output channels are partitioned over the foreground pool.
    fn multiply_rows(&self, width: usize, tile_rows: usize, block: impl Fn(usize, &[f32], &[f32], &mut [f32]) + Sync) -> Vec<f32> {
        let Self {
            x,
            weights,
            tokens,
            depth,
            outputs,
        } = *self;
        let mut packed = vec![0.0; depth * width];
        for (t, token) in x.chunks_exact(depth).enumerate() {
            for (row, value) in packed.chunks_exact_mut(width).zip(token) {
                row[t] = *value;
            }
        }
        let mut acc = vec![0.0; outputs * width];
        let rows = (outputs / (4 * tile_rows)).max(1) * tile_rows;
        acc.par_chunks_mut(rows * width)
            .zip(weights.par_chunks(rows * depth))
            .for_each(|(y, w)| block(depth, &packed, w, y));
        let mut unpacked = vec![0.0; outputs * tokens];
        for (t, token) in unpacked.chunks_exact_mut(outputs).enumerate() {
            for (v, row) in token.iter_mut().zip(acc.chunks_exact(width)) {
                *v = row[t];
            }
        }
        unpacked
    }
}

// Two full vectors followed by a four-lane tail for a 33- or 34-token query.
// This keeps the weight loads shared across all tokens.
const TAIL_MAIN_WIDTH: usize = 2 * V4::F32_LANES;
const TAIL_TILE_WIDTH: usize = TAIL_MAIN_WIDTH + V3_128b::F32_LANES;
const TAIL_TILE_ROWS: usize = 6;

#[inline(always)]
fn multiply_tail(simd: V4, depth: usize, x: &[f32], w: &[f32], y: &mut [f32]) {
    let narrow = V3_128b(*simd);
    let x = pulp::as_arrays::<TAIL_TILE_WIDTH, _>(x).0;
    for (tile, target) in w
        .chunks_exact(depth * TAIL_TILE_ROWS)
        .zip(y.chunks_exact_mut(TAIL_TILE_WIDTH * TAIL_TILE_ROWS))
    {
        let mut sums = [[simd.splat_f32s(0.0); 2]; TAIL_TILE_ROWS];
        let mut tails = [narrow.splat_f32s(0.0); TAIL_TILE_ROWS];
        let weights: [&[f32]; TAIL_TILE_ROWS] = std::array::from_fn(|r| &tile[r * depth..(r + 1) * depth]);
        for (i, features) in x.iter().enumerate() {
            let (wide, tail) = features.split_at(TAIL_MAIN_WIDTH);
            let wide = V4::as_simd_f32s(wide).0;
            let tail = V3_128b::as_simd_f32s(tail).0[0];
            for ((row, tail_sum), weights) in sums.iter_mut().zip(&mut tails).zip(weights) {
                let weight = weights[i];
                let wide_weight = simd.splat_f32s(weight);
                row[0] = simd.mul_add_f32s(wide_weight, wide[0], row[0]);
                row[1] = simd.mul_add_f32s(wide_weight, wide[1], row[1]);
                *tail_sum = narrow.mul_add_f32s(narrow.splat_f32s(weight), tail, *tail_sum);
            }
        }
        for ((slot, sum), tail) in target.chunks_exact_mut(TAIL_TILE_WIDTH).zip(sums).zip(tails) {
            let (wide, tail_slot) = slot.split_at_mut(TAIL_MAIN_WIDTH);
            V4::as_mut_simd_f32s(wide).0.copy_from_slice(&sum);
            V3_128b::as_mut_simd_f32s(tail_slot).0[0] = tail;
        }
    }
}

struct Block<'a, const B: usize, const N: usize> {
    depth: usize,
    x: &'a [f32],
    w: &'a [f32],
    y: &'a mut [f32],
}

impl<const B: usize, const N: usize> WithSimd for Block<'_, B, N> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, simd: S) {
        let k = self.depth;
        let x = pulp::as_arrays::<B, _>(S::as_simd_f32s(self.x).0).0;
        let y = S::as_mut_simd_f32s(self.y).0;
        for (tile, target) in self.w.chunks_exact(k * N).zip(y.chunks_exact_mut(B * N)) {
            let mut sums = [[simd.splat_f32s(0.0); B]; N];
            let weights: [&[f32]; N] = std::array::from_fn(|r| &tile[r * k..(r + 1) * k]);
            for (i, features) in x.iter().take(k).enumerate() {
                for j in 0..N {
                    let weight = simd.splat_f32s(weights[j][i]);
                    for p in 0..B {
                        sums[j][p] = simd.mul_add_f32s(weight, features[p], sums[j][p]);
                    }
                }
            }
            for (slot, sum) in target.chunks_exact_mut(B).zip(sums) {
                slot.copy_from_slice(&sum);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use candle_core::{Device, Module};

    fn values(n: usize, mut state: u32) -> Vec<f32> {
        (0..n)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((state >> 16) as f32 - 32_768.0) / 65_536.0
            })
            .collect()
    }

    #[test]
    fn short_projections_handle_offsets_and_partial_tiles() {
        let k = 384;
        let outputs = 120;
        let w = Tensor::from_vec(values((outputs + 1) * k, 0), (outputs + 1, k), &Device::Cpu).unwrap();
        let layer = Linear::new(w.narrow(0, 1, outputs).unwrap(), None);
        for tokens in [1, 7, 8, 9, 15, 16, 17, 23, 24, 25, 31, 32, 33, 34, 35] {
            let input = Tensor::from_vec(values((tokens + 1) * k, 1), (1, tokens + 1, k), &Device::Cpu)
                .unwrap()
                .narrow(1, 1, tokens)
                .unwrap();
            let short = project(&layer, &input).unwrap();
            if tokens > SHORT_QUERY_TOKENS || V3::try_new().is_none() {
                assert!(short.is_none());
                continue;
            }
            let flatten = |t: Tensor| t.flatten_all().unwrap().to_vec1::<f32>().unwrap();
            let reference = flatten(layer.forward(&input).unwrap());
            let actual = flatten(short.expect("supported projection"));
            assert_eq!(actual.len(), reference.len());
            assert!(reference.iter().zip(actual).all(|(a, b)| (a - b).abs() < 1e-4), "{tokens} tokens");
        }
    }

    #[test]
    fn avx512_projections_preserve_avx2_bits() {
        let Some(simd) = V4::try_new() else {
            return;
        };
        for (depth, outputs) in [(31, 120), (384, 384), (384, 1152), (384, 1536), (1536, 384)] {
            let w = Tensor::from_vec(values((outputs + 1) * depth, 0), (outputs + 1, depth), &Device::Cpu).unwrap();
            let layer = Linear::new(w.narrow(0, 1, outputs).unwrap(), None);
            for tokens in [8, 9, 15, 16, 17, 24, 25, 31, 32, 33, 34] {
                let input = Tensor::from_vec(values((tokens + 1) * depth, 1), (1, tokens + 1, depth), &Device::Cpu)
                    .unwrap()
                    .narrow(1, 1, tokens)
                    .unwrap();
                let projection = |kernel| {
                    project_on(&layer, &input, Some(kernel))
                        .unwrap()
                        .unwrap()
                        .flatten_all()
                        .unwrap()
                        .to_vec1::<f32>()
                        .unwrap()
                };
                let avx2 = projection(Kernel::Avx2(*simd));
                let avx512 = projection(Kernel::Avx512(simd));
                assert_eq!(avx512.len(), avx2.len());
                assert!(
                    avx2.iter().zip(avx512).all(|(a, b)| a.to_bits() == b.to_bits()),
                    "{tokens} tokens, {depth} inputs and {outputs} outputs"
                );
            }
        }
    }

    #[test]
    fn unsupported_projections_use_the_general_linear_layer() {
        let ones = |shape, dtype| Tensor::ones(shape, dtype, &Device::Cpu).unwrap();
        let w = ones((24, 32), DType::F32);
        let layer = Linear::new(w.clone(), None);
        let input = Tensor::ones((1, 5, 32), DType::F32, &Device::Cpu).unwrap();
        assert!(project_on(&layer, &input, None).unwrap().is_none());
        let bias = Tensor::ones(24, DType::F32, &Device::Cpu).unwrap();
        let transposed = Tensor::ones((1, 32, 5), DType::F32, &Device::Cpu).unwrap().transpose(1, 2).unwrap();

        for (layer, input) in [
            (layer.clone(), input.squeeze(0).unwrap()),
            (layer.clone(), input.repeat((2, 1, 1)).unwrap()),
            (layer.clone(), transposed),
            (Linear::new(w.clone(), Some(bias)), input.clone()),
            (Linear::new(ones((25, 32), DType::F32), None), input.clone()),
            (Linear::new(ones((32, 24), DType::F32).t().unwrap(), None), input.clone()),
            (
                Linear::new(w.to_dtype(DType::F64).unwrap(), None),
                input.to_dtype(DType::F64).unwrap(),
            ),
        ] {
            assert!(project(&layer, &input).unwrap().is_none());
            let flatten = |t: Tensor| t.flatten_all().unwrap().to_dtype(DType::F32).unwrap().to_vec1::<f32>().unwrap();
            let actual = super::super::project(&layer, &input, true).unwrap();
            let expected = layer.forward(&input).unwrap();
            assert_eq!(actual.dims(), expected.dims());
            assert_eq!(flatten(actual), flatten(expected));
        }
    }
}
