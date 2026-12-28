//! The network of [`super::BertVerifier`]: BERT and XLM-RoBERTa encoders with a classifier, without tensor
//! allocations on the hot path. Attention heads and feed-forward blocks may have been thinned out
//! (`tools/train-verifier/distill.py`), so their sizes need not follow from the hidden width.

use std::ops::Range;
use std::sync::Arc;

use agent_memory_core::ports::{EmbedError, VerifierScores};

use super::LabelMap;
use crate::crew::{Crew, Pass};
use crate::granite::math::{self, Act, Activate, Attention, LayerNorm};
use crate::granite::short::{PackedInput, PackedWeight};
use crate::quant::WeightQuant;
use crate::relation;
use crate::stfile::StFile;
use crate::word_emb::{err, tensor_f32, WordEmb};

/// The fields of `config.json` the network needs.
#[derive(Debug, Clone)]
pub struct BertConfig {
    pub hidden_size: usize,
    pub num_hidden_layers: usize,
    pub num_attention_heads: usize,
    pub intermediate_size: usize,
    pub layer_norm_eps: f64,
    pub max_position_embeddings: usize,
    pub pad_token_id: u32,
}

impl BertConfig {
    pub fn parse(json: &[u8]) -> Result<BertConfig, String> {
        let v: serde_json::Value = serde_json::from_slice(json).map_err(|e| e.to_string())?;
        let u = |k: &str| v[k].as_u64().map(|x| x as usize).ok_or_else(|| format!("no number {k}"));
        if v["hidden_act"].as_str() != Some("gelu") {
            return Err("only gelu BERT models are supported".into());
        }
        Ok(BertConfig {
            hidden_size: u("hidden_size")?,
            num_hidden_layers: u("num_hidden_layers")?,
            num_attention_heads: u("num_attention_heads")?,
            intermediate_size: u("intermediate_size")?,
            layer_norm_eps: v["layer_norm_eps"].as_f64().unwrap_or(1e-12),
            max_position_embeddings: u("max_position_embeddings")?,
            pad_token_id: v["pad_token_id"].as_u64().unwrap_or(0) as u32,
        })
    }
}

/// Rows that the matrix kernels take at a time on AVX2, and half of what they take on AVX-512.
const PANEL: usize = 6;

/// The rows of a pair, and those of its rows that something is computed for.
type Queries = (Range<usize>, Range<usize>);

struct LayerNormWeights {
    gamma: Vec<f32>,
    beta: Vec<f32>,
    eps: f32,
}

impl LayerNormWeights {
    fn load(file: &StFile, prefix: &str, eps: f64) -> Result<Self, EmbedError> {
        Ok(Self {
            gamma: tensor_f32(file, &format!("{prefix}.weight"))?,
            beta: tensor_f32(file, &format!("{prefix}.bias"))?,
            eps: eps as f32,
        })
    }

    fn apply_in_place(&self, rows: &mut [f32]) {
        math::run(LayerNorm {
            rows,
            gain: &self.gamma,
            bias: Some(&self.beta),
            eps: self.eps,
        });
    }
}

pub(super) struct BertLayer {
    qkv_w: PackedWeight,
    qkv_b: Vec<f32>,
    out_w: PackedWeight,
    out_b: Vec<f32>,
    attn_ln: LayerNormWeights,
    inter_w: PackedWeight,
    inter_b: Vec<f32>,
    down_w: PackedWeight,
    down_b: Vec<f32>,
    out_ln: LayerNormWeights,
}

/// Those of the model, or the same with a [`relation::Addition`].
pub(super) type Layers = Arc<Vec<BertLayer>>;

pub(super) struct FastBert {
    pub(super) hidden: usize,
    inter: usize,
    heads: usize,
    head_dim: usize,
    max_pos: usize,
    pub(super) pos_offset: usize,
    word_emb: WordEmb,
    pos_emb: Vec<f32>,
    type_emb: Vec<f32>,
    emb_ln: LayerNormWeights,
    layers: Layers,
    pool_w: PackedWeight,
    pool_b: Vec<f32>,
    cls_w: Vec<f32>,
    cls_b: Vec<f32>,
    labels: LabelMap,
    prefix: &'static str,
}

