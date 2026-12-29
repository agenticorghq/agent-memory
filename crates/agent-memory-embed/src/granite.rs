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
//!   (`Wi`), and computes only the CLS rows of the last layer. A [`Crew`] shares the rows of the batch.

use std::ops::Range;
use std::sync::Arc;

use candle_core::{bail, Device, Result, Tensor};

use crate::crew::{Crew, Pass};
use crate::second_stage::{normalize_state, SecondStageAdapter};
use crate::stfile::StFile;

mod adapted;
#[cfg(test)]
mod attention;
mod columns;
mod int8;
pub(crate) mod math;
mod pack;
mod pairs;
pub(crate) mod short;

use adapted::{AdaptedEncode, AdaptedRows};
use math::{Act, Attention, LayerNorm};
use short::{shares, PackedInput, PackedWeight};

use crate::quant::WeightQuant;

pub const TOK_EMB: &str = "embeddings.tok_embeddings.weight";

/// The fields of `config.json` the port reads.
#[derive(Debug, Clone)]
pub struct Config {
    pub vocab_size: usize,
    pub hidden_size: usize,
    pub num_hidden_layers: usize,
    pub num_attention_heads: usize,
    /// Its own number, because some heads may have been left out (`tools/train-verifier/distill.py`).
    pub head_dim: usize,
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
            head_dim: match v["attention_head_size"].as_u64() {
                Some(size) => size as usize,
                None => u("hidden_size")? / u("num_attention_heads")?.max(1),
            },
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
    if !rows.is_multiple_of(8) {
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
    if !inter.is_multiple_of(8) {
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
    /// file's own BF16/F32) and keeps the token table, which is in `words`, on disk.
    pub fn load(file: &StFile, words: Arc<StFile>, cfg: &Config, max_len: usize, quant: WeightQuant) -> Result<Self> {
        if cfg.biases {
            bail!("biases are not supported by this port");
        }
        let act = match cfg.hidden_activation.as_str() {
            "silu" | "swish" => Act::Silu,
            "gelu" => Act::GeluErf,
            a => bail!("unsupported activation {a}"),
        };
        let h = cfg.hidden_size;
        let (head_dim, attended) = (cfg.head_dim, cfg.head_dim * cfg.num_attention_heads);
        let inter = cfg.intermediate_size;
        let emb_norm = load_norm(file, "embeddings.norm.weight", h)?;
        let final_norm = load_norm(file, "final_norm.weight", h)?;
        let mut scratch = Vec::new();
        let mut layers = Vec::with_capacity(cfg.num_hidden_layers);
        for i in 0..cfg.num_hidden_layers {
            let p = format!("layers.{i}");
            let attn_norm = if i == 0 {
                None
            } else {
                Some(load_norm(file, &format!("{p}.attn_norm.weight"), h)?)
            };
            let wqkv = load_linear(file, &format!("{p}.attn.Wqkv.weight"), 3 * attended, h, &mut scratch, quant)?;
            let wo = load_linear(file, &format!("{p}.attn.Wo.weight"), h, attended, &mut scratch, quant)?;
            let mlp_norm = load_norm(file, &format!("{p}.mlp_norm.weight"), h)?;
            let (wi_act, wi_gate) = load_wi_split(file, &format!("{p}.mlp.Wi.weight"), inter, h, &mut scratch, quant)?;
            let mlp_wo = load_linear(file, &format!("{p}.mlp.Wo.weight"), h, inter, &mut scratch, quant)?;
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
            tok_emb: words,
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
    /// (`hidden` values each). The sequences go through the projections together, without padding,
    /// and have an attention of their own. Output is bit-identical to embedding each sequence
    /// independently, on any number of threads.
    pub(crate) fn embed_batch(self: &Arc<Self>, seqs: &[&[u32]], crew: &Crew) -> Result<Vec<Vec<f32>>> {
        let mut first = self.first_tokens(seqs, crew)?;
        for cls in &mut first {
            let inv_norm = 1.0 / cls.iter().map(|&v| v * v).sum::<f32>().sqrt();
            for v in cls {
                *v *= inv_norm;
            }
        }
        Ok(first)
    }

    /// The normed last state of each sequence's first token.
    pub(crate) fn first_tokens(self: &Arc<Self>, seqs: &[&[u32]], crew: &Crew) -> Result<Vec<Vec<f32>>> {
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
        if self.layers.is_empty() {
            bail!("a model without layers");
        }
        let state = Rows {
            x: Arc::new(x),
            qkv: Vec::new(),
        };
        let encode = Encode {
            model: self.clone(),
            total: flat_ids.len(),
            spans,
        };
        Ok(crew.run(encode, state, |last| {
            let cls = last.x.chunks_exact(self.hidden()).map(|row| {
                let mut cls = row.to_vec();
                layer_norm(&mut cls, &self.final_norm, self.norm_eps);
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
        self.emb_norm.len()
    }

    /// Width of the queries of all heads together, and of the keys and the values.
    fn attended(&self) -> usize {
        self.heads * self.head_dim
    }

    pub(crate) fn norm(&self, rows: &mut [f32], gain: &[f32]) {
        layer_norm(rows, gain, self.norm_eps);
    }

    /// The queries, keys and values of some rows; `positions` are those of the rows in their sequences.
    fn project(&self, l: &Layer, rows: &[f32], positions: impl Iterator<Item = usize>) -> Vec<f32> {
        let (a, n) = (self.attended(), rows.len() / self.hidden());
        let mut out = vec![0.0f32; n * 3 * a];
        let mut xp = PackedInput::new();
        match &l.attn_norm {
            Some(gain) => {
                let mut rows = rows.to_vec();
                layer_norm(&mut rows, gain, self.norm_eps);
                l.wqkv.matmul_single(&rows, n, &mut out, false, &mut xp);
            }
            None => l.wqkv.matmul_single(rows, n, &mut out, false, &mut xp),
        }
        let rope = if l.local { &self.local_rope } else { &self.global_rope };
        for (row, t) in out.chunks_exact_mut(3 * a).zip(positions) {
            for head in row[..2 * a].chunks_exact_mut(self.head_dim) {
                rope.apply_inplace(head, t);
            }
        }
        out
    }

    /// What follows the projections, for the rows `x` of `queries`: attention over the whole of each one's sequence,
    /// then the feed-forward block.
    fn mix(&self, l: &Layer, qkv: &[f32], queries: &[Queries], x: &mut [f32]) {
        let (h, a) = (self.hidden(), self.attended());
        let n = x.len() / h;
        let mut ctx = vec![0.0f32; n * a];
        let mut scores = vec![0.0f32; queries.iter().map(|q| q.0.len()).max().unwrap_or(0)];
        let mut left = &mut ctx[..];
        for (span, rows) in queries {
            let own = &qkv[span.start * 3 * a..span.end * 3 * a];
            let (out, rest) = left.split_at_mut(rows.len() * a);
            left = rest;
            math::run(Attention {
                q: own,
                q_stride: 3 * a,
                kv: own,
                kv_stride: 3 * a,
                k_off: a,
                v_off: 2 * a,
                q_start: rows.start - span.start,
                q_count: rows.len(),
                tokens: span.len(),
                h: a,
                head_dim: self.head_dim,
                scale: (self.head_dim as f32).powf(-0.5),
                half_window: l.local.then_some(self.half_window),
                out,
                scores: &mut scores,
            });
        }
        let mut xp = PackedInput::new();
        l.wo.matmul_single(&ctx, n, x, true, &mut xp);
        let mut normed = x.to_vec();
        layer_norm(&mut normed, &l.mlp_norm, self.norm_eps);
        let inner = short::glu(&normed, n, (&l.wi_act, &l.wi_gate), self.act, &mut xp);
        l.mlp_wo.matmul_single(&inner, n, x, true, &mut xp);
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
        let h = self.hidden();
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

/// The rows of a sequence, and those of its rows that something is computed for.
type Queries = (Range<usize>, Range<usize>);

/// One pass over a batch, two steps per layer: the projections of all rows, then the rest.
struct Encode {
    model: Arc<Granite>,
    /// The rows of each sequence.
    spans: Vec<Range<usize>>,
    total: usize,
}

struct Rows {
    x: Arc<Vec<f32>>,
    /// The projections of `x`, after the first step of a layer.
    qkv: Vec<f32>,
}

impl Encode {
    fn steps(&self) -> usize {
        2 * self.model.layers.len()
    }

    /// The rows of `share` in each sequence that has some.
    fn queries(&self, share: &Range<usize>) -> Vec<Queries> {
        let own = |span: &Range<usize>| span.start.max(share.start)..span.end.min(share.end);
        let queries = self.spans.iter().map(|span| (span.clone(), own(span)));
        queries.filter(|q| !q.1.is_empty()).collect()
    }
}

impl Pass for Encode {
    type State = Rows;

    fn parts(&self, step: usize, _: &Rows, most: usize) -> usize {
        match step {
            // Only the first token of each sequence is read after the last layer.
            _ if step + 1 == self.steps() => 1,
            _ if step < self.steps() => shares(self.total, most).len(),
            _ => 0,
        }
    }

    fn part(&self, step: usize, s: &Rows, part: usize, of: usize) -> Vec<f32> {
        let (m, l) = (&self.model, &self.model.layers[step / 2]);
        let h = m.hidden();
        if step + 1 == self.steps() {
            let first: Vec<Queries> = self.spans.iter().map(|s| (s.clone(), s.start..s.start + 1)).collect();
            let rows = first.iter().flat_map(|(_, row)| &s.x[row.start * h..row.end * h]);
            let mut x: Vec<f32> = rows.copied().collect();
            m.mix(l, &s.qkv, &first, &mut x);
            return x;
        }
        let share = shares(self.total, of).swap_remove(part);
        let rows = &s.x[share.start * h..share.end * h];
        let queries = self.queries(&share);
        if step.is_multiple_of(2) {
            let positions = queries.iter().flat_map(|(span, own)| own.start - span.start..own.end - span.start);
            return m.project(l, rows, positions);
        }
        let mut x = rows.to_vec();
        m.mix(l, &s.qkv, &queries, &mut x);
        x
    }

    fn next(&self, step: usize, s: &Rows, parts: Vec<Vec<f32>>) -> Rows {
        let rows = parts.concat();
        if step.is_multiple_of(2) {
            let x = s.x.clone();
            return Rows { x, qkv: rows };
        }
        Rows {
            x: Arc::new(rows),
            qkv: Vec::new(),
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
