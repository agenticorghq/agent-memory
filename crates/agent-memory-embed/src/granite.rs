//! Our ModernBERT encoder for granite-embedding-97m-multilingual-r2 (CPU, f32 accumulation over
//! native packed BF16/F32 weights), evolved from spike S-2 (`cosine >= 0.9999` against PyTorch).
//!
//! Why not `candle-transformers`' ModernBERT (S-2: min cosine 0.714 as is): it hard-codes GeGLU
//! while this model uses SiLU, computes its rope tables in the weight dtype, and expects a
//! `model.` prefix the checkpoint does not have.
//!
//! M18 flat packed architecture:
//! - Token embedding table stays on disk and only looked-up rows are read via `pread`.
//! - Linear weights are pre-packed once at load into `[outputs / 16, depth, 16]` tiles (staying
//!   native BF16 `u16` for BF16 checkpoints, halving encoder RAM and DRAM traffic with lossless
//!   BF16 -> F32 widening in registers).
//! - Single-sequence forward passes run directly on flat reusable `Vec<f32>` scratch buffers with
//!   zero intermediate Candle tensors, fused GLU (`Wi`), and `cls_only` last-layer Q pruning.

use std::sync::Arc;

use candle_core::{bail, Device, Result, Tensor};

use crate::stfile::StFile;

#[cfg(test)]
mod attention;
mod int8;
pub(crate) mod math;
mod pack;
mod pairs;
pub(crate) mod short;

use math::{Act, Attention, LayerNorm};
use short::{PackedInput, PackedWeight};

use crate::quant::WeightQuant;

/// Tokens of one sequence before its attention is split across the pool's threads.
const PARALLEL_ATTENTION: usize = 16;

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

struct Rope {
    cos: Vec<f32>,
    sin: Vec<f32>,
    half: usize,
}

impl Rope {
    /// Tables for positions `0..max_len`, computed in f32 as transformers does.
    fn new(theta: f64, head_dim: usize, max_len: usize) -> Self {
        let half = head_dim / 2;
        let inv: Vec<f32> = (0..half)
            .map(|i| 1.0 / (theta as f32).powf((2 * i) as f32 / head_dim as f32))
            .collect();
        let mut cos = Vec::with_capacity(max_len * half);
        let mut sin = Vec::with_capacity(max_len * half);
        for t in 0..max_len {
            for &f in &inv {
                let a = t as f32 * f;
                cos.push(a.cos());
                sin.push(a.sin());
            }
        }
        Self { cos, sin, half }
    }

    #[inline(always)]
    fn apply_inplace(&self, v: &mut [f32], pos: usize) {
        let half = self.half;
        let c = &self.cos[pos * half..(pos + 1) * half];
        let s = &self.sin[pos * half..(pos + 1) * half];
        let (lo, hi) = v.split_at_mut(half);
        for i in 0..half {
            let x0 = lo[i];
            let x1 = hi[i];
            lo[i] = x0 * c[i] - x1 * s[i];
            hi[i] = x1 * c[i] + x0 * s[i];
        }
    }
}

struct Layer {
    attn_norm: Option<Vec<f32>>,
    wqkv: PackedWeight,
    wo: PackedWeight,
    mlp_norm: Vec<f32>,
    wi_act: PackedWeight,
    wi_gate: PackedWeight,
    mlp_wo: PackedWeight,
    local: bool,
}

fn load_norm(file: &StFile, name: &str, h: usize) -> Result<Vec<f32>> {
    let (dims, vec) = file.f32_vec(name)?;
    if dims != [h] {
        bail!("{name}: expected [{h}], got {dims:?}");
    }
    Ok(vec)
}

fn load_linear(file: &StFile, name: &str, rows: usize, cols: usize, scratch: &mut Vec<u8>, quant: WeightQuant) -> Result<PackedWeight> {
    if rows % 8 != 0 {
        bail!("{name}: output dim {rows} must be a multiple of 8");
    }
    if let Some((r, c)) = file.bf16_matrix_into(name, scratch)? {
        if (r, c) != (rows, cols) {
            bail!("{name}: expected [{rows}, {cols}], got [{r}, {c}]");
        }
        return Ok(quant.pack_bf16(scratch, rows, cols));
    }
    let (dims, raw) = file.f32_vec(name)?;
    if dims != [rows, cols] {
        bail!("{name}: expected [{rows}, {cols}], got {dims:?}");
    }
    Ok(quant.pack_f32(&raw, rows, cols))
}

