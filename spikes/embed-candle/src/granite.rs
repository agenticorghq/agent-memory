//! Minimal ModernBERT encoder for granite-embedding-97m-multilingual-r2 on candle (CPU).
//!
//! Ported from `candle_transformers::models::modernbert` (0.11.1), which cannot be used as is for
//! this model:
//! - its MLP hard-codes GeGLU (`gelu_erf`), while this model uses `hidden_activation = "silu"`;
//! - its attention masks are always f32, so f16/bf16 weights fail with a dtype mismatch;
//! - its rope tables are computed in the weight dtype (lossy in f16/bf16) for all 32k positions;
//! - its tensor names expect a `model.` prefix that `ModernBertModel` checkpoints do not have.
//!
//! Changes beyond those fixes, all exact (no approximation):
//! - the token embedding table keeps its own dtype (bf16 in the checkpoint) and only the looked-up
//!   rows are converted to the compute dtype;
//! - LayerNorm gets a zero bias so candle takes its fused kernel (the bias-less path is unfused);
//! - masks are built once per forward, and skipped when they are no-ops (one unpadded input, or
//!   sequences shorter than the sliding window);
//! - the last layer computes the attention query and the MLP for the CLS position only, since
//!   CLS pooling discards the other positions.

use candle_core::{D, DType, Device, IndexOp, Result, Tensor, bail};
use candle_nn::{LayerNorm, Linear, VarBuilder, linear_no_bias, ops::softmax_last_dim, rotary_emb::rope};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    pub vocab_size: usize,
    pub hidden_size: usize,
    pub num_hidden_layers: usize,
    pub num_attention_heads: usize,
    pub intermediate_size: usize,
    pub norm_eps: f64,
    pub global_attn_every_n_layers: usize,
    pub global_rope_theta: f64,
    pub local_attention: usize,
    pub local_rope_theta: f64,
    pub hidden_activation: String,
    pub pad_token_id: u32,
    #[serde(default)]
    pub norm_bias: bool,
    #[serde(default)]
    pub attention_bias: bool,
    #[serde(default)]
    pub mlp_bias: bool,
}

#[derive(Clone, Copy)]
enum Act {
    Silu,
    GeluErf,
}

struct Rope {
    cos: Tensor,
    sin: Tensor,
}

impl Rope {
    /// Tables for positions `0..max_len`, computed in f32 as transformers does, then cast.
    fn new(theta: f64, head_dim: usize, max_len: usize, dtype: DType, dev: &Device) -> Result<Self> {
        let half = head_dim / 2;
        let inv: Vec<f32> =
            (0..half).map(|i| 1.0 / (theta as f32).powf((2 * i) as f32 / head_dim as f32)).collect();
        let mut cos = Vec::with_capacity(max_len * half);
        let mut sin = Vec::with_capacity(max_len * half);
        for t in 0..max_len {
            for f in &inv {
                let a = t as f32 * f;
                cos.push(a.cos());
                sin.push(a.sin());
            }
        }
        let cos = Tensor::from_vec(cos, (max_len, half), dev)?.to_dtype(dtype)?;
        let sin = Tensor::from_vec(sin, (max_len, half), dev)?.to_dtype(dtype)?;
        Ok(Self { cos, sin })
    }

    fn apply(&self, x: &Tensor) -> Result<Tensor> {
        let s = x.dim(2)?;
        rope(x, &self.cos.narrow(0, 0, s)?, &self.sin.narrow(0, 0, s)?)
    }
}

fn layer_norm(vb: VarBuilder, n: usize, eps: f64) -> Result<LayerNorm> {
    let w = vb.get(n, "weight")?;
    let b = Tensor::zeros(n, w.dtype(), w.device())?;
    Ok(LayerNorm::new(w, b, eps))
}

struct Layer {
    attn_norm: Option<LayerNorm>,
    wqkv: Linear,
    wo: Linear,
    mlp_norm: LayerNorm,
    wi: Linear,
    mlp_wo: Linear,
    local: bool,
}

