//! Fast pure-Rust CPU SIMD `BertForSequenceClassification` semantic verifier (`ports::Verifier`).
//!
//! Reuses the NEON / AVX2 / AVX-512 [`PackedWeight`] F32 GEMM kernels from `granite::short` with
//! zero Candle tensor allocations on the hot path, one pass per thread over the unpadded rows of its
//! share of the candidate pairs, final-layer CLS-only rows, and zero nested rayon splitting
//! (`<= 1e-6` numerical parity against PyTorch with exact weights).
//!
//! Automatically adapts via `config.json`'s `id2label` to:
//! - 5-class Laya-style System-1 Memory Decision Model (`absent`, `supports`, `contradicts`,
//!   `context_only`, `supersedes`)
//! - 4-class Memory Verifier (`absent`, `supports`, `contradicts`, `context_only`)
//! - 3-class standard NLI (`contradiction`, `entailment`, `neutral`)
//! Works identically across both 22M `MiniLM-L6-H384` and 4.4M `BERT-Tiny L2-H128` checkpoints.

use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use agent_memory_core::ports::{EmbedError, Relation, Verifier, VerifierScores};
use rayon::prelude::*;
use tokenizers::{Tokenizer, TruncationParams, TruncationStrategy};

use crate::granite::math::{self, Act, Activate, Attention, LayerNorm};
use crate::granite::short::{PackedInput, PackedWeight};
use crate::quant::WeightQuant;
use crate::relation::{self, RelationReadOut};
use crate::rerank::BertConfig;
use crate::stfile::StFile;
use crate::word_emb::{err, tensor_f32, WordEmb};
use crate::{hash_file, manifest::WEIGHTS};

/// Scores remembered at most (about 200 KiB).
const RECENT_PAIRS: usize = 4_096;

/// Environment variable naming the local semantic verifier model directory.
pub const VERIFIER_DIR_ENV: &str = "AGENT_MEMORY_VERIFIER_DIR";

#[derive(Clone, Copy)]
struct LabelMap {
    num_labels: usize,
    absent: Option<usize>,
    support: Option<usize>,
    contradict: Option<usize>,
    context_only: Option<usize>,
    supersedes: Option<usize>,
}

impl LabelMap {
    fn from_config(json: &[u8]) -> Result<Self, EmbedError> {
        let v: serde_json::Value = serde_json::from_slice(json).map_err(|e| err("config.json", e))?;
        let mut map = Self {
            num_labels: 0,
            absent: None,
            support: None,
            contradict: None,
            context_only: None,
            supersedes: None,
        };
        if let Some(obj) = v.get("id2label").and_then(|x| x.as_object()) {
            for (k, val) in obj {
                let Ok(idx) = k.parse::<usize>() else { continue };
                map.num_labels = map.num_labels.max(idx + 1);
                let name = val.as_str().unwrap_or_default().to_ascii_lowercase();
                if name.contains("absent") || name.contains("neutral") || name.contains("irrelevant") {
                    map.absent = Some(idx);
                } else if name.contains("support") || name.contains("entail") {
                    map.support = Some(idx);
                } else if name.contains("contradict") {
                    map.contradict = Some(idx);
                } else if name.contains("context") {
                    map.context_only = Some(idx);
                } else if name.contains("supersed") || name.contains("replaces") || name.contains("invalidat") {
                    map.supersedes = Some(idx);
                }
            }
        }
        if map.num_labels == 0 {
            map.num_labels = v.get("num_labels").and_then(|x| x.as_u64()).unwrap_or(4) as usize;
        }
        if map.support.is_none() && (map.num_labels == 4 || map.num_labels == 5) {
            map.absent = Some(0);
            map.support = Some(1);
            map.contradict = Some(2);
            map.context_only = Some(3);
            if map.num_labels == 5 {
                map.supersedes = Some(4);
            }
        }
        if map.num_labels < 2 || map.support.is_none() {
            return Err(err("id2label", "unsupported classifier label mapping"));
        }
        Ok(map)
    }

