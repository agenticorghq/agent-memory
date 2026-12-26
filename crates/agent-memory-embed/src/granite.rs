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
//! - A forward pass runs on flat `Vec<f32>` buffers with zero intermediate Candle tensors and a fused GLU
//!   (`Wi`), and computes only the CLS rows of the last layer. A [`Crew`] shares each projection.

use std::ops::Range;
use std::sync::Arc;

use candle_core::{bail, Device, Result, Tensor};

use crate::crew::{Crew, Pass};
use crate::second_stage::{normalize_state, SecondStageAdapter};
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
            norm_eps: cfg.norm_eps as f32,
            half_window: cfg.local_attention / 2,
            max_len,
        })
    }

    /// Embeds a ragged batch of unpadded token-id sequences and returns their L2-normalised CLS embeddings
    /// (`hidden` values each). The sequences share every projection (no padding, each weight is read once)
    /// and have an attention of their own. Output is bit-identical to embedding each sequence
    /// independently, on any number of threads.
    pub(crate) fn embed_batch(self: &Arc<Self>, seqs: &[&[u32]], crew: &Crew) -> Result<Vec<Vec<f32>>> {
        if seqs.is_empty() {
            return Ok(Vec::new());
        }
        let mut spans: Vec<Range<usize>> = Vec::with_capacity(seqs.len());
        let mut flat_ids: Vec<u32> = Vec::new();
        for &seq in seqs {
            let s = seq.len();
            if s == 0 || s > self.max_len {
                bail!("sequence of {s} tokens outside 1..={}", self.max_len);
            }
            spans.push(flat_ids.len()..flat_ids.len() + s);
            flat_ids.extend_from_slice(seq);
        }
        let mut x = Vec::with_capacity(flat_ids.len() * self.hidden());
        self.tok_emb.rows_f32(TOK_EMB, &flat_ids, &mut Vec::new(), &mut x)?;
        layer_norm(&mut x, &self.emb_norm, self.norm_eps);
        let Some(first) = self.layers.first() else {
            bail!("a model without layers");
        };
        let state = Rows {
            input: first.wqkv.packed(&x, flat_ids.len()),
            count: flat_ids.len(),
            x,
        };
        let encode = Encode {
            model: self.clone(),
            spans,
        };
        Ok(crew.run(encode, state, |last| {
            let cls = last.x.chunks_exact(self.hidden()).map(|row| {
                let mut cls = row.to_vec();
                layer_norm(&mut cls, &self.final_norm, self.norm_eps);
                let inv_norm = 1.0 / cls.iter().map(|&v| v * v).sum::<f32>().sqrt();
                for v in &mut cls {
                    *v *= inv_norm;
                }
                cls
            });
            cls.collect()
        }))
    }

    /// Scores a ragged batch of unpadded `[CLS] q [SEP] m [SEP]` token-id sequences using the
    /// shared base weights plus runtime LoRA deltas from `adapter` (never mutating `self`).
    /// Returns calibrated answerability probabilities in `[0.0, 1.0]`.
    /// Validates that `adapter` matches this loaded Granite model's dimensions and depth.
    pub(crate) fn validate_adapter(&self, adapter: &SecondStageAdapter) -> Result<()> {
        let h = self.hidden();
        let Some(first) = self.layers.first() else {
            bail!("a model without layers");
        };
        let inter = first.wi_act.outputs();
        if adapter.hidden != h || adapter.intermediate != inter {
            bail!(
                "adapter dims ({}, {}) disagree with granite ({h}, {inter})",
                adapter.hidden,
                adapter.intermediate
            );
        }
        let end_layer = adapter
            .first_layer
            .checked_add(adapter.num_layers)
            .ok_or_else(|| candle_core::Error::Msg("adapter layer range overflow".into()))?;
        if end_layer > self.layers.len() {
            bail!(
                "adapter layers {}..{end_layer} exceed model depth {}",
                adapter.first_layer,
                self.layers.len()
            );
        }
        if adapter.num_states > self.layers.len() {
            bail!(
                "adapter num_states {} exceeds model depth {}",
                adapter.num_states,
                self.layers.len()
            );
        }
        Ok(())
    }

    pub(crate) fn score_batch_with_adapter(
        self: &Arc<Self>,
        seqs: &[&[u32]],
        adapter: &Arc<SecondStageAdapter>,
        crew: &Crew,
    ) -> Result<Vec<f32>> {
        if seqs.is_empty() {
            return Ok(Vec::new());
        }
        self.validate_adapter(adapter)?;
        let h = self.hidden();
        let first = &self.layers[0];
        let mut spans: Vec<Range<usize>> = Vec::with_capacity(seqs.len());
        let mut flat_ids: Vec<u32> = Vec::new();
        for &seq in seqs {
            let s = seq.len();
            if s == 0 || s > self.max_len {
                bail!("sequence of {s} tokens outside 1..={}", self.max_len);
            }
            spans.push(flat_ids.len()..flat_ids.len() + s);
            flat_ids.extend_from_slice(seq);
        }
        let mut x = Vec::with_capacity(flat_ids.len() * h);
        self.tok_emb.rows_f32(TOK_EMB, &flat_ids, &mut Vec::new(), &mut x)?;
        layer_norm(&mut x, &self.emb_norm, self.norm_eps);
        let lora_mid = adapter
            .layer(0)
            .and_then(|a| a.wqkv.as_ref())
            .map(|wqkv| wqkv.project_a(&x, flat_ids.len()))
            .unwrap_or_default();
        let state = AdaptedRows {
            input: first.wqkv.packed(&x, flat_ids.len()),
            lora_mid,
            count: flat_ids.len(),
            x,
            cls_states: Arc::new(vec![Vec::with_capacity(adapter.num_states * h); spans.len()]),
        };
        let encode = AdaptedEncode {
            model: self.clone(),
            adapter: adapter.clone(),
            spans,
        };
        Ok(crew.run(encode, state, |last| {
            last.cls_states.iter().map(|states| adapter.score_states(states)).collect()
        }))
    }

    fn hidden(&self) -> usize {
        self.heads * self.head_dim
    }

    #[cfg(test)]
    pub(crate) fn wi_parts(&self, tokens: usize, most: usize) -> usize {
        self.layers[0].wi_act.parts(2 * tokens, most)
    }

    /// Attention of each sequence over itself, from the projections of all rows; for the CLS rows only in
    /// the last layer.
    fn attend(&self, l: &Layer, spans: &[Range<usize>], mut qkv: Vec<f32>, cls_only: bool) -> Vec<f32> {
        let h = self.hidden();
        let stride = 3 * h;
        let rope = if l.local { &self.local_rope } else { &self.global_rope };
        let rows = |span: &Range<usize>| if cls_only { 1 } else { span.len() };
        let mut out = vec![0.0f32; spans.iter().map(rows).sum::<usize>() * h];
        let mut scores = vec![0.0f32; spans.iter().map(Range::len).max().unwrap_or(0)];
        let mut at = 0;
        for span in spans {
            let own = &mut qkv[span.start * stride..span.end * stride];
            for (t, row) in own.chunks_exact_mut(stride).enumerate() {
                for head in row[..2 * h].chunks_exact_mut(self.head_dim) {
                    rope.apply_inplace(head, t);
                }
            }
            math::run(Attention {
                q: own,
                q_stride: stride,
                kv: own,
                kv_stride: stride,
                k_off: h,
                v_off: 2 * h,
                q_start: 0,
                q_count: rows(span),
                tokens: span.len(),
                h,
                head_dim: self.head_dim,
                scale: (self.head_dim as f32).powf(-0.5),
                half_window: l.local.then_some(self.half_window),
                out: &mut out[at * h..(at + rows(span)) * h],
                scores: &mut scores,
            });
            at += rows(span);
        }
        out
    }

    /// `ids`: (batch, seq) u32. `mask`: (batch, seq) with 1 for tokens and 0 for padding, or
    /// `None` when nothing is padded. Returns L2-normalised CLS embeddings, (batch, hidden) f32.
    pub fn embed(self: &Arc<Self>, ids: &Tensor, mask: Option<&Tensor>) -> Result<Tensor> {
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
        let vecs = self.embed_batch(&slices, &Crew::alone())?;
        let mut flat = Vec::with_capacity(b * h);
        for v in vecs {
            flat.extend_from_slice(&v);
        }
        Tensor::from_vec(flat, (b, h), ids.device())
    }
}