pub struct Granite {
    tok_emb: Tensor,
    emb_norm: LayerNorm,
    layers: Vec<Layer>,
    final_norm: LayerNorm,
    global_rope: Rope,
    local_rope: Rope,
    act: Act,
    heads: usize,
    head_dim: usize,
    half_window: usize,
    dtype: DType,
    pub max_len: usize,
}

impl Granite {
    /// `vb` must have the compute dtype; `emb_dtype` is the dtype the token table is kept in.
    pub fn load(vb: VarBuilder, cfg: &Config, emb_dtype: DType, max_len: usize) -> Result<Self> {
        if cfg.norm_bias || cfg.attention_bias || cfg.mlp_bias {
            bail!("biases are not supported by this port");
        }
        let act = match cfg.hidden_activation.as_str() {
            "silu" | "swish" => Act::Silu,
            "gelu" => Act::GeluErf,
            a => bail!("unsupported activation {a}"),
        };
        let (h, dtype, dev) = (cfg.hidden_size, vb.dtype(), vb.device().clone());
        let head_dim = h / cfg.num_attention_heads;
        let tok_emb = vb
            .set_dtype(emb_dtype)
            .get((cfg.vocab_size, h), "embeddings.tok_embeddings.weight")?;
        let emb_norm = layer_norm(vb.pp("embeddings.norm"), h, cfg.norm_eps)?;
        let mut layers = Vec::with_capacity(cfg.num_hidden_layers);
        for i in 0..cfg.num_hidden_layers {
            let lv = vb.pp(format!("layers.{i}"));
            layers.push(Layer {
                // Layer 0 has no attention norm (nn.Identity in transformers).
                attn_norm: if i == 0 { None } else { Some(layer_norm(lv.pp("attn_norm"), h, cfg.norm_eps)?) },
                wqkv: linear_no_bias(h, 3 * h, lv.pp("attn.Wqkv"))?,
                wo: linear_no_bias(h, h, lv.pp("attn.Wo"))?,
                mlp_norm: layer_norm(lv.pp("mlp_norm"), h, cfg.norm_eps)?,
                wi: linear_no_bias(h, 2 * cfg.intermediate_size, lv.pp("mlp.Wi"))?,
                mlp_wo: linear_no_bias(cfg.intermediate_size, h, lv.pp("mlp.Wo"))?,
                local: i % cfg.global_attn_every_n_layers != 0,
            });
        }
        Ok(Self {
            tok_emb,
            emb_norm,
            layers,
            final_norm: layer_norm(vb.pp("final_norm"), h, cfg.norm_eps)?,
            global_rope: Rope::new(cfg.global_rope_theta, head_dim, max_len, dtype, &dev)?,
            local_rope: Rope::new(cfg.local_rope_theta, head_dim, max_len, dtype, &dev)?,
            act,
            heads: cfg.num_attention_heads,
            head_dim,
            half_window: cfg.local_attention / 2,
            dtype,
            max_len,
        })
    }