/// The layers of the model in `file`, whose heads are `a` wide together, with an `addition` or as they are.
fn load_layers(
    file: &StFile,
    cfg: &BertConfig,
    prefix: &str,
    a: usize,
    quant: WeightQuant,
    mut addition: Option<&mut relation::Addition>,
) -> Result<Vec<BertLayer>, EmbedError> {
    let (h, inter) = (cfg.hidden_size, cfg.intermediate_size);
    let mut weight = |name: &str, inputs: usize| {
        let mut w = tensor_f32(file, &format!("{name}.weight"))?;
        if let Some(addition) = &mut addition {
            addition.add_to(&mut w, inputs)?;
        }
        Ok::<_, EmbedError>(w)
    };
    let bias = |name: &str| tensor_f32(file, &format!("{name}.bias"));
    let mut layers = Vec::with_capacity(cfg.num_hidden_layers);
    for i in 0..cfg.num_hidden_layers {
        let p = format!("{prefix}.encoder.layer.{i}");
        let (mut qkv_raw, mut qkv_b) = (Vec::with_capacity(3 * a * h), Vec::with_capacity(3 * a));
        for part in ["query", "key", "value"] {
            qkv_raw.extend(weight(&format!("{p}.attention.self.{part}"), h)?);
            qkv_b.extend(bias(&format!("{p}.attention.self.{part}"))?);
        }
        let out_raw = weight(&format!("{p}.attention.output.dense"), a)?;
        let inter_raw = weight(&format!("{p}.intermediate.dense"), h)?;
        let down_raw = weight(&format!("{p}.output.dense"), inter)?;
        layers.push(BertLayer {
            qkv_w: quant.pack_f32(&qkv_raw, 3 * a, h),
            qkv_b,
            out_w: quant.pack_f32(&out_raw, h, a),
            out_b: bias(&format!("{p}.attention.output.dense"))?,
            attn_ln: LayerNormWeights::load(file, &format!("{p}.attention.output.LayerNorm"), cfg.layer_norm_eps)?,
            inter_w: quant.pack_f32(&inter_raw, inter, h),
            inter_b: bias(&format!("{p}.intermediate.dense"))?,
            down_w: quant.pack_f32(&down_raw, h, inter),
            down_b: bias(&format!("{p}.output.dense"))?,
            out_ln: LayerNormWeights::load(file, &format!("{p}.output.LayerNorm"), cfg.layer_norm_eps)?,
        });
    }
    Ok(layers)
}

impl FastBert {
    pub(super) fn load(file: StFile, cfg: &BertConfig, is_roberta: bool, labels: LabelMap, quant: WeightQuant) -> Result<Self, EmbedError> {
        let (h, inter, heads) = (cfg.hidden_size, cfg.intermediate_size, cfg.num_attention_heads);
        let prefix = if is_roberta { "roberta" } else { "bert" };
        let pos_offset = if is_roberta { cfg.pad_token_id as usize + 1 } else { 0 };
        let pos_emb = tensor_f32(&file, &format!("{prefix}.embeddings.position_embeddings.weight"))?;
        let type_emb = tensor_f32(&file, &format!("{prefix}.embeddings.token_type_embeddings.weight"))?;
        let emb_ln = LayerNormWeights::load(&file, &format!("{prefix}.embeddings.LayerNorm"), cfg.layer_norm_eps)?;

        // The width of all heads together, which is less than `h` when heads were removed.
        let a = tensor_f32(&file, &format!("{prefix}.encoder.layer.0.attention.self.query.bias"))?.len();
        let head_dim = a / heads.max(1);
        if head_dim * heads != a || a == 0 {
            return Err(err("config.json", "num_attention_heads does not divide the query width"));
        }
        let layers = Arc::new(load_layers(&file, cfg, prefix, a, quant, None)?);

        let (pool_raw, pool_b, cls_w, cls_b) = if is_roberta {
            (
                tensor_f32(&file, "classifier.dense.weight")?,
                tensor_f32(&file, "classifier.dense.bias")?,
                tensor_f32(&file, "classifier.out_proj.weight")?,
                tensor_f32(&file, "classifier.out_proj.bias")?,
            )
        } else {
            (
                tensor_f32(&file, "bert.pooler.dense.weight")?,
                tensor_f32(&file, "bert.pooler.dense.bias")?,
                tensor_f32(&file, "classifier.weight")?,
                tensor_f32(&file, "classifier.bias")?,
            )
        };
        if cls_b.len() != labels.num_labels || cls_w.len() != labels.num_labels * h {
            return Err(err("classifier", "classifier weight shape mismatch"));
        }
        let word_emb = WordEmb::load(file, &format!("{prefix}.embeddings.word_embeddings.weight"), h)?;

        Ok(Self {
            hidden: h,
            inter,
            heads,
            head_dim,
            max_pos: cfg.max_position_embeddings,
            pos_offset,
            word_emb,
            pos_emb,
            type_emb,
            emb_ln,
            layers,
            pool_w: quant.pack_f32(&pool_raw, h, h),
            pool_b,
            cls_w,
            cls_b,
            labels,
            prefix,
        })
    }

