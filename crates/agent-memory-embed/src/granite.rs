//! Our ModernBERT encoder for granite-embedding-97m-multilingual-r2 on candle (CPU, f32), ported
//! from spike S-2 (`spikes/embed-candle/src/granite.rs`, cosine 1.000000 against the reference).
//!
//! Why not `candle-transformers`' ModernBERT (S-2: min cosine 0.714 as is): it hard-codes GeGLU
//! while this model uses SiLU, computes its rope tables in the weight dtype, and expects a
//! `model.` prefix the checkpoint does not have. Exact changes kept from the spike: the token table
//! stays on disk and only looked-up rows are read (pread) and converted to f32; LayerNorm gets a
//! zero bias so candle takes its fused kernel; masks are built once per forward and skipped when
//! they are no-ops; the last layer computes attention and the MLP for the CLS position only (CLS
//! pooling discards the rest); `Wi` is split at load into its activation and gate halves.
//! Quantization and the spike's profiling are not ported (f32 only, plan §3).

use std::sync::Arc;

use candle_core::{bail, DType, Device, IndexOp, Module, Result, Tensor, D};
use candle_nn::{ops::softmax_last_dim, rotary_emb::rope, LayerNorm, Linear, VarBuilder};

use crate::stfile::StFile;

mod attention;
#[cfg(target_arch = "x86_64")]
mod short;

// Recall's default 32-token cut counts content IDs. Granite adds a start and end ID.
const SHORT_QUERY_TOKENS: usize = 34;

fn project(layer: &Linear, input: &Tensor, _short: bool) -> Result<Tensor> {
    #[cfg(target_arch = "x86_64")]
    if _short {
        if let Some(y) = short::project(layer, input)? {
            return Ok(y);
        }
    }
    layer.forward(input)
}

pub const TOK_EMB: &str = "embeddings.tok_embeddings.weight";

/// The fields of `config.json` the port reads.
#[derive(Debug, Clone)]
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
    pub biases: bool,
}

