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
//!   CLS pooling discards the other positions;
//! - `Wi` is split at load into its activation and gate halves (two contiguous outputs instead of
//!   strided chunks, which candle's element-wise ops handle slowly).
//!
//! Options: the token table can stay on disk and be read row by row (`TokEmb::OnDemand`), and the
//! linear layers can be quantized to GGML Q8_0 (candle `QMatMul`, weight-only; approximate).

use std::sync::Arc;

use candle_core::quantized::{GgmlDType, QMatMul, QTensor};
use candle_core::{D, DType, Device, IndexOp, Module, Result, Tensor, bail};
use candle_nn::{LayerNorm, Linear, VarBuilder, ops::softmax_last_dim, rotary_emb::rope};
use serde::Deserialize;

use crate::stfile::StFile;

pub const TOK_EMB: &str = "embeddings.tok_embeddings.weight";

/// Opt-in per-op wall-clock profile (`SPIKE_PROFILE=1`); CPU ops in candle are synchronous.
pub mod prof {
    use std::{cell::RefCell, sync::OnceLock};
    thread_local! { static ACC: RefCell<Vec<(&'static str, f64, u64)>> = const { RefCell::new(Vec::new()) }; }
    pub fn on() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("SPIKE_PROFILE").is_some())
    }
    pub fn add(name: &'static str, secs: f64) {
        ACC.with_borrow_mut(|v| match v.iter_mut().find(|e| e.0 == name) {
            Some(e) => {
                e.1 += secs;
                e.2 += 1;
            }
            None => v.push((name, secs, 1)),
        })
    }
    /// Returns and clears (op, total seconds, calls).
    pub fn take() -> Vec<(&'static str, f64, u64)> {
        ACC.with_borrow_mut(std::mem::take)
    }
}

macro_rules! p {
    ($name:literal, $e:expr) => {{
        if prof::on() {
            let t = std::time::Instant::now();
            let r = $e;
            prof::add($name, t.elapsed().as_secs_f64());
            r
        } else {
            $e
        }
    }};
}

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

/// A bias-free linear layer: dense (compute dtype) or GGML-quantized weights.
enum Lin {
    Dense(Linear),
    Quant(QMatMul),
}

impl Lin {
    fn new(w: Tensor, quant: Option<GgmlDType>, weights_only: bool) -> Result<Self> {
        Ok(match quant {
            None => Lin::Dense(Linear::new(w, None)),
            Some(q) => {
                // force_contiguous: candle 0.11.1 `QTensor::quantize` reads the storage from its
                // start and ignores the layout offset, so a narrowed view (the gate half of Wi)
                // would silently quantize the wrong rows.
                let qt = QTensor::quantize(&w.to_dtype(DType::F32)?.force_contiguous()?, q)?;
                if weights_only {
                    Lin::Dense(Linear::new(qt.dequantize(w.device())?.to_dtype(w.dtype())?, None))
                } else {
                    Lin::Quant(QMatMul::from_qtensor(qt)?)
                }
            }
        })
    }
    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        match self {
            Lin::Dense(l) => l.forward(x),
            Lin::Quant(q) => q.forward(x),
        }
    }
}

/// The token embedding table: resident in memory, or read row by row from the file.
pub enum TokEmb {
    Resident(Tensor),
    OnDemand(Arc<StFile>),
}

pub struct LoadOpts {
    /// Dtype a resident token table is kept in (the checkpoint stores bf16).
    pub emb_dtype: DType,
    pub quant: Option<GgmlDType>,
    /// With `quant`: dequantize the weights again at load and run dense f32 matmuls, which
    /// isolates the weight rounding from candle's on-the-fly activation quantization.
    pub weights_only: bool,
    pub max_len: usize,
    /// Read token embedding rows from this file instead of keeping the table resident.
    pub tok_file: Option<Arc<StFile>>,
}

struct Layer {
    attn_norm: Option<LayerNorm>,
    wqkv: Lin,
    wo: Lin,
    mlp_norm: LayerNorm,
    wi_act: Lin,
    wi_gate: Lin,
    mlp_wo: Lin,
    local: bool,
}

