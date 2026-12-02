//! The embedding backends compared by the spike. All return L2-normalised CLS embeddings.

use std::path::Path;

use anyhow::{Result, anyhow, bail};
use candle_core::{DType, Device, IndexOp, Tensor};
use candle_nn::VarBuilder;

use crate::granite::{Config, Granite, pack};

pub trait Embedder {
    /// `batch`: token id sequences with CLS/SEP, already truncated.
    fn embed_ids(&mut self, batch: &[Vec<u32>]) -> Result<Vec<Vec<f32>>>;
}

pub fn parse_dtype(s: &str) -> Result<DType> {
    Ok(match s {
        "f32" => DType::F32,
        "f16" => DType::F16,
        "bf16" => DType::BF16,
        _ => bail!("dtype must be f32, f16 or bf16"),
    })
}

fn rows(t: &Tensor) -> Result<Vec<Vec<f32>>> {
    Ok(t.to_dtype(DType::F32)?.to_vec2::<f32>()?)
}

fn l2(v: &[f32]) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    v.iter().map(|x| x / n).collect()
}

/// The ModernBERT port in `granite.rs`.
pub struct CandlePort {
    model: Granite,
    pad: u32,
}

impl CandlePort {
    /// `mmap`: map the safetensors file (needs `unsafe`); otherwise read it into memory (safe) and
    /// drop the buffer once the tensors are built. `emb_dtype`: dtype the token table is kept in.
    pub fn load(dir: &Path, dtype: DType, emb_dtype: DType, mmap: bool, max_len: usize) -> Result<Self> {
        let cfg: Config = serde_json::from_slice(&std::fs::read(dir.join("config.json"))?)?;
        let st = dir.join("model.safetensors");
        let model = if mmap {
            // SAFETY: the mapped file must not change while mapped. In the server it is a
            // hash-verified, read-only copy in the model cache; here it is a local spike file.
            let vb = unsafe { VarBuilder::from_mmaped_safetensors(&[st], dtype, &Device::Cpu)? };
            Granite::load(vb, &cfg, emb_dtype, max_len)?
        } else {
            let vb = VarBuilder::from_buffered_safetensors(std::fs::read(st)?, dtype, &Device::Cpu)?;
            Granite::load(vb, &cfg, emb_dtype, max_len)?
        };
        Ok(Self { model, pad: cfg.pad_token_id })
    }
}

impl Embedder for CandlePort {
    fn embed_ids(&mut self, batch: &[Vec<u32>]) -> Result<Vec<Vec<f32>>> {
        let (ids, mask) = pack(batch, self.pad, &Device::Cpu)?;
        rows(&self.model.embed(&ids, mask.as_ref())?)
    }
}

/// `candle_transformers::models::modernbert::ModernBert` used as is (f32), for comparison.
pub struct CandleUpstream {
    model: candle_transformers::models::modernbert::ModernBert,
    pad: u32,
}

impl CandleUpstream {
    pub fn load(dir: &Path) -> Result<Self> {
        use candle_transformers::models::modernbert::{Config, ModernBert};
        let cfg: Config = serde_json::from_slice(&std::fs::read(dir.join("config.json"))?)?;
        let st = dir.join("model.safetensors");
        // SAFETY: as above.
        let vb = unsafe { VarBuilder::from_mmaped_safetensors(&[st], DType::F32, &Device::Cpu)? }
            // The upstream code expects `model.`-prefixed names (ModernBertForMaskedLM checkpoints).
            .rename_f(|n| n.strip_prefix("model.").unwrap_or(n).to_string());
        Ok(Self { model: ModernBert::load(vb, &cfg)?, pad: cfg.pad_token_id })
    }
}

impl Embedder for CandleUpstream {
    fn embed_ids(&mut self, batch: &[Vec<u32>]) -> Result<Vec<Vec<f32>>> {
        let (ids, mask) = pack(batch, self.pad, &Device::Cpu)?;
        let mask = match mask {
            Some(m) => m,
            None => Tensor::ones(ids.dims2()?, DType::U8, &Device::Cpu)?,
        };
        let h = self.model.forward(&ids, &mask)?.i((.., 0, ..))?;
        Ok(rows(&h)?.iter().map(|r| l2(r)).collect())
    }
}