impl Config {
    pub fn parse(json: &[u8]) -> Result<Config> {
        let v: serde_json::Value = serde_json::from_slice(json).map_err(candle_core::Error::wrap)?;
        let u = |k: &str| -> Result<usize> {
            v[k].as_u64()
                .map(|x| x as usize)
                .ok_or_else(|| candle_core::Error::Msg(format!("config.json: {k}")))
        };
        let f = |k: &str| -> Result<f64> { v[k].as_f64().ok_or_else(|| candle_core::Error::Msg(format!("config.json: {k}"))) };
        let b = |k: &str| v[k].as_bool().unwrap_or(false);
        Ok(Config {
            vocab_size: u("vocab_size")?,
            hidden_size: u("hidden_size")?,
            num_hidden_layers: u("num_hidden_layers")?,
            num_attention_heads: u("num_attention_heads")?,
            intermediate_size: u("intermediate_size")?,
            norm_eps: f("norm_eps")?,
            global_attn_every_n_layers: u("global_attn_every_n_layers")?,
            global_rope_theta: f("global_rope_theta")?,
            local_attention: u("local_attention")?,
            local_rope_theta: f("local_rope_theta")?,
            hidden_activation: v["hidden_activation"].as_str().unwrap_or_default().to_string(),
            pad_token_id: u("pad_token_id")? as u32,
            biases: b("norm_bias") || b("attention_bias") || b("mlp_bias"),
        })
    }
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
    /// Tables for positions `0..max_len`, computed in f32 as transformers does.
    fn new(theta: f64, head_dim: usize, max_len: usize, dev: &Device) -> Result<Self> {
        let half = head_dim / 2;
        let inv: Vec<f32> = (0..half)
            .map(|i| 1.0 / (theta as f32).powf((2 * i) as f32 / head_dim as f32))
            .collect();
        let mut cos = Vec::with_capacity(max_len * half);
        let mut sin = Vec::with_capacity(max_len * half);
        for t in 0..max_len {
            for f in &inv {
                let a = t as f32 * f;
                cos.push(a.cos());
                sin.push(a.sin());
            }
        }
        Ok(Self {
            cos: Tensor::from_vec(cos, (max_len, half), dev)?,
            sin: Tensor::from_vec(sin, (max_len, half), dev)?,
        })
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
    wi_act: Linear,
    wi_gate: Linear,
    mlp_wo: Linear,
    local: bool,
}

/// The encoder.
pub struct Granite {
    tok_emb: Arc<StFile>,
    emb_norm: LayerNorm,
    layers: Vec<Layer>,
    final_norm: LayerNorm,
    global_rope: Rope,
    local_rope: Rope,
    act: Act,
    heads: usize,
    head_dim: usize,
    half_window: usize,
    pub max_len: usize,
}

impl Granite {
    /// Reads every encoder tensor with pread (f32) and keeps the token table on disk.
    pub fn load(file: Arc<StFile>, cfg: &Config, max_len: usize) -> Result<Self> {
        if cfg.biases {
            bail!("biases are not supported by this port");
        }
        let act = match cfg.hidden_activation.as_str() {
            "silu" | "swish" => Act::Silu,
            "gelu" => Act::GeluErf,
            a => bail!("unsupported activation {a}"),
        };
        let mut ts = std::collections::HashMap::new();
        for name in file.names().filter(|n| n.as_str() != TOK_EMB) {
            ts.insert(name.clone(), file.tensor(name)?);
        }
        let dev = Device::Cpu;
        let vb = VarBuilder::from_tensors(ts, DType::F32, &dev);
        let h = cfg.hidden_size;
        let head_dim = h / cfg.num_attention_heads;
        let inter = cfg.intermediate_size;
        let mut layers = Vec::with_capacity(cfg.num_hidden_layers);
        for i in 0..cfg.num_hidden_layers {
            let lv = vb.pp(format!("layers.{i}"));
            let wi = lv.get((2 * inter, h), "mlp.Wi.weight")?;
            layers.push(Layer {
                // Layer 0 has no attention norm (nn.Identity in transformers).
                attn_norm: if i == 0 {
                    None
                } else {
                    Some(layer_norm(lv.pp("attn_norm"), h, cfg.norm_eps)?)
                },
                wqkv: Linear::new(lv.get((3 * h, h), "attn.Wqkv.weight")?, None),
                wo: Linear::new(lv.get((h, h), "attn.Wo.weight")?, None),
                mlp_norm: layer_norm(lv.pp("mlp_norm"), h, cfg.norm_eps)?,
                // transformers: `input, gate = Wi(x).chunk(2)`: rows [0, inter) feed the activation.
                wi_act: Linear::new(wi.narrow(0, 0, inter)?.contiguous()?, None),
                wi_gate: Linear::new(wi.narrow(0, inter, inter)?.contiguous()?, None),
                mlp_wo: Linear::new(lv.get((h, inter), "mlp.Wo.weight")?, None),
                local: i % cfg.global_attn_every_n_layers != 0,
            });
        }
        Ok(Self {
            tok_emb: file,
            emb_norm: layer_norm(vb.pp("embeddings.norm"), h, cfg.norm_eps)?,
            layers,
            final_norm: layer_norm(vb.pp("final_norm"), h, cfg.norm_eps)?,
            global_rope: Rope::new(cfg.global_rope_theta, head_dim, max_len, &dev)?,
            local_rope: Rope::new(cfg.local_rope_theta, head_dim, max_len, &dev)?,
            act,
            heads: cfg.num_attention_heads,
            head_dim,
            half_window: cfg.local_attention / 2,
            max_len,
        })
    }

    /// `ids`: (batch, seq) u32. `mask`: (batch, seq) with 1 for tokens and 0 for padding, or
    /// `None` when nothing is padded. Returns L2-normalised CLS embeddings, (batch, hidden) f32.
    pub fn embed(&self, ids: &Tensor, mask: Option<&Tensor>) -> Result<Tensor> {
        self.forward(ids, mask, false)
    }

    pub(crate) fn forward(&self, ids: &Tensor, mask: Option<&Tensor>, query: bool) -> Result<Tensor> {
        let (b, s) = ids.dims2()?;
        let short = query && b == 1 && (1..=SHORT_QUERY_TOKENS).contains(&s);
        if s > self.max_len {
            bail!("sequence of {s} tokens exceeds the {} the rope tables cover", self.max_len);
        }
        let h = self.heads * self.head_dim;
        let rows = self.tok_emb.rows(TOK_EMB, &ids.flatten_all()?.to_vec1::<u32>()?)?;
        let mut x = rows.to_dtype(DType::F32)?.reshape((b, s, h))?;
        x = x.apply(&self.emb_norm)?;
        // Additive masks with finite values, so fully masked rows stay finite.
        let neg = -1.0e9f64;
        let global = match mask {
            Some(m) => Some((m.to_dtype(DType::F32)?.affine(-1.0, 1.0)? * neg)?.reshape((b, 1, 1, s))?),
            None => None,
        };
        let local = if s > self.half_window + 1 {
            let w = self.half_window as i64;
            let v: Vec<f32> = (0..s as i64)
                .flat_map(|i| (0..s as i64).map(move |j| if (i - j).abs() > w { neg as f32 } else { 0.0 }))
                .collect();
            let lm = Tensor::from_vec(v, (1, 1, s, s), ids.device())?;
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
            x = self.layer(layer, &x, m, rope, i + 1 == n, short)?;
        }
        let cls = x.apply(&self.final_norm)?.i((.., 0, ..))?;
        cls.broadcast_div(&cls.sqr()?.sum_keepdim(D::Minus1)?.sqrt()?)
    }

