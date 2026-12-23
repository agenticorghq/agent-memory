//! Pure-Rust CPU quantized Qwen2 / Qwen2.5 decoder over GGUF (`candle_core::quantized`).
//!
//! Uses `candle-core`'s built-in NEON (`BlockQ4_0x4` / `Q8_0`) and AVX quantized GEMV/GEMM
//! kernels, fused shared-LHS projections (`gemv_fused_shared_lhs`), zero-copy GQA decode, and
//! cloneable prefix KV caches — zero `unsafe`, zero external server, zero extra crates.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::Arc;

use candle_core::quantized::{gguf_file, GgmlDType, QMatMul, QTensor};
use candle_core::{bail, DType, Device, Error, Module, Result, Tensor, D};
use candle_nn::ops::{rms_norm, silu, softmax_last_dim};
use candle_nn::rotary_emb::rope;

use crate::granite::short::{PackedInput, PackedWeight};
use crate::stfile::StFile;

/// Qwen2 / Qwen2.5 model hyperparameters stored in GGUF metadata.
#[derive(Debug, Clone)]
pub struct QwenConfig {
    pub vocab_size: usize,
    pub hidden_size: usize,
    pub intermediate_size: usize,
    pub num_hidden_layers: usize,
    pub num_attention_heads: usize,
    pub num_key_value_heads: usize,
    pub head_dim: usize,
    pub rms_norm_eps: f32,
    pub rope_theta: f32,
    pub max_position_embeddings: usize,
    pub eos_token_ids: Vec<u32>,
}

impl QwenConfig {
    pub fn head_dim(&self) -> usize {
        self.head_dim
    }

    pub fn from_hf_json(bytes: &[u8]) -> Result<Self> {
        let v: serde_json::Value = serde_json::from_slice(bytes).map_err(Error::wrap)?;
        let req_usize = |k: &str| -> Result<usize> {
            v.get(k)
                .and_then(|x| x.as_u64())
                .map(|x| x as usize)
                .ok_or_else(|| Error::Msg(format!("config.json missing {k}")))
        };
        let eos_token_ids = match v.get("eos_token_id") {
            Some(serde_json::Value::Number(n)) => n.as_u64().map(|x| vec![x as u32]).unwrap_or_default(),
            Some(serde_json::Value::Array(arr)) => arr.iter().filter_map(|x| x.as_u64().map(|n| n as u32)).collect(),
            _ => vec![151_645, 151_643],
        };
        let hidden_size = req_usize("hidden_size")?;
        let num_attention_heads = req_usize("num_attention_heads")?;
        let head_dim = v
            .get("head_dim")
            .and_then(|x| x.as_u64())
            .map(|x| x as usize)
            .unwrap_or(hidden_size / num_attention_heads);
        Ok(Self {
            vocab_size: req_usize("vocab_size")?,
            hidden_size,
            intermediate_size: req_usize("intermediate_size")?,
            num_hidden_layers: req_usize("num_hidden_layers")?,
            num_attention_heads,
            num_key_value_heads: req_usize("num_key_value_heads")?,
            head_dim,
            rms_norm_eps: v.get("rms_norm_eps").and_then(|x| x.as_f64()).unwrap_or(1e-6) as f32,
            rope_theta: v.get("rope_theta").and_then(|x| x.as_f64()).unwrap_or(1_000_000.0) as f32,
            max_position_embeddings: v.get("max_position_embeddings").and_then(|x| x.as_u64()).unwrap_or(4096) as usize,
            eos_token_ids,
        })
    }