/// Pads and widens to i64 for ONNX: (ids, mask, batch, seq).
#[cfg(any(feature = "ort", feature = "tract"))]
fn pack_i64(batch: &[Vec<u32>], pad: u32) -> (Vec<i64>, Vec<i64>, usize, usize) {
    let s = batch.iter().map(Vec::len).max().unwrap_or(0);
    let (mut ids, mut mask) = (Vec::new(), Vec::new());
    for x in batch {
        ids.extend(x.iter().map(|&t| t as i64).chain(std::iter::repeat_n(pad as i64, s - x.len())));
        mask.extend(std::iter::repeat_n(1i64, x.len()).chain(std::iter::repeat_n(0, s - x.len())));
    }
    (ids, mask, batch.len(), s)
}

#[cfg(any(feature = "ort", feature = "tract"))]
fn cls_rows(h: &[f32], b: usize, s: usize, d: usize) -> Vec<Vec<f32>> {
    (0..b).map(|i| l2(&h[i * s * d..i * s * d + d])).collect()
}

#[cfg(feature = "ort")]
pub struct Ort {
    sess: ort::session::Session,
    pad: u32,
}

#[cfg(feature = "ort")]
impl Ort {
    pub fn load(path: &Path, threads: usize, pad: u32) -> Result<Self> {
        use ort::session::{Session, builder::GraphOptimizationLevel};
        #[cfg(feature = "ort-dynamic")]
        let env = ort::init_from(std::env::var("ORT_DYLIB_PATH")?)?.build()?;
        #[cfg(not(feature = "ort-dynamic"))]
        let env = ort::init().build()?;
        let e = |e: ort::Error<_>| anyhow!("{e}");
        let sess = Session::builder(&env)?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(e)?
            .with_intra_threads(threads)
            .map_err(e)?
            .with_inter_threads(1)
            .map_err(e)?
            .commit_from_file(path)?;
        Ok(Self { sess, pad })
    }
}

#[cfg(feature = "ort")]
impl Embedder for Ort {
    fn embed_ids(&mut self, batch: &[Vec<u32>]) -> Result<Vec<Vec<f32>>> {
        use ort::value::Tensor;
        let (ids, mask, b, s) = pack_i64(batch, self.pad);
        let ids = Tensor::from_array(([b, s], ids))?;
        let mask = Tensor::from_array(([b, s], mask))?;
        let out = self.sess.run(ort::inputs!["input_ids" => ids, "attention_mask" => mask])?;
        let (shape, h) = out["last_hidden_state"].try_extract_tensor::<f32>()?;
        Ok(cls_rows(h, b, s, shape[2] as usize))
    }
}

#[cfg(feature = "tract")]
pub struct Tract {
    plan: std::sync::Arc<tract_onnx::prelude::TypedRunnableModel>,
    pad: u32,
}

#[cfg(feature = "tract")]
impl Tract {
    pub fn load(path: &Path, threads: usize, pad: u32) -> Result<Self> {
        use tract_onnx::prelude::*;
        if threads > 1 {
            use tract_linalg::multithread::{Executor, set_default_executor};
            set_default_executor(Executor::multithread(threads));
        }
        let plan = tract_onnx::onnx().model_for_path(path)?.into_optimized()?.into_runnable()?;
        Ok(Self { plan, pad })
    }
}

#[cfg(feature = "tract")]
impl Embedder for Tract {
    fn embed_ids(&mut self, batch: &[Vec<u32>]) -> Result<Vec<Vec<f32>>> {
        use tract_onnx::prelude::*;
        let (ids, mask, b, s) = pack_i64(batch, self.pad);
        let ids = Tensor::from_shape(&[b, s], &ids)?;
        let mask = Tensor::from_shape(&[b, s], &mask)?;
        let out = self.plan.run(tvec![ids.into_tvalue(), mask.into_tvalue()])?;
        let h = out[0].as_slice::<f32>()?;
        Ok(cls_rows(h, b, s, out[0].shape()[2]))
    }
}