/// One pass over a batch, four steps per layer, one for each projection.
struct Encode {
    model: Arc<Granite>,
    /// The rows of each sequence.
    spans: Vec<Range<usize>>,
}

/// What a step starts from.
struct Rows {
    /// The residual rows.
    x: Vec<f32>,
    /// Rows of the projection's input, and the input itself.
    count: usize,
    input: PackedInput,
}

impl Encode {
    fn layer(&self, step: usize) -> Option<&Layer> {
        self.model.layers.get(step / 4)
    }

    fn normed(&self, x: &[f32], gain: &[f32]) -> Vec<f32> {
        let mut rows = x.to_vec();
        layer_norm(&mut rows, gain, self.model.norm_eps);
        rows
    }
}

impl Pass for Encode {
    type State = Rows;

    fn parts(&self, step: usize, s: &Rows, most: usize) -> usize {
        let Some(l) = self.layer(step) else { return 0 };
        match step % 4 {
            0 => l.wqkv.parts(s.count, most),
            1 => l.wo.parts(s.count, most),
            2 => l.wi_act.parts(2 * s.count, most),
            _ => l.mlp_wo.parts(s.count, most),
        }
    }

    fn part(&self, step: usize, s: &Rows, part: usize, of: usize) -> Vec<f32> {
        let l = &self.model.layers[step / 4];
        match step % 4 {
            0 => l.wqkv.columns(&s.input, s.count, part, of),
            1 => l.wo.columns(&s.input, s.count, part, of),
            2 => short::glu_columns(&s.input, s.count, (&l.wi_act, &l.wi_gate), self.model.act, part, of),
            _ => l.mlp_wo.columns(&s.input, s.count, part, of),
        }
    }