    fn from_gguf(content: &gguf_file::Content) -> Result<Self> {
        let md = &content.metadata;
        let get_u32 = |k: &str| -> Result<usize> {
            match md.get(k) {
                Some(gguf_file::Value::U32(v)) => Ok(*v as usize),
                Some(gguf_file::Value::U64(v)) => Ok(*v as usize),
                Some(gguf_file::Value::I32(v)) => Ok(*v as usize),
                _ => bail!("gguf metadata missing u32 key {k}"),
            }
        };
        let get_f32 = |k: &str, default: f32| -> f32 {
            match md.get(k) {
                Some(gguf_file::Value::F32(v)) => *v,
                Some(gguf_file::Value::F64(v)) => *v as f32,
                _ => default,
            }
        };
        let eos_token_ids = match md.get("qwen2.eos_token_ids") {
            Some(gguf_file::Value::Array(arr)) => arr
                .iter()
                .filter_map(|v| match v {
                    gguf_file::Value::U32(n) => Some(*n),
                    gguf_file::Value::I32(n) => Some(*n as u32),
                    _ => None,
                })
                .collect(),
            _ => vec![151_645, 151_643],
        };
        let hidden_size = get_u32("qwen2.embedding_length")?;
        let num_attention_heads = get_u32("qwen2.attention.head_count")?;
        let head_dim = get_u32("qwen2.attention.key_length").unwrap_or(hidden_size / num_attention_heads);
        Ok(Self {
            vocab_size: get_u32("qwen2.vocab_size")?,
            hidden_size,
            intermediate_size: get_u32("qwen2.feed_forward_length")?,
            num_hidden_layers: get_u32("qwen2.block_count")?,
            num_attention_heads,
            num_key_value_heads: get_u32("qwen2.attention.head_count_kv")?,
            head_dim,
            rms_norm_eps: get_f32("qwen2.attention.layer_norm_rms_epsilon", 1e-6),
            rope_theta: get_f32("qwen2.rope.freq_base", 1_000_000.0),
            max_position_embeddings: get_u32("qwen2.context_length").unwrap_or(4096),
            eos_token_ids,
        })
    }
}

/// Per-layer KV cache (`[1, n_kv_heads, seq_len, head_dim]`). Cloning is O(1) via `Tensor` Arcs,
/// allowing the constant system-prompt KV prefix to be reused across every curation call.
#[derive(Clone, Debug)]
pub struct KvCache {
    layers: Vec<Option<(Tensor, Tensor)>>,
}

impl KvCache {
    pub fn new(num_layers: usize) -> Self {
        Self {
            layers: vec![None; num_layers],
        }
    }

    pub fn seq_len(&self) -> usize {
        self.layers
            .first()
            .and_then(|o| o.as_ref())
            .and_then(|(k, _)| k.dim(2).ok())
            .unwrap_or(0)
    }
}

/// Some tokens, and what the model has read before them.
pub struct Part<'a> {
    pub tokens: &'a [u32],
    pub cache: &'a mut KvCache,
}

/// Where a [`Part`] lies among all tokens of a pass, and what its attention needs.
struct Span {
    at: usize,
    len: usize,
    cos: Tensor,
    sin: Tensor,
    mask: Option<Tensor>,
}

/// The weights of one matrix product. candle's fast kernels want widths that are multiples of 256, which the 896 of
/// Qwen2.5 0.5B is not. Where the integer kernel of the embedder runs, it does the work instead, on the same
/// weights with one scale per row in place of one per 32 values.
enum Linear {
    Packed(PackedWeight),
    Gguf(QMatMul),
}

impl Linear {
    fn new(weights: QTensor) -> Result<Self> {
        let (outputs, depth) = weights.shape().dims2()?;
        if weights.dtype() == GgmlDType::Q8_0 && PackedWeight::fits_integers(outputs) {
            let rows: Vec<f32> = weights.dequantize(&Device::Cpu)?.flatten_all()?.to_vec1()?;
            return Ok(Self::Packed(PackedWeight::from_f32_rows_int8(&rows, outputs, depth)));
        }
        Ok(Self::Gguf(QMatMul::from_qtensor(weights)?))
    }