    fn layer(&self, l: &Layer, x: &Tensor, mask: Option<&Tensor>, rope: &Rope, cls_only: bool, short: bool) -> Result<Tensor> {
        let (b, s, h) = x.dims3()?;
        let xn = match &l.attn_norm {
            Some(n) => x.apply(n)?,
            None => x.clone(),
        };
        let qkv = project(&l.wqkv, &xn, short)?
            .reshape((b, s, 3, self.heads, self.head_dim))?
            .permute((2, 0, 3, 1, 4))?;
        let scale = (self.head_dim as f64).powf(-0.5);
        let q = qkv.get(0)?;
        let q = if short && cls_only { q.narrow(2, 0, 1)? } else { q };
        let q = (q * scale)?;
        let k = qkv.get(1)?.contiguous()?;
        let v = qkv.get(2)?.contiguous()?;
        let q = rope.apply(&q)?;
        let k = rope.apply(&k)?;
        let (q, sq) = if cls_only { (q.narrow(2, 0, 1)?, 1) } else { (q, s) };
        let mut att = attention::scores(&q, &k, short)?;
        if let Some(m) = mask {
            let m = if m.dim(2)? > sq { m.narrow(2, 0, sq)? } else { m.clone() };
            att = att.broadcast_add(&m)?;
        }
        let att = softmax_last_dim(&att)?;
        let y = attention::apply(&att, &v, short)?.transpose(1, 2)?.reshape((b, sq, h))?;
        let y = project(&l.wo, &y, short)?;
        let x = if cls_only { x.narrow(1, 0, 1)? } else { x.clone() };
        let x = (x + y)?;
        let hn = x.apply(&l.mlp_norm)?;
        let a = project(&l.wi_act, &hn, short)?;
        let gate = project(&l.wi_gate, &hn, short)?;
        let a = match self.act {
            Act::Silu => a.silu()?,
            Act::GeluErf => a.gelu_erf()?,
        };
        let o = project(&l.mlp_wo, &(a * gate)?, short)?;
        x + o
    }
}

/// Packs token id sequences into (ids, mask); the mask is `None` when no padding was needed.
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
    let mask = if padded {
        Some(Tensor::from_vec(mask, (batch.len(), s), dev)?)
    } else {
        None
    };
    Ok((ids, mask))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use crate::{model_or_skip, EmbedConfig, GraniteEmbedder};

    #[test]
    fn query_encoder_matches_general_encoder_at_the_actual_token_boundaries() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let default = Path::new("spikes/embed-candle/models/granite");
        let Some(dir) = model_or_skip(&root, Some(default), "the Granite query encoder parity test") else {
            return;
        };
        let encoder = GraniteEmbedder::load(&EmbedConfig {
            model_dir: Some(dir),
            ..Default::default()
        })
        .unwrap();
        let seed = "¿Dónde quedó el tren? Ask Zoë about the library opening and check whether it moved. ";
        let seed_ids = encoder.token_ids(&seed.repeat(4)).unwrap();
        let eos = *seed_ids.last().unwrap();
        assert!(seed_ids.len() > super::SHORT_QUERY_TOKENS + 1);

        for tokens in [8, 16, 24, 25, 32, 33, 34, 35] {
            let mut ids = seed_ids[..tokens - 1].to_vec();
            ids.push(eos);
            let batch = [ids];
            let (query, general) = encoder
                .query_pool
                .install(|| (encoder.run_ids(&batch, true).unwrap(), encoder.run_ids(&batch, false).unwrap()));
            let pairs = query[0].iter().zip(&general[0]);
            let max_diff = pairs.clone().map(|(x, y)| (x - y).abs()).fold(0.0_f32, f32::max);
            let cosine: f32 = pairs.map(|(x, y)| x * y).sum();
            assert!(
                max_diff < 1e-4 && cosine > 0.99999,
                "{tokens} tokens: max difference {max_diff}, cosine {cosine}"
            );
        }
    }
}