fn load_wi_split(
    file: &StFile,
    name: &str,
    inter: usize,
    cols: usize,
    scratch: &mut Vec<u8>,
    quant: WeightQuant,
) -> Result<(PackedWeight, PackedWeight)> {
    if inter % 8 != 0 {
        bail!("{name}: intermediate dim {inter} must be a multiple of 8");
    }
    if let Some((r, c)) = file.bf16_matrix_into(name, scratch)? {
        if (r, c) != (2 * inter, cols) {
            bail!("{name}: expected [{}, {cols}], got [{r}, {c}]", 2 * inter);
        }
        let split = inter * cols * 2;
        return Ok((
            quant.pack_bf16(&scratch[..split], inter, cols),
            quant.pack_bf16(&scratch[split..], inter, cols),
        ));
    }
    let (dims, raw) = file.f32_vec(name)?;
    if dims != [2 * inter, cols] {
        bail!("{name}: expected [{}, {cols}], got {dims:?}", 2 * inter);
    }
    let split = inter * cols;
    Ok((
        quant.pack_f32(&raw[..split], inter, cols),
        quant.pack_f32(&raw[split..], inter, cols),
    ))
}

fn layer_norm(rows: &mut [f32], gain: &[f32], eps: f32) {
    math::run(LayerNorm {
        rows,
        gain,
        bias: None,
        eps,
    });
}

/// Reusable scratch buffers for a single or ragged-batch forward pass (zero per-layer heap churn).
struct Scratch {
    raw_emb: Vec<u8>,
    x: Vec<f32>,
    xn: Vec<f32>,
    qkv: Vec<f32>,
    attn_out: Vec<f32>,
    mid: Vec<f32>,
    xp: PackedInput,
    matmul: Vec<f32>,
    scores: Vec<f32>,
}

impl Scratch {
    fn new(total_tokens: usize, max_seq: usize, h: usize, inter: usize) -> Self {
        Self {
            raw_emb: Vec::new(),
            x: Vec::with_capacity(total_tokens * h),
            xn: vec![0.0; total_tokens * h],
            qkv: vec![0.0; total_tokens * 3 * h],
            attn_out: vec![0.0; total_tokens * h],
            mid: vec![0.0; total_tokens * inter],
            xp: PackedInput::new(),
            matmul: Vec::new(),
            scores: vec![0.0; max_seq],
        }
    }
}

/// The encoder.
pub struct Granite {
    tok_emb: Arc<StFile>,
    emb_norm: Vec<f32>,
    layers: Vec<Layer>,
    final_norm: Vec<f32>,
    global_rope: Rope,
    local_rope: Rope,
    act: Act,
    heads: usize,
    head_dim: usize,
    inter: usize,
    norm_eps: f32,
    half_window: usize,
    pub max_len: usize,
}

impl Granite {
    /// Reads every encoder tensor with pread into pre-packed tiles (INT8, or the
    /// file's own BF16/F32) and keeps the token table on disk.
    pub fn load(file: Arc<StFile>, cfg: &Config, max_len: usize, quant: WeightQuant) -> Result<Self> {
        if cfg.biases {
            bail!("biases are not supported by this port");
        }
        let act = match cfg.hidden_activation.as_str() {
            "silu" | "swish" => Act::Silu,
            "gelu" => Act::GeluErf,
            a => bail!("unsupported activation {a}"),
        };
        let h = cfg.hidden_size;
        let head_dim = h / cfg.num_attention_heads;
        let inter = cfg.intermediate_size;
        let emb_norm = load_norm(&file, "embeddings.norm.weight", h)?;
        let final_norm = load_norm(&file, "final_norm.weight", h)?;
        let mut scratch = Vec::new();
        let mut layers = Vec::with_capacity(cfg.num_hidden_layers);
        for i in 0..cfg.num_hidden_layers {
            let p = format!("layers.{i}");
            let attn_norm = if i == 0 {
                None
            } else {
                Some(load_norm(&file, &format!("{p}.attn_norm.weight"), h)?)
            };
            let wqkv = load_linear(&file, &format!("{p}.attn.Wqkv.weight"), 3 * h, h, &mut scratch, quant)?;
            let wo = load_linear(&file, &format!("{p}.attn.Wo.weight"), h, h, &mut scratch, quant)?;
            let mlp_norm = load_norm(&file, &format!("{p}.mlp_norm.weight"), h)?;
            let (wi_act, wi_gate) = load_wi_split(&file, &format!("{p}.mlp.Wi.weight"), inter, h, &mut scratch, quant)?;
            let mlp_wo = load_linear(&file, &format!("{p}.mlp.Wo.weight"), h, inter, &mut scratch, quant)?;
            layers.push(Layer {
                attn_norm,
                wqkv,
                wo,
                mlp_norm,
                wi_act,
                wi_gate,
                mlp_wo,
                local: i % cfg.global_attn_every_n_layers != 0,
            });
        }
        drop(scratch);
        Ok(Self {
            tok_emb: file,
            emb_norm,
            layers,
            final_norm,
            global_rope: Rope::new(cfg.global_rope_theta, head_dim, max_len),
            local_rope: Rope::new(cfg.local_rope_theta, head_dim, max_len),
            act,
            heads: cfg.num_attention_heads,
            head_dim,
            inter,
            norm_eps: cfg.norm_eps as f32,
            half_window: cfg.local_attention / 2,
            max_len,
        })
    }