    /// `x` for each token, `[1, tokens, depth]`.
    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let weights = match self {
            Self::Packed(weights) => weights,
            Self::Gguf(weights) => return weights.forward(x),
        };
        let tokens = x.dim(1)?;
        let rows: Vec<f32> = x.flatten_all()?.to_vec1()?;
        let mut y = vec![0.0; tokens * weights.outputs()];
        weights.matmul_single(&rows, tokens, &mut y, false, &mut PackedInput::new());
        Tensor::from_vec(y, (1, tokens, weights.outputs()), &Device::Cpu)
    }
}

struct Layer {
    input_norm: Tensor,
    q_proj: Linear,
    q_bias: Option<Tensor>,
    q_norm: Option<Tensor>,
    k_proj: Linear,
    k_bias: Option<Tensor>,
    k_norm: Option<Tensor>,
    v_proj: Linear,
    v_bias: Option<Tensor>,
    o_proj: Linear,
    post_attn_norm: Tensor,
    gate_proj: Linear,
    up_proj: Linear,
    down_proj: Linear,
}

/// A small change to what some layers look for (`q`) and pass on (`v`), trained for one question. Each is
/// the product of two thin matrices, which is added to the layer's own. The model stays as it is.
pub struct Adapter {
    /// The first layer that has one.
    pub first: usize,
    /// Per layer, of `q` and of `v`.
    pub layers: Vec<[(Tensor, Tensor); 2]>,
}

impl Adapter {
    /// The number of layers up to the last one that has one.
    fn end(&self) -> usize {
        self.first + self.layers.len()
    }
}

/// Quantized Qwen2 / Qwen2.5 causal language model running purely on CPU.
pub struct QwenGguf {
    cfg: QwenConfig,
    embed_tokens: QMatMul,
    lm_head: QMatMul,
    layers: Vec<Layer>,
    final_norm: Tensor,
    cos: Tensor,
    sin: Tensor,
    max_seq: usize,
}

fn precompute_rope(max_seq: usize, head_dim: usize, rope_theta: f32) -> Result<(Tensor, Tensor)> {
    let half = head_dim / 2;
    let inv_freq: Vec<f32> = (0..half)
        .map(|i| 1.0f32 / rope_theta.powf((2 * i) as f32 / head_dim as f32))
        .collect();
    let mut cos = Vec::with_capacity(max_seq * half);
    let mut sin = Vec::with_capacity(max_seq * half);
    for pos in 0..max_seq {
        let p = pos as f32;
        for &freq in &inv_freq {
            let angle = p * freq;
            cos.push(angle.cos());
            sin.push(angle.sin());
        }
    }
    let cos = Tensor::from_vec(cos, (max_seq, half), &Device::Cpu)?;
    let sin = Tensor::from_vec(sin, (max_seq, half), &Device::Cpu)?;
    Ok((cos, sin))
}

fn load_qmatmul<R: std::io::Seek + std::io::Read>(ct: &gguf_file::Content, r: &mut R, name: &str) -> Result<QMatMul> {
    let qt = ct.tensor(r, name, &Device::Cpu)?;
    QMatMul::from_qtensor(qt)
}

fn load_linear<R: std::io::Seek + std::io::Read>(ct: &gguf_file::Content, r: &mut R, name: &str) -> Result<Linear> {
    Linear::new(ct.tensor(r, name, &Device::Cpu)?)
}

fn load_f32<R: std::io::Seek + std::io::Read>(ct: &gguf_file::Content, r: &mut R, name: &str) -> Result<Tensor> {
    ct.tensor(r, name, &Device::Cpu)?.dequantize(&Device::Cpu)
}

fn load_opt_f32<R: std::io::Seek + std::io::Read>(ct: &gguf_file::Content, r: &mut R, name: &str) -> Result<Option<Tensor>> {
    if ct.tensor_infos.contains_key(name) {
        Ok(Some(load_f32(ct, r, name)?))
    } else {
        Ok(None)
    }
}