    fn next(&self, step: usize, s: &Rows, parts: Vec<Vec<f32>>) -> Rows {
        let (l, h) = (&self.model.layers[step / 4], self.model.hidden());
        let out = short::side_by_side(parts, s.count);
        let sum = || s.x.iter().zip(&out).map(|(x, o)| x + o).collect::<Vec<f32>>();
        let (x, count, input) = match step % 4 {
            0 => {
                let last = step / 4 + 1 == self.model.layers.len();
                let ctx = self.model.attend(l, &self.spans, out, last);
                let x = if last {
                    self.spans
                        .iter()
                        .flat_map(|span| &s.x[span.start * h..(span.start + 1) * h])
                        .copied()
                        .collect()
                } else {
                    s.x.clone()
                };
                let count = ctx.len() / h;
                (x, count, l.wo.packed(&ctx, count))
            }
            1 => {
                let x = sum();
                let input = short::packed_for_glu(&self.normed(&x, &l.mlp_norm), s.count, &l.wi_act, &l.wi_gate);
                (x, s.count, input)
            }
            2 => (s.x.clone(), s.count, l.mlp_wo.packed(&out, s.count)),
            _ => {
                let x = sum();
                let input = match self.layer(step + 1) {
                    Some(Layer {
                        attn_norm: Some(norm),
                        wqkv,
                        ..
                    }) => wqkv.packed(&self.normed(&x, norm), s.count),
                    Some(next) => next.wqkv.packed(&x, s.count),
                    None => PackedInput::new(),
                };
                (x, s.count, input)
            }
        };
        Rows { x, count, input }
    }
}