pub struct Granite {
    tok_emb: TokEmb,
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
    /// `vb` must have the compute dtype.
    pub fn load(vb: VarBuilder, cfg: &Config, o: &LoadOpts) -> Result<Self> {
        let max_len = o.max_len;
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
        let tok_emb = match &o.tok_file {
            Some(f) => TokEmb::OnDemand(f.clone()),
            None => TokEmb::Resident(vb.clone().set_dtype(o.emb_dtype).get((cfg.vocab_size, h), TOK_EMB)?),
        };
        let inter = cfg.intermediate_size;
        // SPIKE_QUANT_ONLY=<substring>: quantize only the weights whose full name contains it.
        let only = std::env::var("SPIKE_QUANT_ONLY").ok();
        let pick = |full: String| match (&only, o.quant) {
            (Some(sub), Some(_)) if !full.contains(sub.as_str()) => None,
            _ => o.quant,
        };
        let lin = |v: &VarBuilder, i: usize, shape: (usize, usize), name: &str| {
            Lin::new(v.get(shape, name)?, pick(format!("layers.{i}.{name}")), o.weights_only)
        };
        let emb_norm = layer_norm(vb.pp("embeddings.norm"), h, cfg.norm_eps)?;
        let mut layers = Vec::with_capacity(cfg.num_hidden_layers);
        for i in 0..cfg.num_hidden_layers {
            let lv = vb.pp(format!("layers.{i}"));
            let wi = lv.get((2 * inter, h), "mlp.Wi.weight")?;
            layers.push(Layer {
                // Layer 0 has no attention norm (nn.Identity in transformers).
                attn_norm: if i == 0 { None } else { Some(layer_norm(lv.pp("attn_norm"), h, cfg.norm_eps)?) },
                wqkv: lin(&lv, i, (3 * h, h), "attn.Wqkv.weight")?,
                wo: lin(&lv, i, (h, h), "attn.Wo.weight")?,
                mlp_norm: layer_norm(lv.pp("mlp_norm"), h, cfg.norm_eps)?,
                // transformers: `input, gate = Wi(x).chunk(2)`, so rows [0, inter) feed the activation.
                wi_act: Lin::new(wi.narrow(0, 0, inter)?.contiguous()?, pick(format!("layers.{i}.mlp.Wi.act")), o.weights_only)?,
                wi_gate: Lin::new(wi.narrow(0, inter, inter)?.contiguous()?, pick(format!("layers.{i}.mlp.Wi.gate")), o.weights_only)?,
                mlp_wo: lin(&lv, i, (h, inter), "mlp.Wo.weight")?,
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
        let rows = match &self.tok_emb {
            TokEmb::Resident(t) => p!("embedding lookup", t.index_select(&ids.flatten_all()?, 0))?,
            TokEmb::OnDemand(f) => p!("embedding lookup", f.rows(TOK_EMB, &ids.flatten_all()?.to_vec1::<u32>()?))?,
        };
        let mut x = rows
            .to_dtype(self.dtype)?
            .reshape((b, s, h))?;
        x = p!("norm", x.apply(&self.emb_norm))?;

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
        let t_mask = std::time::Instant::now();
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
        if prof::on() {
            prof::add("build masks", t_mask.elapsed().as_secs_f64());
        }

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
            Some(n) => p!("norm", x.apply(n))?,
            None => x.clone(),
        };
        let qkv = p!("linear qkv", l.wqkv.forward(&xn))?
            .reshape((b, s, 3, self.heads, self.head_dim))?
            .permute((2, 0, 3, 1, 4))?;
        let scale = (self.head_dim as f64).powf(-0.5);
        let q = p!("split qkv (copy)", qkv.get(0)? * scale)?;
        let k = p!("split qkv (copy)", qkv.get(1)?.contiguous())?;
        let v = p!("split qkv (copy)", qkv.get(2)?.contiguous())?;
        let q = p!("rope", rope.apply(&q))?;
        let k = p!("rope", rope.apply(&k))?;
        let (q, sq) = if cls_only { (q.narrow(2, 0, 1)?, 1) } else { (q, s) };
        let mut att = p!("matmul q.k", q.matmul(&k.t()?))?;
        if let Some(m) = mask {
            let m = if m.dim(2)? > sq { m.narrow(2, 0, sq)? } else { m.clone() };
            att = p!("mask add", att.broadcast_add(&m))?;
        }
        let att = p!("softmax", softmax_last_dim(&att))?;
        let y = p!("matmul att.v", att.matmul(&v))?;
        let y = p!("merge heads (copy)", y.transpose(1, 2)?.reshape((b, sq, h)))?;
        let y = p!("linear attn out", l.wo.forward(&y))?;
        let x = if cls_only { x.narrow(1, 0, 1)? } else { x.clone() };
        let x = p!("residual add", x + y)?;
        let hn = p!("norm", x.apply(&l.mlp_norm))?;
        let a = p!("linear mlp in", l.wi_act.forward(&hn))?;
        let gate = p!("linear mlp in", l.wi_gate.forward(&hn))?;
        let a = p!("activation", match self.act {
            Act::Silu => a.silu(),
            Act::GeluErf => a.gelu_erf(),
        })?;
        let g = p!("gate mul", a * gate)?;
        let o = p!("linear mlp out", l.mlp_wo.forward(&g))?;
        p!("residual add", x + o)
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