    /// Embeds one unpadded token-id sequence directly on flat scratch buffers and returns its
    /// L2-normalised CLS embedding (`hidden` f32 values).
    pub(crate) fn embed_sequence(&self, ids: &[u32]) -> Result<Vec<f32>> {
        let mut out = self.embed_batch(&[ids])?;
        Ok(out.pop().unwrap_or_default())
    }

    /// Embeds a ragged batch of unpadded token-id sequences, sharing every linear projection across
    /// all tokens in the batch (zero padding waste, amortized weight reads) and computing attention
    /// per sequence. Output is bit-identical to embedding each sequence independently.
    pub(crate) fn embed_batch(&self, seqs: &[&[u32]]) -> Result<Vec<Vec<f32>>> {
        if seqs.is_empty() {
            return Ok(Vec::new());
        }
        let mut total_tokens = 0usize;
        let mut max_seq = 0usize;
        let mut spans: Vec<(usize, usize)> = Vec::with_capacity(seqs.len());
        let mut flat_ids: Vec<u32> = Vec::new();
        for &seq in seqs {
            let s = seq.len();
            if s == 0 || s > self.max_len {
                bail!("sequence of {s} tokens outside 1..={}", self.max_len);
            }
            spans.push((total_tokens, s));
            total_tokens += s;
            max_seq = max_seq.max(s);
            flat_ids.extend_from_slice(seq);
        }
        let h = self.heads * self.head_dim;
        let mut sc = Scratch::new(total_tokens, max_seq, h, self.inter);
        self.tok_emb.rows_f32(TOK_EMB, &flat_ids, &mut sc.raw_emb, &mut sc.x)?;
        layer_norm(&mut sc.x, &self.emb_norm, self.norm_eps);

        let n_layers = self.layers.len();
        let scale = (self.head_dim as f32).powf(-0.5);
        for (i, layer) in self.layers.iter().enumerate() {
            let cls_only = i + 1 == n_layers;
            let rope = if layer.local { &self.local_rope } else { &self.global_rope };
            self.run_layer(layer, &spans, total_tokens, h, scale, rope, cls_only, &mut sc);
        }

        let b = spans.len();
        let mut out = Vec::with_capacity(b);
        for idx in 0..b {
            let mut cls = sc.x[idx * h..(idx + 1) * h].to_vec();
            layer_norm(&mut cls, &self.final_norm, self.norm_eps);
            let inv_norm = 1.0 / cls.iter().map(|&v| v * v).sum::<f32>().sqrt();
            for v in &mut cls {
                *v *= inv_norm;
            }
            out.push(cls);
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn run_layer(
        &self,
        l: &Layer,
        spans: &[(usize, usize)],
        total: usize,
        h: usize,
        scale: f32,
        rope: &Rope,
        cls_only: bool,
        sc: &mut Scratch,
    ) {
        let xn_slice: &[f32] = if let Some(norm) = &l.attn_norm {
            sc.xn[..total * h].copy_from_slice(&sc.x[..total * h]);
            layer_norm(&mut sc.xn[..total * h], norm, self.norm_eps);
            &sc.xn[..total * h]
        } else {
            &sc.x[..total * h]
        };

        let b = spans.len();
        let sq = if cls_only { b } else { total };
        let kv_stride = 2 * h;
        let qkv_stride = 3 * h;
        let half_window = l.local.then_some(self.half_window);

        if cls_only {
            // Only each sequence's CLS token (position 0) needs Q, Wo, and MLP on the final layer.
            // Compact CLS input tokens into `mid[..b * h]` (or read directly when `b == 1`).
            let h_blocks = h / l.wqkv.tile_n();
            let q_out = &mut sc.attn_out[..b * h];
            if b == 1 {
                sc.xp.pack(&xn_slice[..h], 1, h, l.wqkv.input_limit());
            } else {
                for (idx, &(off, _)) in spans.iter().enumerate() {
                    sc.mid[idx * h..(idx + 1) * h].copy_from_slice(&xn_slice[off * h..(off + 1) * h]);
                }
                sc.xp.pack(&sc.mid[..b * h], b, h, l.wqkv.input_limit());
            }
            l.wqkv.run_block_range_packed(&sc.xp, 0..h_blocks, q_out, h, false);

            let kv_buf = &mut sc.qkv[..total * kv_stride];
            sc.xp.pack(xn_slice, total, h, l.wqkv.input_limit());
            if total * kv_stride * h >= 1_500_000 && rayon::current_num_threads() > 1 {
                let mid_b = h_blocks + h_blocks;
                sc.matmul.resize(total * kv_stride, 0.0);
                let (k_half, v_half) = sc.matmul.split_at_mut(total * h);
                let xp_ref = &sc.xp;
                rayon::join(
                    || l.wqkv.run_block_range_packed(xp_ref, h_blocks..mid_b, k_half, h, false),
                    || l.wqkv.run_block_range_packed(xp_ref, mid_b..(3 * h_blocks), v_half, h, false),
                );
                for t in 0..total {
                    kv_buf[t * kv_stride..t * kv_stride + h].copy_from_slice(&k_half[t * h..(t + 1) * h]);
                    kv_buf[t * kv_stride + h..(t + 1) * kv_stride].copy_from_slice(&v_half[t * h..(t + 1) * h]);
                }
            } else {
                l.wqkv
                    .run_block_range_packed(&sc.xp, h_blocks..(3 * h_blocks), kv_buf, kv_stride, false);
            }

            // Compact CLS residual states into `sc.x[..b * h]` (safe since off >= idx).
            for (idx, &(off, _)) in spans.iter().enumerate() {
                if idx != off {
                    sc.x.copy_within(off * h..(off + 1) * h, idx * h);
                }
            }

            let y_cls = &mut sc.xn[..b * h];
            y_cls.fill(0.0);
            for (idx, &(seq_off, s)) in spans.iter().enumerate() {
                let q_seq = &mut q_out[idx * h..(idx + 1) * h];
                for hd in 0..self.heads {
                    let off = hd * self.head_dim;
                    let q = &mut q_seq[off..off + self.head_dim];
                    rope.apply_inplace(q, 0);
                }
                let kv_seq = &mut kv_buf[seq_off * kv_stride..(seq_off + s) * kv_stride];
                for t in 0..s {
                    let k_row = &mut kv_seq[t * kv_stride..t * kv_stride + h];
                    for hd in 0..self.heads {
                        let off = hd * self.head_dim;
                        rope.apply_inplace(&mut k_row[off..off + self.head_dim], t);
                    }
                }
                let y0 = &mut y_cls[idx * h..(idx + 1) * h];
                math::run(Attention {
                    q: q_seq,
                    q_stride: h,
                    kv: kv_seq,
                    kv_stride,
                    k_off: 0,
                    v_off: h,
                    q_start: 0,
                    q_count: 1,
                    tokens: s,
                    h,
                    head_dim: self.head_dim,
                    scale,
                    half_window,
                    out: y0,
                    scores: &mut sc.scores,
                });
            }
            l.wo.matmul(&sc.xn[..b * h], b, &mut sc.x[..b * h], true, &mut sc.xp, &mut sc.matmul);
        } else {
            l.wqkv.matmul(
                xn_slice,
                total,
                &mut sc.qkv[..total * qkv_stride],
                false,
                &mut sc.xp,
                &mut sc.matmul,
            );
            let out = &mut sc.attn_out[..total * h];
            out.fill(0.0);
            for &(seq_off, s) in spans {
                let qkv_seq = &mut sc.qkv[seq_off * qkv_stride..(seq_off + s) * qkv_stride];
                for t in 0..s {
                    let row = &mut qkv_seq[t * qkv_stride..(t + 1) * qkv_stride];
                    let (q_all, kv_all) = row.split_at_mut(h);
                    let (k_all, _) = kv_all.split_at_mut(h);
                    for hd in 0..self.heads {
                        let off = hd * self.head_dim;
                        rope.apply_inplace(&mut q_all[off..off + self.head_dim], t);
                        rope.apply_inplace(&mut k_all[off..off + self.head_dim], t);
                    }
                }
                let out_seq = &mut out[seq_off * h..(seq_off + s) * h];
                let qkv_ro: &[f32] = qkv_seq;
                let attend = |q_start: usize, q_count: usize, out: &mut [f32], scores: &mut [f32]| {
                    math::run(Attention {
                        q: qkv_ro,
                        q_stride: qkv_stride,
                        kv: qkv_ro,
                        kv_stride: qkv_stride,
                        k_off: h,
                        v_off: 2 * h,
                        q_start,
                        q_count,
                        tokens: s,
                        h,
                        head_dim: self.head_dim,
                        scale,
                        half_window,
                        out,
                        scores,
                    });
                };
                if s >= PARALLEL_ATTENTION && rayon::current_num_threads() > 1 {
                    let mid = s / 2;
                    let (out_lo, out_hi) = out_seq.split_at_mut(mid * h);
                    let mut scores_hi = vec![0.0f32; s];
                    rayon::join(
                        || attend(0, mid, out_lo, &mut sc.scores),
                        || attend(mid, s - mid, out_hi, &mut scores_hi),
                    );
                } else {
                    attend(0, s, out_seq, &mut sc.scores);
                }
            }
            l.wo.matmul(
                &sc.attn_out[..total * h],
                total,
                &mut sc.x[..total * h],
                true,
                &mut sc.xp,
                &mut sc.matmul,
            );
        }

        // MLP: layer_norm -> fused Wi (act * gate) -> mlp_wo + residual.
        sc.xn[..sq * h].copy_from_slice(&sc.x[..sq * h]);
        layer_norm(&mut sc.xn[..sq * h], &l.mlp_norm, self.norm_eps);
        short::fused_glu(
            &sc.xn[..sq * h],
            sq,
            &l.wi_act,
            &l.wi_gate,
            self.act,
            &mut sc.mid[..sq * self.inter],
            &mut sc.xp,
            &mut sc.matmul,
        );
        l.mlp_wo.matmul(
            &sc.mid[..sq * self.inter],
            sq,
            &mut sc.x[..sq * h],
            true,
            &mut sc.xp,
            &mut sc.matmul,
        );
    }

    /// `ids`: (batch, seq) u32. `mask`: (batch, seq) with 1 for tokens and 0 for padding, or
    /// `None` when nothing is padded. Returns L2-normalised CLS embeddings, (batch, hidden) f32.
    pub fn embed(&self, ids: &Tensor, mask: Option<&Tensor>) -> Result<Tensor> {
        let (b, s) = ids.dims2()?;
        let rows = ids.to_vec2::<u32>()?;
        let masks = match mask {
            Some(m) => Some(m.to_vec2::<u32>()?),
            None => None,
        };
        let h = self.heads * self.head_dim;
        let slices: Vec<&[u32]> = rows
            .iter()
            .enumerate()
            .map(|(idx, row)| {
                let len = match &masks {
                    Some(ms) => ms[idx].iter().take_while(|&&v| v != 0).count().max(1),
                    None => s,
                };
                &row[..len]
            })
            .collect();
        let vecs = self.embed_batch(&slices)?;
        let mut flat = Vec::with_capacity(b * h);
        for v in vecs {
            flat.extend_from_slice(&v);
        }
        Tensor::from_vec(flat, (b, h), ids.device())
    }
}

/// Packs token id sequences into (ids, mask); the mask is `None` when no padding was needed.
pub fn pack(batch: &[Vec<u32>], pad: u32, dev: &Device) -> Result<(Tensor, Option<Tensor>)> {
    let b = batch.len();
    let max = batch.iter().map(Vec::len).max().unwrap_or(0);
    let mut ids = Vec::with_capacity(b * max);
    let mut mask = Vec::with_capacity(b * max);
    let mut padded = false;
    for seq in batch {
        ids.extend_from_slice(seq);
        mask.extend(std::iter::repeat_n(1u32, seq.len()));
        if seq.len() < max {
            padded = true;
            ids.extend(std::iter::repeat_n(pad, max - seq.len()));
            mask.extend(std::iter::repeat_n(0u32, max - seq.len()));
        }
    }
    let ids = Tensor::from_vec(ids, (b, max), dev)?;
    let mask = if padded {
        Some(Tensor::from_vec(mask, (b, max), dev)?)
    } else {
        None
    };
    Ok((ids, mask))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attention_module_stays_wired() {
        let _ = attention::scores;
        let _ = attention::apply;
    }
}