impl QwenGguf {
    /// Loads a quantized Qwen2/Qwen2.5 GGUF file onto CPU.
    pub fn load(path: &Path, max_seq: usize) -> Result<Self> {
        let mut reader = BufReader::new(File::open(path)?);
        let ct = gguf_file::Content::read(&mut reader)?;
        let cfg = QwenConfig::from_gguf(&ct)?;
        let max_seq = max_seq.min(cfg.max_position_embeddings).max(256);

        let embed_qt = Arc::new(ct.tensor(&mut reader, "model.embed_tokens.weight", &Device::Cpu)?);
        let embed_tokens = QMatMul::from_arc(embed_qt.clone())?;
        let lm_head = if ct.tensor_infos.contains_key("lm_head.weight") {
            load_qmatmul(&ct, &mut reader, "lm_head.weight")?
        } else {
            QMatMul::from_arc(embed_qt)?
        };
        let final_norm = load_f32(&ct, &mut reader, "model.norm.weight")?;

        let mut layers = Vec::with_capacity(cfg.num_hidden_layers);
        for i in 0..cfg.num_hidden_layers {
            let p = format!("model.layers.{i}");
            layers.push(Layer {
                input_norm: load_f32(&ct, &mut reader, &format!("{p}.input_layernorm.weight"))?,
                q_proj: load_linear(&ct, &mut reader, &format!("{p}.self_attn.q_proj.weight"))?,
                q_bias: load_opt_f32(&ct, &mut reader, &format!("{p}.self_attn.q_proj.bias"))?,
                q_norm: load_opt_f32(&ct, &mut reader, &format!("{p}.self_attn.q_norm.weight"))?,
                k_proj: load_linear(&ct, &mut reader, &format!("{p}.self_attn.k_proj.weight"))?,
                k_bias: load_opt_f32(&ct, &mut reader, &format!("{p}.self_attn.k_proj.bias"))?,
                k_norm: load_opt_f32(&ct, &mut reader, &format!("{p}.self_attn.k_norm.weight"))?,
                v_proj: load_linear(&ct, &mut reader, &format!("{p}.self_attn.v_proj.weight"))?,
                v_bias: load_opt_f32(&ct, &mut reader, &format!("{p}.self_attn.v_proj.bias"))?,
                o_proj: load_linear(&ct, &mut reader, &format!("{p}.self_attn.o_proj.weight"))?,
                post_attn_norm: load_f32(&ct, &mut reader, &format!("{p}.post_attention_layernorm.weight"))?,
                gate_proj: load_linear(&ct, &mut reader, &format!("{p}.mlp.gate_proj.weight"))?,
                up_proj: load_linear(&ct, &mut reader, &format!("{p}.mlp.up_proj.weight"))?,
                down_proj: load_linear(&ct, &mut reader, &format!("{p}.mlp.down_proj.weight"))?,
            });
        }
        let (cos, sin) = precompute_rope(max_seq, cfg.head_dim(), cfg.rope_theta)?;
        Ok(Self {
            cfg,
            embed_tokens,
            lm_head,
            layers,
            final_norm,
            cos,
            sin,
            max_seq,
        })
    }

    pub fn config(&self) -> &QwenConfig {
        &self.cfg
    }

    pub fn new_cache(&self) -> KvCache {
        KvCache::new(self.cfg.num_hidden_layers)
    }

    /// Runs prefill (`tokens.len() > 1`) or single-token decode (`tokens.len() == 1`), updates
    /// `cache`, and returns the next-token logits `[vocab_size]` on CPU.
    pub fn forward(&self, tokens: &[u32], cache: &mut KvCache) -> Result<Tensor> {
        let state = self.state(tokens, cache)?;
        self.lm_head.forward(&state)?.squeeze(0)?.squeeze(0)
    }

    /// As [`Self::forward`], but returns the normed state of the last token, `[1, 1, hidden]`.
    pub fn state(&self, tokens: &[u32], cache: &mut KvCache) -> Result<Tensor> {
        let h = self.run(&mut [Part { tokens, cache }], self.layers.len(), None)?;
        rms_norm(&h.narrow(1, tokens.len() - 1, 1)?, &self.final_norm, self.cfg.rms_norm_eps)
    }

