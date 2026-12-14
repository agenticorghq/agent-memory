//! Single-query attention on small CPU tensors. Each head fits in scratch memory.
//! Accumulate token products locally to avoid launching general batched matrix
//! multiplication twice per layer. Scaling, RoPE, masking and softmax stay in Candle.
use candle_core::{DType, Result, Storage, Tensor};

pub(super) fn scores(q: &Tensor, k: &Tensor, short: bool) -> Result<Tensor> {
    if short {
        if let Some(scores) = product(q, k, true)? {
            return Ok(scores);
        }
    }
    q.matmul(&k.t()?)
}

pub(super) fn apply(att: &Tensor, v: &Tensor, short: bool) -> Result<Tensor> {
    if short {
        if let Some(out) = product(att, v, false)? {
            return Ok(out);
        }
    }
    att.matmul(v)
}

fn product(x: &Tensor, w: &Tensor, transpose: bool) -> Result<Option<Tensor>> {
    let [1, h, m, k] = *x.dims() else {
        return Ok(None);
    };
    let [1, wh, tokens, dim] = *w.dims() else {
        return Ok(None);
    };
    let (depth, n) = if transpose { (dim, tokens) } else { (tokens, dim) };
    if wh != h || depth != k || k == 0 || m == 0 || n == 0 || x.dtype() != DType::F32 || w.dtype() != DType::F32 {
        return Ok(None);
    }
    let (xs, xl) = x.storage_and_layout();
    let (ws, wl) = w.storage_and_layout();
    let (Storage::Cpu(xs), Storage::Cpu(ws)) = (&*xs, &*ws) else {
        return Ok(None);
    };
    let (Some((xa, xb)), Some((wa, wb))) = (xl.contiguous_offsets(), wl.contiguous_offsets()) else {
        return Ok(None);
    };
    let x = &xs.as_slice::<f32>()?[xa..xb];
    let w = &ws.as_slice::<f32>()?[wa..wb];
    let mut result = vec![0.0; h * m * n];
    for ((x, w), out) in x.chunks_exact(m * k).zip(w.chunks_exact(k * n)).zip(result.chunks_exact_mut(m * n)) {
        for (row, target) in x.chunks_exact(k).zip(out.chunks_exact_mut(n)) {
            if transpose {
                for (v, key) in target.iter_mut().zip(w.chunks_exact(k)) {
                    *v = row.iter().zip(key).map(|(a, b)| a * b).sum();
                }
            } else {
                for (weight, value) in row.iter().zip(w.chunks_exact(n)) {
                    for (dst, elem) in target.iter_mut().zip(value) {
                        *dst += weight * elem;
                    }
                }
            }
        }
    }
    Tensor::from_vec(result, (1, h, m, n), &candle_core::Device::Cpu).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use candle_core::Device;

    #[test]
    fn small_products_match_the_batched_reference_for_full_and_cls_attention() {
        let data = |s: usize, d: usize| {
            let v: Vec<_> = (0..6 * s * d).map(|i| (i % 43) as f32 * 0.031 - 0.5).collect();
            Tensor::from_vec(v, (2, 3, s, d), &Device::Cpu).unwrap().narrow(0, 1, 1).unwrap()
        };
        let flat = |x: Tensor| x.flatten_all().unwrap().to_vec1::<f32>().unwrap();
        for n in [1, 9, 16, 24, 25, 32, 33, 34] {
            for rows in [1, n] {
                let q = data(rows, 64);
                let keys = data(n, 64);
                let weights = data(rows, n);
                for (got, reference) in [
                    (scores(&q, &keys, true), scores(&q, &keys, false)),
                    (apply(&weights, &keys, true), apply(&weights, &keys, false)),
                ] {
                    let got = got.unwrap();
                    let reference = reference.unwrap();
                    assert_eq!(got.dims(), reference.dims());
                    assert!(flat(got).into_iter().zip(flat(reference)).all(|(x, y)| (x - y).abs() < 1e-5));
                }
            }
        }
    }

    #[test]
    fn attention_falls_back_for_strided_batched_and_non_f32_products() {
        let q = Tensor::ones((1, 3, 5, 8), DType::F32, &Device::Cpu).unwrap();
        let k = Tensor::ones((1, 3, 8, 7), DType::F32, &Device::Cpu).unwrap().t().unwrap();

        for (q, k) in [
            (q.clone(), k.clone()),
            (q.repeat((2, 1, 1, 1)).unwrap(), k.repeat((2, 1, 1, 1)).unwrap()),
            (
                q.to_dtype(DType::F64).unwrap(),
                k.contiguous().unwrap().to_dtype(DType::F64).unwrap(),
            ),
        ] {
            assert!(product(&q, &k, true).unwrap().is_none());
            let got = scores(&q, &k, true).unwrap();
            let expected = scores(&q, &k, false).unwrap();
            assert_eq!(got.dims(), expected.dims());
            let flatten = |t: Tensor| t.flatten_all().unwrap().to_dtype(DType::F32).unwrap().to_vec1::<f32>().unwrap();
            assert_eq!(flatten(got), flatten(expected));
        }
    }
}
