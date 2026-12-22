//! The network of [`super::BertVerifier`]: BERT and XLM-RoBERTa encoders with a classifier, without tensor
//! allocations on the hot path. Attention heads and feed-forward blocks may have been thinned out
//! (`tools/train-verifier/distill.py`), so their sizes need not follow from the hidden width.

use std::ops::Range;

use agent_memory_core::ports::{EmbedError, VerifierScores};
use rayon::prelude::*;

use super::LabelMap;
use crate::granite::math::{self, Act, Activate, Attention, LayerNorm};
use crate::granite::short::{PackedInput, PackedWeight};
use crate::quant::WeightQuant;
use crate::relation;
use crate::rerank::BertConfig;
use crate::stfile::StFile;
use crate::word_emb::{err, tensor_f32, WordEmb};

/// Rows that the matrix kernels take at a time on AVX2, and half of what they take on AVX-512.
const PANEL: usize = 6;

/// The rows of a pair, and those of its rows that something is computed for.
type Queries = (Range<usize>, Range<usize>);

/// What one thread needs, kept between layers.
#[derive(Default)]
struct Scratch {
    xp: PackedInput,
    ctx: Vec<f32>,
    proj: Vec<f32>,
    ffn: Vec<f32>,
    scores: Vec<f32>,
}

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