/// One adapted pass over a batch, four steps per layer, applying runtime LoRA deltas without
/// mutating the shared embedding weights.
struct AdaptedEncode {
    model: Arc<Granite>,
    adapter: Arc<SecondStageAdapter>,
    spans: Vec<Range<usize>>,
}

struct AdaptedRows {
    x: Vec<f32>,
    /// Precomputed `x @ A` (`[count, rank]`) for the current step's LoRA projection so `Crew`
    /// column slices share `x @ A` without repeating it.
    lora_mid: Vec<f32>,
    count: usize,
    input: PackedInput,
    cls_states: Arc<Vec<Vec<f32>>>,
}

impl AdaptedEncode {
    fn layer(&self, step: usize) -> Option<&Layer> {
        self.model.layers.get(step / 4)
    }

    fn normed(&self, x: &[f32], gain: &[f32]) -> Vec<f32> {
        let mut rows = x.to_vec();
        layer_norm(&mut rows, gain, self.model.norm_eps);
        rows
    }
}

impl Pass for AdaptedEncode {
    type State = AdaptedRows;

    fn parts(&self, step: usize, s: &AdaptedRows, most: usize) -> usize {
        let Some(l) = self.layer(step) else { return 0 };
        match step % 4 {
            0 => l.wqkv.parts(s.count, most),
            1 => l.wo.parts(s.count, most),
            2 => l.wi_act.parts(2 * s.count, most),
            _ => l.mlp_wo.parts(s.count, most),
        }
    }

    fn part(&self, step: usize, s: &AdaptedRows, part: usize, of: usize) -> Vec<f32> {
        let l = &self.model.layers[step / 4];
        let la = self.adapter.layer(step / 4);
        let add_lora_slice = |w: &PackedWeight, lora: Option<&crate::second_stage::LoraPair>, y: &mut [f32]| {
            if let Some(lora) = lora {
                let blocks = w.blocks();
                let tile_n = w.tile_n();
                let b_start = blocks * part / of;
                let b_end = blocks * (part + 1) / of;
                let width = (b_end - b_start) * tile_n;
                if width > 0 {
                    lora.add_mid_to_slice(&s.lora_mid, s.count, b_start * tile_n, width, y);
                }
            }
        };
        match step % 4 {
            0 => {
                let mut y = l.wqkv.columns(&s.input, s.count, part, of);
                add_lora_slice(&l.wqkv, la.and_then(|a| a.wqkv.as_ref()), &mut y);
                y
            }
            1 => {
                let mut y = l.wo.columns(&s.input, s.count, part, of);
                add_lora_slice(&l.wo, la.and_then(|a| a.wo.as_ref()), &mut y);
                y
            }
            2 => {
                if let Some(wi_lora) = la.and_then(|a| a.wi.as_ref()) {
                    let inter = l.wi_act.outputs();
                    let blocks = l.wi_act.blocks();
                    let tile_n = l.wi_act.tile_n();
                    let b_start = blocks * part / of;
                    let b_end = blocks * (part + 1) / of;
                    let col_start = b_start * tile_n;
                    let width = (b_end - b_start) * tile_n;
                    if width == 0 {
                        return Vec::new();
                    }
                    let mut act_pre = l.wi_act.columns(&s.input, s.count, part, of);
                    let mut gate_pre = l.wi_gate.columns(&s.input, s.count, part, of);
                    wi_lora.add_mid_to_glu_slice(&s.lora_mid, s.count, col_start, width, inter, &mut act_pre, &mut gate_pre);
                    math::run(math::Activate {
                        act: self.model.act,
                        rows: &mut act_pre,
                        bias: None,
                    });
                    for (a, g) in act_pre.iter_mut().zip(&gate_pre) {
                        *a *= *g;
                    }
                    act_pre
                } else {
                    short::glu_columns(&s.input, s.count, (&l.wi_act, &l.wi_gate), self.model.act, part, of)
                }
            }
            _ => {
                let mut y = l.mlp_wo.columns(&s.input, s.count, part, of);
                add_lora_slice(&l.mlp_wo, la.and_then(|a| a.mlp_wo.as_ref()), &mut y);
                y
            }
        }
    }