    /// What the first `layers` layers make of every token of `parts`, one part behind the other, `[1, tokens,
    /// hidden]`. The later ones do not run, so only another call with as many can go on with the caches.
    pub fn read(&self, parts: &mut [Part<'_>], layers: usize) -> Result<Tensor> {
        self.run(parts, layers, None)
    }

    /// As [`Self::read`], up to the last layer with an `adapter`, each part from its start.
    pub fn adapted_states(&self, parts: &[&[u32]], adapter: &Adapter) -> Result<Tensor> {
        let mut caches = vec![self.new_cache(); parts.len()];
        let mut parts: Vec<Part<'_>> = parts
            .iter()
            .zip(&mut caches)
            .map(|(tokens, cache)| Part { tokens, cache })
            .collect();
        self.run(&mut parts, adapter.end(), Some(adapter))
    }

    /// Fetching the weights takes as long as multiplying a dozen tokens, so texts that have nothing to do with each
    /// other share it. Each only attends to its own past.
    fn run(&self, parts: &mut [Part<'_>], layers: usize, adapter: Option<&Adapter>) -> Result<Tensor> {
        let mut spans = Vec::with_capacity(parts.len());
        let mut end = 0;
        for part in parts.iter() {
            let (past, len) = (part.cache.seq_len(), part.tokens.len());
            if len == 0 {
                bail!("forward called with empty token slice");
            }
            if past + len > self.max_seq {
                bail!("sequence length {} exceeds max_seq {}", past + len, self.max_seq);
            }
            spans.push(Span {
                at: end,
                len,
                cos: self.cos.narrow(0, past, len)?.contiguous()?,
                sin: self.sin.narrow(0, past, len)?.contiguous()?,
                mask: causal_mask(past, len)?,
            });
            end += len;
        }
        let tokens: Vec<u32> = parts.iter().flat_map(|p| p.tokens).copied().collect();
        // `[tokens, hidden]` -> `[1, tokens, hidden]`
        let ids = Tensor::new(tokens, &Device::Cpu)?;
        let mut h = self.embed_tokens.embedding(&ids)?.unsqueeze(0)?;

        for (idx, layer) in self.layers.iter().take(layers).enumerate() {
            let residual = h.clone();
            let norm = rms_norm(&h, &layer.input_norm, self.cfg.rms_norm_eps)?;

            let mut q = layer.q_proj.forward(&norm)?;
            let mut k = layer.k_proj.forward(&norm)?;
            let mut v = layer.v_proj.forward(&norm)?;
            if let Some(b) = &layer.q_bias {
                q = q.broadcast_add(b)?;
            }
            if let Some(b) = &layer.k_bias {
                k = k.broadcast_add(b)?;
            }
            if let Some(b) = &layer.v_bias {
                v = v.broadcast_add(b)?;
            }
            if let Some([of_q, of_v]) = adapter.and_then(|a| a.layers.get(idx.checked_sub(a.first)?)) {
                q = (q + norm.broadcast_matmul(&of_q.0)?.broadcast_matmul(&of_q.1)?)?;
                v = (v + norm.broadcast_matmul(&of_v.0)?.broadcast_matmul(&of_v.1)?)?;
            }

            let seen = spans.iter().zip(parts.iter_mut()).map(|(span, part)| {
                let own = |x: &Tensor| x.narrow(1, span.at, span.len);
                self.attend(layer, span, [own(&q)?, own(&k)?, own(&v)?], &mut part.cache.layers[idx])
            });
            let attn_out = Tensor::cat(&seen.collect::<Result<Vec<_>>>()?, 1)?;
            h = (residual + layer.o_proj.forward(&attn_out)?)?;

            let residual = h.clone();
            let norm = rms_norm(&h, &layer.post_attn_norm, self.cfg.rms_norm_eps)?;
            let gate = layer.gate_proj.forward(&norm)?;
            let up = layer.up_proj.forward(&norm)?;
            let mlp = layer.down_proj.forward(&(silu(&gate)? * up)?)?;
            h = (residual + mlp)?;
        }

        Ok(h)
    }

    /// What each token of one part takes from the ones before it, `[1, len, heads * head_dim]`.
    fn attend(&self, layer: &Layer, span: &Span, [q, k, v]: [Tensor; 3], past: &mut Option<(Tensor, Tensor)>) -> Result<Tensor> {
        let n_kv = self.cfg.num_key_value_heads;
        let head_dim = self.cfg.head_dim();
        let group = self.cfg.num_attention_heads / n_kv;
        let len = span.len;
        let heads = |x: Tensor, n: usize| x.reshape((1, len, n, head_dim))?.transpose(1, 2)?.contiguous();
        let normed = |x: Tensor, weights: &Option<Tensor>| match weights {
            Some(w) => rms_norm(&x, w, self.cfg.rms_norm_eps),
            None => Ok(x),
        };
        let q = rope(&normed(heads(q, n_kv * group)?, &layer.q_norm)?, &span.cos, &span.sin)?;
        let k = rope(&normed(heads(k, n_kv)?, &layer.k_norm)?, &span.cos, &span.sin)?;
        let v = heads(v, n_kv)?;
        let (k, v) = match past.take() {
            Some((pk, pv)) => (Tensor::cat(&[&pk, &k], 2)?, Tensor::cat(&[&pv, &v], 2)?),
            None => (k, v),
        };
        *past = Some((k.clone(), v.clone()));

        // `group` heads in a row look at the same keys, so they are one matrix: `[n_kv, group * len, head_dim]`.
        let q = q.reshape((n_kv, group * len, head_dim))?;
        let scale = 1.0f64 / (head_dim as f64).sqrt();
        let mut scores = (q.matmul(&k.squeeze(0)?.transpose(1, 2)?)? * scale)?;
        if let Some(mask) = &span.mask {
            let flat = scores.dims3()?;
            scores = scores.reshape((n_kv, group, len, flat.2))?.broadcast_add(mask)?.reshape(flat)?;
        }
        let taken = softmax_last_dim(&scores)?.matmul(&v.squeeze(0)?)?;
        taken
            .reshape((1, n_kv * group, len, head_dim))?
            .transpose(1, 2)?
            .reshape((1, len, n_kv * group * head_dim))
    }

    /// Greedy argmax token id from logits `[vocab_size]`.
    pub fn argmax(logits: &Tensor) -> Result<u32> {
        let idx = logits.argmax(D::Minus1)?.to_scalar::<u32>()?;
        Ok(idx)
    }
}

/// `[len, past + len]`, minus infinity where a token would look at a later one. `None` for a single token.
fn causal_mask(past: usize, len: usize) -> Result<Option<Tensor>> {
    if len == 1 {
        return Ok(None);
    }
    let total = past + len;
    let mut m = vec![0.0f32; len * total];
    for (i, row) in m.chunks_exact_mut(total).enumerate() {
        row[past + i + 1..].fill(f32::NEG_INFINITY);
    }
    Tensor::from_vec(m, (len, total), &Device::Cpu).map(Some)
}

/// Summary returned after converting a HuggingFace safetensors directory into a quantized GGUF.
#[derive(Debug, Clone)]
pub struct QuantizeReport {
    pub tensors: usize,
    pub bytes: u64,
}

/// Quantizes a merged HuggingFace Qwen2/Qwen2.5 safetensors directory (`config.json` +
/// `model.safetensors`) directly into a compact GGUF v2 file using pure Rust (`candle-core`).
pub fn quantize_hf_dir_to_gguf(hf_dir: &Path, out_gguf: &Path, layer_dtype: GgmlDType, embed_dtype: GgmlDType) -> Result<QuantizeReport> {
    let cfg = QwenConfig::from_hf_json(&std::fs::read(hf_dir.join("config.json"))?)?;
    let st = StFile::open(&hf_dir.join("model.safetensors"))?;

    let mut names: Vec<String> = st.names().cloned().collect();
    names.sort();

    let mut quantized: Vec<(String, QTensor)> = Vec::with_capacity(names.len());
    for name in &names {
        let t = st.tensor(name)?.to_dtype(DType::F32)?;
        let dtype = if t.rank() == 2 {
            if name == "model.embed_tokens.weight" || name == "lm_head.weight" {
                embed_dtype
            } else {
                layer_dtype
            }
        } else {
            GgmlDType::F32
        };
        let qt = QTensor::quantize(&t, dtype)?;
        quantized.push((name.clone(), qt));
    }

    let eos_vals: Vec<gguf_file::Value> = cfg.eos_token_ids.iter().map(|&id| gguf_file::Value::U32(id)).collect();
    let md_owned: Vec<(&str, gguf_file::Value)> = vec![
        ("general.architecture", gguf_file::Value::String("qwen2".into())),
        ("qwen2.vocab_size", gguf_file::Value::U32(cfg.vocab_size as u32)),
        ("qwen2.embedding_length", gguf_file::Value::U32(cfg.hidden_size as u32)),
        ("qwen2.feed_forward_length", gguf_file::Value::U32(cfg.intermediate_size as u32)),
        ("qwen2.block_count", gguf_file::Value::U32(cfg.num_hidden_layers as u32)),
        ("qwen2.attention.head_count", gguf_file::Value::U32(cfg.num_attention_heads as u32)),
        (
            "qwen2.attention.head_count_kv",
            gguf_file::Value::U32(cfg.num_key_value_heads as u32),
        ),
        ("qwen2.attention.key_length", gguf_file::Value::U32(cfg.head_dim as u32)),
        ("qwen2.attention.layer_norm_rms_epsilon", gguf_file::Value::F32(cfg.rms_norm_eps)),
        ("qwen2.rope.freq_base", gguf_file::Value::F32(cfg.rope_theta)),
        ("qwen2.context_length", gguf_file::Value::U32(cfg.max_position_embeddings as u32)),
        ("qwen2.eos_token_ids", gguf_file::Value::Array(eos_vals)),
    ];
    let md_refs: Vec<(&str, &gguf_file::Value)> = md_owned.iter().map(|(k, v)| (*k, v)).collect();
    let t_refs: Vec<(&str, &QTensor)> = quantized.iter().map(|(k, v)| (k.as_str(), v)).collect();

    if let Some(parent) = out_gguf.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut out = File::create(out_gguf)?;
    gguf_file::write(&mut out, &md_refs, &t_refs)?;
    let bytes = out.metadata()?.len();
    Ok(QuantizeReport {
        tensors: quantized.len(),
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 896 is the width of Qwen2.5 0.5B. 24 fits no kernel of ours, so candle multiplies there.
    #[test]
    fn every_product_is_close_to_the_exact_one() {
        for (outputs, depth) in [(896, 128), (128, 896), (24, 64)] {
            let values = |n: usize, step: f32| (0..n).map(|i| (i as f32 * step).sin()).collect::<Vec<f32>>();
            let weights = Tensor::from_vec(values(outputs * depth, 0.7), (outputs, depth), &Device::Cpu).unwrap();
            let x = Tensor::from_vec(values(3 * depth, 1.3), (1, 3, depth), &Device::Cpu).unwrap();
            let exact = x.broadcast_matmul(&weights.t().unwrap()).unwrap();
            let linear = Linear::new(QTensor::quantize(&weights, GgmlDType::Q8_0).unwrap()).unwrap();
            let got = linear.forward(&x).unwrap();
            assert_eq!(got.dims(), exact.dims());
            let off = (got - exact).unwrap().abs().unwrap().max_all().unwrap().to_scalar::<f32>().unwrap();
            // The most a product of two such vectors can be.
            let most = depth as f32 / 2.0;
            assert!(off < 0.005 * most, "{outputs} x {depth}: off by {off} of {most}");
        }
    }
}