    /// The layers with an addition to their weights, which `file` holds.
    pub(super) fn layers_with(
        &self,
        file: &StFile,
        cfg: &BertConfig,
        quant: WeightQuant,
        addition: &mut relation::Addition,
    ) -> Result<Layers, EmbedError> {
        let a = self.heads * self.head_dim;
        load_layers(file, cfg, self.prefix, a, quant, Some(addition)).map(Arc::new)
    }

    /// Scores pairs of token and type ids.
    pub(super) fn forward(self: &Arc<Self>, pairs: &[Encoded], crew: &Crew) -> Vec<VerifierScores> {
        let (n, h) = (pairs.len(), self.hidden);
        let scores = self.run(pairs, &self.layers, false, crew, |last| {
            let mut pooled = vec![0.0f32; n * h];
            self.pool_w.matmul_single(&last.x, n, &mut pooled, false, &mut PackedInput::new());
            pooled.chunks_exact_mut(h).map(|row| self.classify(row)).collect()
        });
        scores.unwrap_or(vec![VerifierScores::default(); n])
    }

    /// [`relation::STATES`] rows per pair, as `layers` leave them: the first token after the last layer, and
    /// the mean of what goes into the last layer and into the one before it.
    pub(super) fn states(self: &Arc<Self>, pairs: &[Encoded], layers: &Layers, crew: &Crew) -> Vec<f32> {
        let (n, h) = (pairs.len(), self.hidden);
        let states = self.run(pairs, layers, true, crew, |last| {
            let rows = [&last.x, &last.means[1], &last.means[0]];
            let of = |i: usize| rows.map(|r| &r[i * h..(i + 1) * h]).concat();
            (0..n).flat_map(of).collect()
        });
        states.unwrap_or(vec![0.0; n * relation::STATES * h])
    }

    /// Reads `pairs` with `layers`. The rows of all pairs go through each projection together, so its weights
    /// are read from memory once instead of once per pair, and the threads share these rows evenly, wherever
    /// a pair ends. Attention stays inside each pair, without padding. `None` when there is nothing to read.
    fn run<R>(self: &Arc<Self>, pairs: &[Encoded], layers: &Layers, states: bool, crew: &Crew, read: impl FnOnce(&Rows) -> R) -> Option<R> {
        let cap = self.max_pos.saturating_sub(self.pos_offset);
        let mut spans = Vec::with_capacity(pairs.len());
        let mut total = 0usize;
        for (ids, _) in pairs {
            let len = ids.len().min(cap);
            spans.push(total..total + len);
            total += len;
        }
        if pairs.is_empty() || spans.iter().any(|span| span.is_empty()) {
            return None;
        }
        let first = Rows {
            x: Arc::new(self.embed(pairs, &spans, total)),
            qkv: Vec::new(),
            means: Vec::new(),
        };
        let pass = Reading {
            model: self.clone(),
            layers: layers.clone(),
            spans,
            total,
            states,
        };
        Some(crew.run(pass, first, read))
    }