struct BertLayer {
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
    layers: Vec<BertLayer>,
    pool_w: PackedWeight,
    pool_b: Vec<f32>,
    cls_w: Vec<f32>,
    cls_b: Vec<f32>,
    labels: LabelMap,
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
        let mut layers = Vec::with_capacity(cfg.num_hidden_layers);
        for i in 0..cfg.num_hidden_layers {
            let p = format!("{prefix}.encoder.layer.{i}");
            let mut qkv_raw = Vec::with_capacity(3 * a * h);
            qkv_raw.extend(tensor_f32(&file, &format!("{p}.attention.self.query.weight"))?);
            qkv_raw.extend(tensor_f32(&file, &format!("{p}.attention.self.key.weight"))?);
            qkv_raw.extend(tensor_f32(&file, &format!("{p}.attention.self.value.weight"))?);
            let mut qkv_b = Vec::with_capacity(3 * a);
            qkv_b.extend(tensor_f32(&file, &format!("{p}.attention.self.query.bias"))?);
            qkv_b.extend(tensor_f32(&file, &format!("{p}.attention.self.key.bias"))?);
            qkv_b.extend(tensor_f32(&file, &format!("{p}.attention.self.value.bias"))?);

            let out_raw = tensor_f32(&file, &format!("{p}.attention.output.dense.weight"))?;
            let out_b = tensor_f32(&file, &format!("{p}.attention.output.dense.bias"))?;
            let attn_ln = LayerNormWeights::load(&file, &format!("{p}.attention.output.LayerNorm"), cfg.layer_norm_eps)?;

            let inter_raw = tensor_f32(&file, &format!("{p}.intermediate.dense.weight"))?;
            let inter_b = tensor_f32(&file, &format!("{p}.intermediate.dense.bias"))?;
            let down_raw = tensor_f32(&file, &format!("{p}.output.dense.weight"))?;
            let down_b = tensor_f32(&file, &format!("{p}.output.dense.bias"))?;
            let out_ln = LayerNormWeights::load(&file, &format!("{p}.output.LayerNorm"), cfg.layer_norm_eps)?;

            layers.push(BertLayer {
                qkv_w: quant.pack_f32(&qkv_raw, 3 * a, h),
                qkv_b,
                out_w: quant.pack_f32(&out_raw, h, a),
                out_b,
                attn_ln,
                inter_w: quant.pack_f32(&inter_raw, inter, h),
                inter_b,
                down_w: quant.pack_f32(&down_raw, h, inter),
                down_b,
                out_ln,
            });
        }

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
        })
    }

    /// Scores pairs of token and type ids on all threads of the current pool.
    ///
    /// With `states`, also adds [`relation::STATES`] rows per pair: the first token after the last
    /// layer, and the mean of what goes into the last layer and into the one before it.
    pub(super) fn forward(&self, pairs: &[Encoded], states: Option<&mut Vec<f32>>) -> Vec<VerifierScores> {
        let threads = rayon::current_num_threads();
        // One or two pairs would leave threads idle, so these share every layer. With more pairs, waiting for
        // each other after each layer costs more than it gives.
        if (1..=threads / 2).contains(&pairs.len()) {
            return self.pass(pairs, threads, states);
        }
        let parts: Vec<(Vec<VerifierScores>, Vec<f32>)> = split(pairs, threads)
            .into_par_iter()
            .map(|part| {
                let mut own = Vec::new();
                let scores = self.pass(part, 1, states.is_some().then_some(&mut own));
                (scores, own)
            })
            .collect();
        if let Some(states) = states {
            parts.iter().for_each(|(_, own)| states.extend_from_slice(own));
        }
        parts.into_iter().flat_map(|(scores, _)| scores).collect()
    }

    /// One pass over `threads` threads. The rows of all pairs go through each projection together, so its
    /// weights are read from memory once instead of once per pair, and every thread gets as many rows as the
    /// others, wherever a pair ends. Attention stays inside each pair, without padding.
    fn pass(&self, pairs: &[Encoded], threads: usize, mut states: Option<&mut Vec<f32>>) -> Vec<VerifierScores> {
        let (h, a) = (self.hidden, self.heads * self.head_dim);
        let cap = self.max_pos.saturating_sub(self.pos_offset);
        let mut spans = Vec::with_capacity(pairs.len());
        let mut total = 0usize;
        for (ids, _) in pairs {
            let len = ids.len().min(cap);
            spans.push(total..total + len);
            total += len;
        }
        if spans.iter().any(|span| span.is_empty()) {
            if let Some(states) = &mut states {
                states.resize(pairs.len() * relation::STATES * h, 0.0);
            }
            return vec![VerifierScores::default(); pairs.len()];
        }
        let mut x = self.embed(pairs, &spans, total);

        let shares = shares(total, threads);
        let mut scratch: Vec<Scratch> = shares.iter().map(|_| Scratch::default()).collect();
        let mut qkv = vec![0.0f32; total * 3 * a];
        let mut means = [vec![], vec![]];
        for (li, layer) in self.layers.iter().enumerate() {
            let left = self.layers.len() - 1 - li;
            if states.is_some() && left < means.len() {
                means[left] = spans.iter().flat_map(|s| mean(&x[s.start * h..s.end * h], h)).collect();
            }
            let project = |(s, (share, out)): (&mut Scratch, (&Range<usize>, &mut [f32]))| {
                let own = &x[share.start * h..share.end * h];
                layer.qkv_w.matmul_single(own, share.len(), out, false, &mut s.xp);
                for row in out.chunks_exact_mut(3 * a) {
                    for (v, &b) in row.iter_mut().zip(&layer.qkv_b) {
                        *v += b;
                    }
                }
            };
            let parts: Vec<_> = shares.iter().zip(cut(&mut qkv, &shares, 3 * a)).collect();
            scratch.par_iter_mut().zip(parts).for_each(project);

            if left == 0 {
                // Only the first token of each pair is read after the last layer.
                let first: Vec<Queries> = spans.iter().map(|s| (s.clone(), s.start..s.start + 1)).collect();
                x = spans.iter().flat_map(|s| &x[s.start * h..(s.start + 1) * h]).copied().collect();
                self.mix(layer, &qkv, &first, &mut x, &mut scratch[0]);
            } else {
                let parts: Vec<_> = shares.iter().zip(cut(&mut x, &shares, h)).collect();
                scratch.par_iter_mut().zip(parts).for_each(|(s, (share, x))| {
                    let own = |span: &Range<usize>| span.start.max(share.start)..span.end.min(share.end);
                    let queries: Vec<Queries> = spans
                        .iter()
                        .map(|span| (span.clone(), own(span)))
                        .filter(|q| !q.1.is_empty())
                        .collect();
                    self.mix(layer, &qkv, &queries, x, s);
                });
            }
        }

        let n = spans.len();
        if let Some(states) = &mut states {
            for i in 0..n {
                for rows in [&x, &means[0], &means[1]] {
                    states.extend_from_slice(&rows[i * h..(i + 1) * h]);
                }
            }
        }
        let mut pooled = vec![0.0f32; n * h];
        self.pool_w.matmul_single(&x, n, &mut pooled, false, &mut scratch[0].xp);
        pooled.chunks_exact_mut(h).map(|row| self.classify(row)).collect()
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
    fn mix(&self, layer: &BertLayer, qkv: &[f32], queries: &[Queries], x: &mut [f32], s: &mut Scratch) {
        let (h, a) = (self.hidden, self.heads * self.head_dim);
        let n = x.len() / h;
        s.ctx.clear();
        s.ctx.resize(n * a, 0.0);
        s.proj.resize(n * h, 0.0);
        s.ffn.resize(n * self.inter, 0.0);
        let mut at = 0;
        for (span, rows) in queries {
            let own = &qkv[span.start * 3 * a..span.end * 3 * a];
            s.scores.resize(s.scores.len().max(span.len()), 0.0);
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
                out: &mut s.ctx[at * a..(at + rows.len()) * a],
                scores: &mut s.scores,
            });
            at += rows.len();
        }
        let (proj, ffn) = (&mut s.proj[..n * h], &mut s.ffn[..n * self.inter]);
        layer.out_w.matmul_single(&s.ctx, n, proj, false, &mut s.xp);
        add_residual(x, proj, &layer.out_b);
        layer.attn_ln.apply_in_place(x);

        layer.inter_w.matmul_single(x, n, ffn, false, &mut s.xp);
        math::run(Activate {
            act: Act::GeluErf,
            rows: ffn,
            bias: Some(&layer.inter_b),
        });
        layer.down_w.matmul_single(ffn, n, proj, false, &mut s.xp);
        add_residual(x, proj, &layer.down_b);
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

