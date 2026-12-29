//! The network of [`super::BertVerifier`]: BERT and XLM-RoBERTa encoders with a classifier, without tensor
//! allocations on the hot path. Attention heads and feed-forward blocks may have been thinned out
//! (`tools/train-verifier/distill.py`), so their sizes need not follow from the hidden width.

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
        let first = self.run(pairs, &self.layers, None, crew);
        if first.is_empty() {
            return vec![VerifierScores::default(); n];
        }
        let mut pooled = vec![0.0f32; n * h];
        self.pool_w.matmul_single(&first, n, &mut pooled, false, &mut PackedInput::new());
        pooled.chunks_exact_mut(h).map(|row| self.classify(row)).collect()
    }

    /// [`relation::STATES`] rows per pair, as `layers` leave them: the first token after the last layer, and
    /// the mean of what goes into the last layer and into the one before it.
    pub(super) fn states(self: &Arc<Self>, pairs: &[Encoded], shared: Shared, layers: &Layers, crew: &Crew) -> Vec<f32> {
        let states = self.run(pairs, layers, Some(shared), crew);
        if states.is_empty() {
            return vec![0.0; pairs.len() * relation::STATES * self.hidden];
        }
        states
    }

    /// Reads `pairs` with `layers`: the first token's last state of each, or with `shared` the rows that
    /// [`FastBert::states`] describes. Empty when there is nothing to read.
    fn run(self: &Arc<Self>, pairs: &[Encoded], layers: &Layers, shared: Option<Shared>, crew: &Crew) -> Vec<f32> {
        if pairs.iter().any(|(ids, _)| ids.is_empty()) {
            return Vec::new();
        }
        let mut order: Vec<usize> = (0..pairs.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(pairs[i].0.len()));
        let pass = Reading {
            model: self.clone(),
            layers: layers.clone(),
            pairs: pairs.to_vec(),
            order,
            shared,
        };
        crew.run(pass, Vec::new(), Clone::clone)
    }

    /// The rows of a pair that go into the first layer. `shared` is added to those that `true` marks.
    fn embed(&self, (ids, types): &Encoded, shared: Option<(&[f32], &[bool])>) -> Vec<f32> {
        let h = self.hidden;
        let ids = &ids[..ids.len().min(self.max_pos.saturating_sub(self.pos_offset))];
        let type_cnt = (self.type_emb.len() / h).max(1);
        let mut x = Vec::new();
        self.word_emb.lookup_rows(ids, h, &mut x);
        for (t, dst) in x.chunks_exact_mut(h).enumerate() {
            let tid = (types[t] as usize).min(type_cnt - 1);
            let pos = (t + self.pos_offset).min(self.max_pos.saturating_sub(1));
            let p = &self.pos_emb[pos * h..(pos + 1) * h];
            let ty = &self.type_emb[tid * h..(tid + 1) * h];
            for d in 0..h {
                dst[d] += p[d] + ty[d];
            }
            if let Some((value, _)) = shared.filter(|(_, marks)| marks[t]) {
                dst.iter_mut().zip(value).for_each(|(d, v)| *d += v);
            }
        }
        self.emb_ln.apply_in_place(&mut x);
        x
    }

    /// Reads one pair with `layers`; what it returns is in [`FastBert::run`].
    fn read(&self, pair: &Encoded, layers: &[BertLayer], shared: Option<(&[f32], &[bool])>) -> Vec<f32> {
        let (h, stride) = (self.hidden, 3 * self.heads * self.head_dim);
        let mut x = self.embed(pair, shared);
        let n = x.len() / h;
        let (mut qkv, mut xp) = (vec![0.0f32; n * stride], PackedInput::new());
        let mut means = Vec::new();
        for (i, layer) in layers.iter().enumerate() {
            if shared.is_some() && i + 2 >= layers.len() {
                means.push(mean(&x, h));
            }
            layer.qkv_w.matmul_single(&x, n, &mut qkv, false, &mut xp);
            for row in qkv.chunks_exact_mut(stride) {
                for (v, &b) in row.iter_mut().zip(&layer.qkv_b) {
                    *v += b;
                }
            }
            if i + 1 == layers.len() {
                // Only the first token is read after the last layer.
                x.truncate(h);
            }
            self.mix(layer, &qkv, n, &mut x, &mut xp);
        }
        for mean in means.into_iter().rev() {
            x.extend(mean);
        }
        x
    }

    /// What follows the projections in `layer`, for the first rows `x` of a pair of `tokens`: attention over the
    /// whole pair, then the feed-forward block.
    fn mix(&self, layer: &BertLayer, qkv: &[f32], tokens: usize, x: &mut [f32], xp: &mut PackedInput) {
        let (h, a) = (self.hidden, self.heads * self.head_dim);
        let n = x.len() / h;
        let mut ctx = vec![0.0f32; n * a];
        math::run(Attention {
            q: qkv,
            q_stride: 3 * a,
            kv: qkv,
            kv_stride: 3 * a,
            k_off: a,
            v_off: 2 * a,
            q_start: 0,
            q_count: n,
            tokens,
            h: a,
            head_dim: self.head_dim,
            scale: (self.head_dim as f32).powf(-0.5),
            half_window: None,
            out: &mut ctx,
            scores: &mut vec![0.0f32; tokens],
        });
        let (mut proj, mut ffn) = (vec![0.0f32; n * h], vec![0.0f32; n * self.inter]);
        layer.out_w.matmul_single(&ctx, n, &mut proj, false, xp);
        add_residual(x, &proj, &layer.out_b);
        layer.attn_ln.apply_in_place(x);

        layer.inter_w.matmul_single(x, n, &mut ffn, false, xp);
        math::run(Activate {
            act: Act::GeluErf,
            rows: &mut ffn,
            bias: Some(&layer.inter_b),
        });
        layer.down_w.matmul_single(&ffn, n, &mut proj, false, xp);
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

/// One pass over a batch of pairs, in one step: each pair is a part, and whoever takes it reads it through all
/// layers. So no thread waits for another before the end, and a pair's rows stay in its thread's cache.
struct Reading {
    model: Arc<FastBert>,
    layers: Layers,
    pairs: Vec<Encoded>,
    /// The longest pairs first, so that the threads end at about the same time.
    order: Vec<usize>,
    /// Set when two memories are compared: then the rows of [`FastBert::states`] are wanted.
    shared: Option<Shared>,
}

impl Pass for Reading {
    /// What [`FastBert::read`] says of each pair, in order.
    type State = Vec<f32>;

    fn parts(&self, step: usize, _: &Vec<f32>, _: usize) -> usize {
        if step == 0 {
            self.pairs.len()
        } else {
            0
        }
    }

    fn work(&self, _: usize, part: usize) -> u64 {
        self.pairs[self.order[part]].0.len() as u64
    }

    fn part(&self, _: usize, _: &Vec<f32>, part: usize, _: usize) -> Vec<f32> {
        let i = self.order[part];
        let shared = self.shared.as_ref().map(|(value, marks)| (value.as_ref(), marks[i].as_slice()));
        self.model.read(&self.pairs[i], &self.layers, shared)
    }

    fn next(&self, _: usize, _: &Vec<f32>, mut parts: Vec<Vec<f32>>) -> Vec<f32> {
        let mut back = vec![0; parts.len()];
        for (part, &i) in self.order.iter().enumerate() {
            back[i] = part;
        }
        back.into_iter().flat_map(|part| std::mem::take(&mut parts[part])).collect()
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

/// What is added to the vector of a token that both texts of its pair have, and which tokens of each pair those are.
pub(super) type Shared = (Arc<[f32]>, Vec<Vec<bool>>);

/// Token ids and type ids of one pair.
pub(super) type Encoded = (Vec<u32>, Vec<u32>);