    fn scores(self, probs: &[f32]) -> VerifierScores {
        VerifierScores {
            absent: self.absent.and_then(|i| probs.get(i).copied()).unwrap_or(0.0),
            support: self.support.and_then(|i| probs.get(i).copied()).unwrap_or(0.0),
            contradict: self.contradict.and_then(|i| probs.get(i).copied()).unwrap_or(0.0),
            context_only: self.context_only.and_then(|i| probs.get(i).copied()).unwrap_or(0.0),
            supersedes: self.supersedes.and_then(|i| probs.get(i).copied()).unwrap_or(0.0),
        }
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

struct FastBert {
    hidden: usize,
    inter: usize,
    head_dim: usize,
    max_pos: usize,
    pos_offset: usize,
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
    fn load(file: StFile, cfg: &BertConfig, is_roberta: bool, labels: LabelMap, quant: WeightQuant) -> Result<Self, EmbedError> {
        let (h, inter) = (cfg.hidden_size, cfg.intermediate_size);
        let prefix = if is_roberta { "roberta" } else { "bert" };
        let pos_offset = if is_roberta { cfg.pad_token_id as usize + 1 } else { 0 };
        let pos_emb = tensor_f32(&file, &format!("{prefix}.embeddings.position_embeddings.weight"))?;
        let type_emb = tensor_f32(&file, &format!("{prefix}.embeddings.token_type_embeddings.weight"))?;
        let emb_ln = LayerNormWeights::load(&file, &format!("{prefix}.embeddings.LayerNorm"), cfg.layer_norm_eps)?;

        let mut layers = Vec::with_capacity(cfg.num_hidden_layers);
        for i in 0..cfg.num_hidden_layers {
            let p = format!("{prefix}.encoder.layer.{i}");
            let mut qkv_raw = Vec::with_capacity(3 * h * h);
            qkv_raw.extend(tensor_f32(&file, &format!("{p}.attention.self.query.weight"))?);
            qkv_raw.extend(tensor_f32(&file, &format!("{p}.attention.self.key.weight"))?);
            qkv_raw.extend(tensor_f32(&file, &format!("{p}.attention.self.value.weight"))?);
            let mut qkv_b = Vec::with_capacity(3 * h);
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
                qkv_w: quant.pack_f32(&qkv_raw, 3 * h, h),
                qkv_b,
                out_w: quant.pack_f32(&out_raw, h, h),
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
            head_dim: h / cfg.num_attention_heads,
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

    /// Scores several pairs of token and type ids in one pass. The rows of all pairs go through each
    /// projection together, so its weights are read from memory once instead of once per pair;
    /// attention stays inside each pair, without padding.
    ///
    /// With `states`, also adds [`relation::STATES`] rows per pair: the first token after the last
    /// layer, and the mean of what goes into the last layer and into the one before it.
    fn forward(&self, pairs: &[Encoded], mut states: Option<&mut Vec<f32>>) -> Vec<VerifierScores> {
        let h = self.hidden;
        let cap = self.max_pos.saturating_sub(self.pos_offset);
        let mut spans = Vec::with_capacity(pairs.len());
        let mut total = 0usize;
        for (ids, _) in pairs {
            let len = ids.len().min(cap);
            spans.push((total, len));
            total += len;
        }
        if spans.iter().any(|&(_, len)| len == 0) {
            if let Some(states) = &mut states {
                states.resize(pairs.len() * relation::STATES * h, 0.0);
            }
            return vec![VerifierScores::default(); pairs.len()];
        }
        let mut x = Vec::with_capacity(total * h);
        let mut rows = Vec::new();
        let type_cnt = (self.type_emb.len() / h).max(1);
        for ((ids, types), &(_, len)) in pairs.iter().zip(&spans) {
            self.word_emb.lookup_rows(&ids[..len], h, &mut rows);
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

        let mut xp = PackedInput::new();
        let mut qkv = vec![0.0f32; total * 3 * h];
        let mut ctx = vec![0.0f32; total * h];
        let mut proj = vec![0.0f32; total * h];
        let mut ffn = vec![0.0f32; total * self.inter];
        let mut scores = vec![0.0f32; spans.iter().map(|s| s.1).max().unwrap_or(0)];
        let scale = (self.head_dim as f32).powf(-0.5);

        let mut means = [vec![], vec![]];
        for (li, layer) in self.layers.iter().enumerate() {
            let left = self.layers.len() - 1 - li;
            if states.is_some() && left < means.len() {
                means[left] = spans.iter().flat_map(|&(off, len)| mean(&x[off * h..(off + len) * h], h)).collect();
            }
            layer.qkv_w.matmul_single(&x, total, &mut qkv, false, &mut xp);
            for row in qkv.chunks_exact_mut(3 * h) {
                for (v, &b) in row.iter_mut().zip(&layer.qkv_b) {
                    *v += b;
                }
            }

            // Only the first token of each pair is read after the last layer.
            let cls_only = li + 1 == self.layers.len();
            let sq = if cls_only { spans.len() } else { total };
            ctx[..sq * h].fill(0.0);
            for (i, &(off, len)) in spans.iter().enumerate() {
                let (at, queries) = if cls_only { (i, 1) } else { (off, len) };
                let own = &qkv[off * 3 * h..(off + len) * 3 * h];
                math::run(Attention {
                    q: own,
                    q_stride: 3 * h,
                    kv: own,
                    kv_stride: 3 * h,
                    k_off: h,
                    v_off: 2 * h,
                    q_start: 0,
                    q_count: queries,
                    tokens: len,
                    h,
                    head_dim: self.head_dim,
                    scale,
                    half_window: None,
                    out: &mut ctx[at * h..(at + queries) * h],
                    scores: &mut scores,
                });
                if cls_only {
                    x.copy_within(off * h..(off + 1) * h, i * h);
                }
            }

            let (x, proj, ffn) = (&mut x[..sq * h], &mut proj[..sq * h], &mut ffn[..sq * self.inter]);
            layer.out_w.matmul_single(&ctx[..sq * h], sq, proj, false, &mut xp);
            add_residual(x, proj, &layer.out_b);
            layer.attn_ln.apply_in_place(x);

            layer.inter_w.matmul_single(x, sq, ffn, false, &mut xp);
            math::run(Activate {
                act: Act::GeluErf,
                rows: ffn,
                bias: Some(&layer.inter_b),
            });
            layer.down_w.matmul_single(ffn, sq, proj, false, &mut xp);
            add_residual(x, proj, &layer.down_b);
            layer.out_ln.apply_in_place(x);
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
        self.pool_w.matmul_single(&x[..n * h], n, &mut pooled, false, &mut xp);
        pooled.chunks_exact_mut(h).map(|row| self.classify(row)).collect()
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
type Encoded = (Vec<u32>, Vec<u32>);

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

struct GateGuard<'a>(&'a (Mutex<bool>, Condvar));

impl Drop for GateGuard<'_> {
    fn drop(&mut self) {
        let mut busy = self.0 .0.lock().unwrap_or_else(|e| e.into_inner());
        *busy = false;
        self.0 .1.notify_one();
    }
}

/// Pure-Rust CPU SIMD cross-encoder implementing [`Verifier`].
pub struct BertVerifier {
    model: FastBert,
    tokenizer: Tokenizer,
    pool: rayon::ThreadPool,
    /// Single-flight CPU gate: bounds concurrent neural batches so 2-vCPU servers never thrash.
    gate: (Mutex<bool>, Condvar),
    /// Scores of recent pairs by a keyed hash of their texts, which are not kept. The same two
    /// memories are compared again and again by different questions, and a score never changes.
    recent: Mutex<HashMap<u64, VerifierScores>>,
    hasher: RandomState,
    /// The model was trained to tell what kind of request a query is (`query_intent` in `config.json`).
    reads_intent: bool,
    weights: PathBuf,
    /// `None` inside for weights that no read-out was fitted on. Looked up by the first call that needs
    /// it: that hashes the weights, which a read waiting for the model should not wait for.
    relation: OnceLock<Option<RelationReadOut>>,
}

impl BertVerifier {
    /// Checks that `dir` holds a verifier this build can run, without reading the weights.
    pub fn check_dir(dir: &Path) -> Result<(), EmbedError> {
        let cfg = std::fs::read(dir.join("config.json")).map_err(|e| err("config.json", e))?;
        BertConfig::parse(&cfg).map_err(|e| err("config.json", e))?;
        LabelMap::from_config(&cfg)?;
        for file in ["model.safetensors", "tokenizer.json"] {
            std::fs::File::open(dir.join(file)).map_err(|e| err(file, e))?;
        }
        Ok(())
    }

    /// Loads `config.json`, `model.safetensors`, and `tokenizer.json` from `dir`.
    pub fn load(dir: &Path, max_len: usize, threads: usize, quant: WeightQuant) -> Result<Self, EmbedError> {
        let cfg_bytes = std::fs::read(dir.join("config.json")).map_err(|e| err("config.json", e))?;
        let cfg = BertConfig::parse(&cfg_bytes).map_err(|e| err("config.json", e))?;
        let json: serde_json::Value = serde_json::from_slice(&cfg_bytes).map_err(|e| err("config.json", e))?;
        let is_roberta = matches!(json["model_type"].as_str(), Some("xlm-roberta" | "roberta" | "camembert"));
        let labels = LabelMap::from_config(&cfg_bytes)?;
        let weights = dir.join(WEIGHTS);
        let file = StFile::open(&weights).map_err(|e| err("weights", e))?;
        let model = FastBert::load(file, &cfg, is_roberta, labels, quant)?;
        let pos_cap = cfg.max_position_embeddings.saturating_sub(model.pos_offset).max(32);
        let mut tokenizer = Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e| err("tokenizer.json", e))?;
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: max_len.clamp(32, pos_cap),
                strategy: TruncationStrategy::LongestFirst,
                ..Default::default()
            }))
            .map_err(|e| err("truncation", e))?;
        tokenizer.with_padding(None);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads.max(1))
            .thread_name(|i| format!("am-verify-{i}"))
            .build()
            .map_err(|e| err("thread pool", e))?;
        Ok(Self {
            model,
            tokenizer,
            pool,
            gate: (Mutex::new(false), Condvar::new()),
            recent: Mutex::default(),
            hasher: RandomState::new(),
            reads_intent: json["query_intent"] == true,
            weights,
            relation: OnceLock::new(),
        })
    }

    fn encode(&self, pair: (&str, &str)) -> Result<Encoded, EmbedError> {
        let enc = self.tokenizer.encode(pair, true).map_err(|e| err("tokenize", e))?;
        Ok((enc.get_ids().to_vec(), enc.get_type_ids().to_vec()))
    }

    fn acquire(&self, max_wait: Option<Duration>) -> Option<GateGuard<'_>> {
        let mut busy = self.gate.0.lock().unwrap_or_else(|e| e.into_inner());
        match max_wait {
            None => {
                while *busy {
                    busy = self.gate.1.wait(busy).unwrap_or_else(|e| e.into_inner());
                }
            }
            Some(wait) => {
                let deadline = Instant::now() + wait;
                while *busy {
                    let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                        return None;
                    };
                    if rem.is_zero() {
                        return None;
                    }
                    let (g, _) = self.gate.1.wait_timeout(busy, rem).unwrap_or_else(|e| e.into_inner());
                    busy = g;
                }
            }
        }
        *busy = true;
        Some(GateGuard(&self.gate))
    }

    /// Scores `pairs`, running the model only for those it has not scored lately. `None`: the model
    /// was busy for `max_wait`.
    fn score(&self, pairs: &[(&str, &str)], max_wait: Option<Duration>) -> Result<Option<Vec<VerifierScores>>, EmbedError> {
        let keys: Vec<u64> = pairs.iter().map(|pair| self.hasher.hash_one(pair)).collect();
        let mut scores: Vec<Option<VerifierScores>> = {
            let recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
            keys.iter().map(|key| recent.get(key).copied()).collect()
        };
        let missing: Vec<usize> = (0..pairs.len()).filter(|&i| scores[i].is_none()).collect();
        if !missing.is_empty() {
            let Some(_guard) = self.acquire(max_wait) else {
                return Ok(None);
            };
            let encoded = missing.iter().map(|&i| self.encode(pairs[i])).collect::<Result<Vec<_>, _>>()?;
            let parts = split(&encoded, self.pool.current_num_threads());
            let new: Vec<VerifierScores> = self
                .pool
                .install(|| parts.into_par_iter().flat_map_iter(|part| self.model.forward(part, None)).collect());
            let mut recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
            if recent.len() + new.len() > RECENT_PAIRS {
                recent.clear();
            }
            for (i, score) in missing.into_iter().zip(new) {
                recent.insert(keys[i], score);
                scores[i] = Some(score);
            }
        }
        Ok(scores.into_iter().collect())
    }
}