/// Cuts `pairs` into runs of about `total / parts` tokens each.
fn split(pairs: &[Encoded], parts: usize) -> Vec<&[Encoded]> {
    let total: usize = pairs.iter().map(|p| p.0.len()).sum();
    let mut out = Vec::with_capacity(parts);
    let (mut start, mut seen) = (0, 0);
    for (i, pair) in pairs.iter().enumerate() {
        seen += pair.0.len();
        if seen * parts >= total * (out.len() + 1) {
            out.push(&pairs[start..=i]);
            start = i + 1;
        }
    }
    out
}

/// Cuts `rows` rows into as even shares as whole panels allow, at most one for each thread.
fn shares(rows: usize, threads: usize) -> Vec<Range<usize>> {
    let panels = rows.div_ceil(PANEL);
    let n = threads.clamp(1, panels.max(1));
    (0..n)
        .map(|i| (panels * i / n * PANEL).min(rows)..(panels * (i + 1) / n * PANEL).min(rows))
        .collect()
}

/// The rows of width `width` that belong to each share.
fn cut<'a>(mut rows: &'a mut [f32], shares: &[Range<usize>], width: usize) -> Vec<&'a mut [f32]> {
    let mut out = Vec::with_capacity(shares.len());
    for share in shares {
        let (own, rest) = std::mem::take(&mut rows).split_at_mut(share.len() * width);
        out.push(own);
        rows = rest;
    }
    out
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

    #[test]
    fn a_split_keeps_every_pair_in_order_and_makes_no_more_runs_than_asked() {
        let pair = |len: usize| (vec![len as u32; len], vec![0; len]);
        for lens in [vec![9], vec![9, 9], vec![100, 3, 3, 3], vec![3, 3, 3, 100], vec![20; 7]] {
            let pairs: Vec<Encoded> = lens.iter().map(|&n| pair(n)).collect();
            for parts in 1..6 {
                let runs = split(&pairs, parts);
                assert!(runs.len() <= parts && runs.iter().all(|r| !r.is_empty()), "{lens:?} in {parts}");
                assert_eq!(runs.concat(), pairs, "{lens:?} in {parts}");
            }
        }
    }
}