    fn next(&self, step: usize, s: &AdaptedRows, parts: Vec<Vec<f32>>) -> AdaptedRows {
        let layer_idx = step / 4;
        let (l, h) = (&self.model.layers[layer_idx], self.model.hidden());
        let la = self.adapter.layer(layer_idx);
        let out = short::side_by_side(parts, s.count);
        let mut cls_states = Arc::clone(&s.cls_states);
        let (x, lora_mid, count, input) = match step % 4 {
            0 => {
                let last = layer_idx + 1 == self.model.layers.len();
                let ctx = self.model.attend(l, &self.spans, out, last);
                let x = if last {
                    self.spans
                        .iter()
                        .flat_map(|span| &s.x[span.start * h..(span.start + 1) * h])
                        .copied()
                        .collect()
                } else {
                    s.x.clone()
                };
                let count = ctx.len() / h;
                let lora_mid = la
                    .and_then(|a| a.wo.as_ref())
                    .map(|wo_lora| wo_lora.project_a(&ctx, count))
                    .unwrap_or_default();
                let input = l.wo.packed(&ctx, count);
                (x, lora_mid, count, input)
            }
            1 => {
                let x: Vec<f32> = s.x.iter().zip(&out).map(|(a, b)| a + b).collect();
                let normed = self.normed(&x, &l.mlp_norm);
                let lora_mid = la
                    .and_then(|a| a.wi.as_ref())
                    .map(|wi_lora| wi_lora.project_a(&normed, s.count))
                    .unwrap_or_default();
                let input = short::packed_for_glu(&normed, s.count, &l.wi_act, &l.wi_gate);
                (x, lora_mid, s.count, input)
            }
            2 => {
                let lora_mid = la
                    .and_then(|a| a.mlp_wo.as_ref())
                    .map(|mlp_wo_lora| mlp_wo_lora.project_a(&out, s.count))
                    .unwrap_or_default();
                let input = l.mlp_wo.packed(&out, s.count);
                (s.x.clone(), lora_mid, s.count, input)
            }
            _ => {
                let x: Vec<f32> = s.x.iter().zip(&out).map(|(a, b)| a + b).collect();
                let last = layer_idx + 1 == self.model.layers.len();
                if layer_idx + self.adapter.num_states >= self.model.layers.len() {
                    let mut next_cls = (*s.cls_states).clone();
                    for (seq_idx, span) in self.spans.iter().enumerate() {
                        let row = if last { seq_idx } else { span.start };
                        let mut cls = x[row * h..(row + 1) * h].to_vec();
                        if last {
                            layer_norm(&mut cls, &self.model.final_norm, self.model.norm_eps);
                        }
                        normalize_state(&mut cls);
                        next_cls[seq_idx].extend_from_slice(&cls);
                    }
                    cls_states = Arc::new(next_cls);
                }
                let next_wqkv_lora = self.adapter.layer(layer_idx + 1).and_then(|a| a.wqkv.as_ref());
                let (lora_mid, input) = match self.layer(step + 1) {
                    Some(Layer {
                        attn_norm: Some(norm),
                        wqkv,
                        ..
                    }) => {
                        let n = self.normed(&x, norm);
                        let mid = next_wqkv_lora.map(|lora| lora.project_a(&n, s.count)).unwrap_or_default();
                        let inp = wqkv.packed(&n, s.count);
                        (mid, inp)
                    }
                    Some(next) => {
                        let mid = next_wqkv_lora.map(|lora| lora.project_a(&x, s.count)).unwrap_or_default();
                        let inp = next.wqkv.packed(&x, s.count);
                        (mid, inp)
                    }
                    None => (Vec::new(), PackedInput::new()),
                };
                (x, lora_mid, s.count, input)
            }
        };
        AdaptedRows {
            x,
            lora_mid,
            count,
            input,
            cls_states,
        }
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