    /// The rows that go into the first layer.
    fn embed(&self, pairs: &[Encoded], spans: &[Range<usize>], total: usize) -> Vec<f32> {
        let h = self.hidden;
        let mut x = Vec::with_capacity(total * h);
        let mut rows = Vec::new();
        let type_cnt = (self.type_emb.len() / h).max(1);
        for ((ids, types), span) in pairs.iter().zip(spans) {
            self.word_emb.lookup_rows(&ids[..span.len()], h, &mut rows);
            for (t, dst) in rows.chunks_exact_mut(h).enumerate() {
                let tid = (types[t] as usize).min(type_cnt - 1);
                let pos = (t + self.pos_offset).min(self.max_pos.saturating_sub(1));
                let p = &self.pos_emb[pos * h..(pos + 1) * h];
                let ty = &self.type_emb[tid * h..(tid + 1) * h];
                for d in 0..h {
                    dst[d] += p[d] + ty[d];
                }
            }
            x.extend_from_slice(&rows);
        }
        self.emb_ln.apply_in_place(&mut x);
        x
    }

    /// What follows the projections in `layer`, for the rows `x` of `queries`: attention over the whole of each
    /// one's pair, then the feed-forward block.
    fn mix(&self, layer: &BertLayer, qkv: &[f32], queries: &[Queries], x: &mut [f32]) {
        let (h, a) = (self.hidden, self.heads * self.head_dim);
        let n = x.len() / h;
        let mut xp = PackedInput::new();
        let mut ctx = vec![0.0f32; n * a];
        let mut scores = vec![0.0f32; queries.iter().map(|q| q.0.len()).max().unwrap_or(0)];
        let mut at = 0;
        for (span, rows) in queries {
            let own = &qkv[span.start * 3 * a..span.end * 3 * a];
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
                half_window: None,
                out: &mut ctx[at * a..(at + rows.len()) * a],
                scores: &mut scores,
            });
            at += rows.len();
        }
        let (mut proj, mut ffn) = (vec![0.0f32; n * h], vec![0.0f32; n * self.inter]);
        layer.out_w.matmul_single(&ctx, n, &mut proj, false, &mut xp);
        add_residual(x, &proj, &layer.out_b);
        layer.attn_ln.apply_in_place(x);

        layer.inter_w.matmul_single(x, n, &mut ffn, false, &mut xp);
        math::run(Activate {
            act: Act::GeluErf,
            rows: &mut ffn,
            bias: Some(&layer.inter_b),
        });
        layer.down_w.matmul_single(&ffn, n, &mut proj, false, &mut xp);
        add_residual(x, &proj, &layer.down_b);
        layer.out_ln.apply_in_place(x);
    }

    fn classify(&self, pooled: &mut [f32]) -> VerifierScores {
        for (v, &b) in pooled.iter_mut().zip(&self.pool_b) {
            *v = (*v + b).tanh();
        }
        let mut logits: Vec<f32> = self
            .cls_w
            .chunks_exact(self.hidden)
            .zip(&self.cls_b)
            .map(|(row, &b)| pooled.iter().zip(row).fold(b, |dot, (p, w)| dot + p * w))
            .collect();
        let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let mut sum = 0.0f32;
        for l in &mut logits {
            *l = (*l - max).exp();
            sum += *l;
        }
        for l in &mut logits {
            *l /= sum;
        }
        self.labels.scores(&logits)
    }
}

/// One pass over a batch of pairs, two steps per layer: the projections of all rows, then the rest.
struct Reading {
    model: Arc<FastBert>,
    layers: Layers,
    /// The rows of each pair.
    spans: Vec<Range<usize>>,
    total: usize,
    /// Whether to keep the means that [`FastBert::states`] describes.
    states: bool,
}

struct Rows {
    x: Arc<Vec<f32>>,
    /// The projections of `x`, after the first step of a layer.
    qkv: Vec<f32>,
    means: Vec<Arc<Vec<f32>>>,
}

impl Pass for Reading {
    type State = Rows;

    fn parts(&self, step: usize, _: &Rows, most: usize) -> usize {
        let steps = 2 * self.layers.len();
        match step {
            // Only the first token of each pair is read after the last layer.
            _ if step + 1 == steps => 1,
            _ if step < steps => shares(self.total, most).len(),
            _ => 0,
        }
    }

