//! CPU projections for a single short query. SIMD lanes hold independent tokens,
//! leaving the dot product in source order. The original weights stay in place.
//! Other processors, document batches and larger shapes keep Candle's general path.

use std::sync::OnceLock;

use candle_core::{DType, Result, Storage, Tensor};
use candle_nn::Linear;
use pulp::{x86::V3, Simd, WithSimd};
use rayon::prelude::*;

use super::SHORT_QUERY_TOKENS;

pub(super) fn project(layer: &Linear, input: &Tensor) -> Result<Option<Tensor>> {
    static SIMD: OnceLock<Option<V3>> = OnceLock::new();
    let Some(simd) = *SIMD.get_or_init(V3::try_new) else {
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
    let weights = &w.as_slice::<f32>()?[wa..wb];
    let x = &x.as_slice::<f32>()?[xa..xb];
    let y = match tokens {
        1..=8 => multiply::<1, 6>(simd, x, weights, tokens, depth, outputs),
        9..=16 => multiply::<2, 6>(simd, x, weights, tokens, depth, outputs),
        17..=24 => multiply::<3, 4>(simd, x, weights, tokens, depth, outputs),
        25..=32 => multiply::<4, 2>(simd, x, weights, tokens, depth, outputs),
        _ => multiply::<5, 2>(simd, x, weights, tokens, depth, outputs),
    };
    Tensor::from_vec(y, (1, tokens, outputs), input.device()).map(Some)
}

// B counts vectors of tokens and N counts output rows. Wider token tiles use fewer
// output rows to keep at most twelve live accumulators in AVX2's sixteen registers.
// Only scratch rows are padded. Output channels are partitioned over the foreground pool.
fn multiply<const B: usize, const N: usize>(simd: V3, x: &[f32], weights: &[f32], tokens: usize, depth: usize, outputs: usize) -> Vec<f32> {
    let width = B * V3::F32_LANES;
    let mut packed = vec![0.0; depth * width];
    for (t, token) in x.chunks_exact(depth).enumerate() {
        for (row, value) in packed.chunks_exact_mut(width).zip(token) {
            row[t] = *value;
        }
    }
    let mut acc = vec![0.0; outputs * width];
    let rows = (outputs / (4 * N)).max(1) * N;
    acc.par_chunks_mut(rows * width)
        .zip(weights.par_chunks(rows * depth))
        .for_each(|(y, w)| Simd::vectorize(simd, Block::<B, N> { depth, x: &packed, w, y }));
    let mut unpacked = vec![0.0; outputs * tokens];
    for (t, token) in unpacked.chunks_exact_mut(outputs).enumerate() {
        for (v, row) in token.iter_mut().zip(acc.chunks_exact(width)) {
            *v = row[t];
        }
    }
    unpacked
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

    #[test]
    fn short_projections_handle_offsets_and_partial_tiles() {
        let k = 384;
        let outputs = 120;
        let values = |n: usize, mut state: u32| {
            (0..n)
                .map(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    ((state >> 16) as f32 - 32_768.0) / 65_536.0
                })
                .collect::<Vec<_>>()
        };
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
    fn unsupported_projections_use_the_general_linear_layer() {
        let ones = |shape, dtype| Tensor::ones(shape, dtype, &Device::Cpu).unwrap();
        let w = ones((24, 32), DType::F32);
        let layer = Linear::new(w.clone(), None);
        let input = Tensor::ones((1, 5, 32), DType::F32, &Device::Cpu).unwrap();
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