impl Verifier for BertVerifier {
    fn ready(&self) -> bool {
        true
    }

    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        Ok(self.score(pairs, None)?.unwrap_or_default())
    }

    fn verify_within(&self, pairs: &[(&str, &str)], max_wait: Duration) -> Result<Option<Vec<VerifierScores>>, EmbedError> {
        self.score(pairs, Some(max_wait))
    }

    fn relate(&self, pairs: &[(&str, &str)]) -> Result<Option<Vec<Relation>>, EmbedError> {
        let read_out = || {
            let found = RelationReadOut::of(&hash_file(&self.weights).ok()?, self.model.hidden);
            if found.is_none() {
                eprintln!("agent-memoryd: this verifier cannot relate memories, so none are compared by meaning in the background");
            }
            found
        };
        let Some(relation) = self.relation.get_or_init(read_out) else {
            return Ok(None);
        };
        let both = pairs.iter().flat_map(|&(later, earlier)| [(later, earlier), (earlier, later)]);
        let encoded = both.map(|pair| self.encode(pair)).collect::<Result<Vec<_>, _>>()?;
        let parts = split(&encoded, self.pool.current_num_threads());
        let _guard = self.acquire(None);
        let states: Vec<f32> = self.pool.install(|| {
            let read = |part| {
                let mut states = Vec::new();
                self.model.forward(part, Some(&mut states));
                states
            };
            parts.into_par_iter().flat_map_iter(read).collect()
        });
        Ok(Some(relation.read(&states)))
    }

    fn reads_intent(&self) -> bool {
        self.reads_intent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    #[ignore = "requires AGENT_MEMORY_VERIFIER_DIR on disk"]
    fn bert_verifier_parity_and_cpu_latency() {
        let dir = std::env::var(VERIFIER_DIR_ENV).expect("set AGENT_MEMORY_VERIFIER_DIR");
        let pairs = [
            (
                "Where are the spare keys kept?",
                "The spare keys are kept inside the blue tin on the top pantry shelf.",
            ),
            (
                "Where are the spare keys kept?",
                "The front porch lock was replaced with a brass deadbolt.",
            ),
            ("What was the invoice charge?", "The signed invoice states 240 euros."),
            ("The signed invoice states 240 euros.", "The bank voucher states 315 euros."),
            (
                "Could you suggest a good cover for the basin?",
                "A mesh cover catches falling leaves before they hit the basin.",
            ),
            (
                "What did we work on yesterday?",
                "[Event yesterday (2025-06-13) | Today 2025-06-14] Replaced the rear brake cable on the commuter bike.",
            ),
            (
                "What did we work on yesterday?",
                "[Event 12 days ago (2025-06-02) | Today 2025-06-14] Replaced the rear brake cable on the commuter bike.",
            ),
            (
                "Following the cutover, payroll-engine has moved to port 9443.",
                "The active port for payroll-engine is 8080.",
            ),
            (
                "The active port for payroll-engine is 8080.",
                "Following the cutover, payroll-engine has moved to port 9443.",
            ),
        ];
        for threads in [1usize, 2, 4] {
            let v = BertVerifier::load(Path::new(&dir), 160, threads, WeightQuant::VERIFIER.or_env()).expect("load verifier");
            let scores = v.verify(&pairs).expect("verify");
            if threads == 1 {
                for ((l, r), s) in pairs.iter().zip(&scores) {
                    eprintln!(
                        "PARITY | absent={:.6} supports={:.6} contradicts={:.6} context_only={:.6} supersedes={:.6} | {} || {}",
                        s.absent, s.support, s.contradict, s.context_only, s.supersedes, l, r
                    );
                }
                let samples_path = Path::new(&dir).join("parity_samples.json");
                if samples_path.is_file() {
                    let raw = std::fs::read_to_string(&samples_path).expect("read parity_samples.json");
                    let items: Vec<serde_json::Value> = serde_json::from_str(&raw).expect("parse parity_samples.json");
                    let mut max_delta = 0.0f32;
                    for item in &items {
                        let a = item["a"].as_str().unwrap();
                        let b = item["b"].as_str().unwrap();
                        let exp: Vec<f32> = item["probs"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|x| x.as_f64().unwrap() as f32)
                            .collect();
                        let got = v.verify(&[(a, b)]).expect("verify sample")[0];
                        let got_v = [got.absent, got.support, got.contradict, got.context_only, got.supersedes];
                        for (g, e) in got_v.iter().zip(&exp) {
                            max_delta = max_delta.max((g - e).abs());
                        }
                    }
                    eprintln!("PARITY_SAMPLES_JSON | count={} max_abs_delta={:.6e}", items.len(), max_delta);
                    assert!(max_delta < 5e-4, "parity_samples.json max_abs_delta={max_delta} exceeded 5e-4");
                }
            }
            for batch in [1usize, 4, 6] {
                let mut times_ms = Vec::with_capacity(20);
                for round in 0..20 {
                    // New texts each time: the scores of recent pairs are remembered.
                    let texts: Vec<String> = pairs[..batch].iter().map(|p| format!("{} {threads}{batch}{round}", p.1)).collect();
                    let slice: Vec<(&str, &str)> = pairs.iter().zip(&texts).map(|(p, t)| (p.0, t.as_str())).collect();
                    let t0 = std::time::Instant::now();
                    let _ = v.verify(&slice).expect("verify");
                    times_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
                }
                times_ms.sort_by(|a, b| a.total_cmp(b));
                eprintln!(
                    "CPU_LATENCY | threads={} batch={} p50={:.2}ms p95={:.2}ms min={:.2}ms",
                    threads, batch, times_ms[10], times_ms[19], times_ms[0]
                );
            }
        }
    }
}