    fn part(&self, step: usize, s: &Rows, part: usize, of: usize) -> Vec<f32> {
        let (m, layer) = (&self.model, &self.layers[step / 2]);
        let (h, stride) = (m.hidden, 3 * m.heads * m.head_dim);
        if step + 1 == 2 * self.layers.len() {
            let first: Vec<Queries> = self.spans.iter().map(|s| (s.clone(), s.start..s.start + 1)).collect();
            let mut x: Vec<f32> = first
                .iter()
                .flat_map(|(_, row)| &s.x[row.start * h..row.end * h])
                .copied()
                .collect();
            m.mix(layer, &s.qkv, &first, &mut x);
            return x;
        }
        let share = shares(self.total, of).swap_remove(part);
        let rows = &s.x[share.start * h..share.end * h];
        if step.is_multiple_of(2) {
            let mut out = vec![0.0f32; share.len() * stride];
            layer
                .qkv_w
                .matmul_single(rows, share.len(), &mut out, false, &mut PackedInput::new());
            for row in out.chunks_exact_mut(stride) {
                for (v, &b) in row.iter_mut().zip(&layer.qkv_b) {
                    *v += b;
                }
            }
            return out;
        }
        let own = |span: &Range<usize>| span.start.max(share.start)..span.end.min(share.end);
        let queries: Vec<Queries> = self
            .spans
            .iter()
            .map(|span| (span.clone(), own(span)))
            .filter(|q| !q.1.is_empty())
            .collect();
        let mut x = rows.to_vec();
        m.mix(layer, &s.qkv, &queries, &mut x);
        x
    }

    fn next(&self, step: usize, s: &Rows, parts: Vec<Vec<f32>>) -> Rows {
        let (rows, mut means) = (parts.concat(), s.means.clone());
        if step % 2 == 1 {
            return Rows {
                x: Arc::new(rows),
                qkv: Vec::new(),
                means,
            };
        }
        if self.states && step / 2 + 2 >= self.layers.len() {
            let h = self.model.hidden;
            let mean = |span: &Range<usize>| mean(&s.x[span.start * h..span.end * h], h);
            means.push(Arc::new(self.spans.iter().flat_map(mean).collect()));
        }
        Rows {
            x: s.x.clone(),
            qkv: rows,
            means,
        }
    }
}

/// `x += rows + bias` for every row of `bias.len()`.
fn add_residual(x: &mut [f32], rows: &[f32], bias: &[f32]) {
    for (dst, row) in x.chunks_exact_mut(bias.len()).zip(rows.chunks_exact(bias.len())) {
        for ((d, &r), &b) in dst.iter_mut().zip(row).zip(bias) {
            *d += r + b;
        }
    }
}

/// The mean of the rows of width `h`.
fn mean(rows: &[f32], h: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; h];
    for row in rows.chunks_exact(h) {
        out.iter_mut().zip(row).for_each(|(o, v)| *o += v);
    }
    let n = (rows.len() / h) as f32;
    out.iter_mut().for_each(|o| *o /= n);
    out
}

/// Token ids and type ids of one pair.
pub(super) type Encoded = (Vec<u32>, Vec<u32>);

/// Cuts `rows` rows into at most `most` shares, as even as whole panels allow.
fn shares(rows: usize, most: usize) -> Vec<Range<usize>> {
    let panels = rows.div_ceil(PANEL);
    let n = most.clamp(1, panels.max(1));
    (0..n)
        .map(|i| (panels * i / n * PANEL).min(rows)..(panels * (i + 1) / n * PANEL).min(rows))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_cover_every_row_once_and_differ_by_a_panel_at_most() {
        for rows in 1..200 {
            for threads in 1..9 {
                let shares = shares(rows, threads);
                assert!(
                    shares.len() <= threads && shares.iter().all(|s| !s.is_empty()),
                    "{rows} in {threads}"
                );
                let all: Vec<usize> = shares.iter().cloned().flatten().collect();
                assert_eq!(all, (0..rows).collect::<Vec<_>>());
                let sizes: Vec<usize> = shares.iter().map(|s| s.len().div_ceil(PANEL)).collect();
                assert!(sizes.iter().max().unwrap() - sizes.iter().min().unwrap() <= 1, "{sizes:?}");
            }
        }
    }
}