    /// `ids`: (batch, seq) u32. `mask`: (batch, seq) with 1 for tokens and 0 for padding, or
    /// `None` when nothing is padded. Returns L2-normalised CLS embeddings, (batch, hidden) f32.
    pub fn embed(&self, ids: &Tensor, mask: Option<&Tensor>) -> Result<Tensor> {
        let (b, s) = ids.dims2()?;
        if s > self.max_len {
            bail!("sequence of {s} tokens exceeds the {} the rope tables cover", self.max_len);
        }
        let h = self.heads * self.head_dim;
        let mut x = self
            .tok_emb
            .index_select(&ids.flatten_all()?, 0)?
            .to_dtype(self.dtype)?
            .reshape((b, s, h))?
            .apply(&self.emb_norm)?;

        // Additive masks. Finite values, so fully masked rows (padding far from any token) stay
        // finite instead of turning into NaN and leaking into real rows through V.
        let neg = if self.dtype == DType::F16 { -3.0e4 } else { -1.0e9 };
        let global = match mask {
            Some(m) => Some(
                ((m.to_dtype(DType::F32)?.affine(-1.0, 1.0)? * neg)?.reshape((b, 1, 1, s))?)
                    .to_dtype(self.dtype)?,
            ),
            None => None,
        };
        let local = if s > self.half_window + 1 {
            let w = self.half_window as i64;
            let v: Vec<f32> = (0..s as i64)
                .flat_map(|i| (0..s as i64).map(move |j| if (i - j).abs() > w { neg as f32 } else { 0.0 }))
                .collect();
            let lm = Tensor::from_vec(v, (1, 1, s, s), ids.device())?.to_dtype(self.dtype)?;
            Some(match &global {
                Some(g) => g.broadcast_add(&lm)?,
                None => lm,
            })
        } else {
            global.clone()
        };

        let n = self.layers.len();
        for (i, layer) in self.layers.iter().enumerate() {
            let (m, rope) = if layer.local {
                (local.as_ref(), &self.local_rope)
            } else {
                (global.as_ref(), &self.global_rope)
            };
            x = self.layer(layer, &x, m, rope, i + 1 == n)?;
        }
        let cls = x.apply(&self.final_norm)?.i((.., 0, ..))?.to_dtype(DType::F32)?;
        cls.broadcast_div(&cls.sqr()?.sum_keepdim(D::Minus1)?.sqrt()?)
    }

    fn layer(&self, l: &Layer, x: &Tensor, mask: Option<&Tensor>, rope: &Rope, cls_only: bool) -> Result<Tensor> {
        let (b, s, h) = x.dims3()?;
        let xn = match &l.attn_norm {
            Some(n) => x.apply(n)?,
            None => x.clone(),
        };
        let qkv = xn
            .apply(&l.wqkv)?
            .reshape((b, s, 3, self.heads, self.head_dim))?
            .permute((2, 0, 3, 1, 4))?;
        let q = rope.apply(&qkv.get(0)?.contiguous()?)?;
        let k = rope.apply(&qkv.get(1)?.contiguous()?)?;
        let v = qkv.get(2)?.contiguous()?;
        let (q, sq) = if cls_only { (q.narrow(2, 0, 1)?, 1) } else { (q, s) };
        let mut att = (q.matmul(&k.t()?)? * (self.head_dim as f64).powf(-0.5))?;
        if let Some(m) = mask {
            let m = if m.dim(2)? > sq { m.narrow(2, 0, sq)? } else { m.clone() };
            att = att.broadcast_add(&m)?;
        }
        let y = softmax_last_dim(&att)?
            .matmul(&v)?
            .transpose(1, 2)?
            .reshape((b, sq, h))?
            .apply(&l.wo)?;
        let x = if cls_only { x.narrow(1, 0, 1)? } else { x.clone() };
        let x = (x + y)?;
        let hdn = x.apply(&l.mlp_norm)?.apply(&l.wi)?;
        let parts = hdn.chunk(2, D::Minus1)?;
        let a = match self.act {
            Act::Silu => parts[0].silu()?,
            Act::GeluErf => parts[0].gelu_erf()?,
        };
        x + (a * &parts[1])?.apply(&l.mlp_wo)?
    }
}

/// Packs token id sequences into (ids, mask). The mask is `None` when no padding was needed.
pub fn pack(batch: &[Vec<u32>], pad_id: u32, dev: &Device) -> Result<(Tensor, Option<Tensor>)> {
    let s = batch.iter().map(Vec::len).max().unwrap_or(0);
    let padded = batch.iter().any(|x| x.len() != s);
    let mut ids = Vec::with_capacity(batch.len() * s);
    let mut mask = Vec::with_capacity(batch.len() * s);
    for x in batch {
        ids.extend_from_slice(x);
        ids.extend(std::iter::repeat_n(pad_id, s - x.len()));
        mask.extend(std::iter::repeat_n(1u8, x.len()));
        mask.extend(std::iter::repeat_n(0u8, s - x.len()));
    }
    let ids = Tensor::from_vec(ids, (batch.len(), s), dev)?;
    let mask = if padded { Some(Tensor::from_vec(mask, (batch.len(), s), dev)?) } else { None };
    Ok((ids, mask))
}
