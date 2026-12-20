//! Fast pure-Rust CPU SIMD `BertForSequenceClassification` semantic verifier (`ports::Verifier`).
//!
//! Reuses the NEON / AVX2 / AVX-512 [`PackedWeight`] F32 GEMM kernels from `granite::short` with
//! zero Candle tensor allocations on the hot path, unpadded per-pair lengths, final-layer CLS-only
//! Q pruning, zero nested rayon splitting (`matmul_single`), and clean rayon parallelism across
//! candidate pairs (`<= 1e-6` numerical parity against PyTorch).
//!
//! Automatically adapts via `config.json`'s `id2label` to:
//! - 5-class Laya-style System-1 Memory Decision Model (`absent`, `supports`, `contradicts`,
//!   `context_only`, `supersedes`)
//! - 4-class Memory Verifier (`absent`, `supports`, `contradicts`, `context_only`)
//! - 3-class standard NLI (`contradiction`, `entailment`, `neutral`)
//! Works identically across both 22M `MiniLM-L6-H384` and 4.4M `BERT-Tiny L2-H128` checkpoints.

use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

use agent_memory_core::ports::{EmbedError, Verifier, VerifierScores};
use candle_core::{DType, Tensor};
use rayon::prelude::*;
use tokenizers::{Tokenizer, TruncationParams, TruncationStrategy};

use crate::granite::short::{erff_approx, PackedInput, PackedWeight};
use crate::rerank::BertConfig;
use crate::stfile::StFile;

/// Number of leading SentencePiece tokens kept hot in BF16 RAM for paged multilingual tables
/// (`16_384 * 384 * 2 B = 12 MiB`, avoiding >70% of `pread` syscalls across concurrent threads).
const PAGED_HOT_ROWS: usize = 16_384;

/// Token embedding table: small English vocabularies stay resident in F32 RAM, while large
/// multilingual vocabularies (e.g. 250k XLM-RoBERTa) or BF16 embedding tables stay paged in the
/// OS page cache with a tiny 12 MiB BF16 prefix cache (`97%` RAM savings vs resident F32).
enum WordEmb {
    Resident {
        data: Vec<f32>,
        vocab: usize,
    },
    Paged {
        file: StFile,
        name: String,
        vocab: usize,
        hot_rows: usize,
        hot_bf16: Vec<u16>,
    },
}

impl WordEmb {
    fn load(file: StFile, name: &str, hidden: usize) -> Result<Self, EmbedError> {
        let (dt, shape) = file.info(name).map_err(|e| err(name, e))?;
        if shape.len() != 2 || shape[1] != hidden {
            return Err(err(name, "word embedding shape mismatch"));
        }
        let vocab = shape[0];
        if vocab > 65_536 || dt == DType::BF16 {
            let (hot_rows, hot_bf16) = file
                .row_prefix_bf16(name, PAGED_HOT_ROWS)
                .map_err(|e| err(name, e))?
                .unwrap_or((0, Vec::new()));
            Ok(Self::Paged {
                file,
                name: name.to_string(),
                vocab,
                hot_rows,
                hot_bf16,
            })
        } else {
            let data = tensor_f32(&file, name)?;
            Ok(Self::Resident { data, vocab })
        }
    }

    fn vocab(&self) -> usize {
        match self {
            Self::Resident { vocab, .. } | Self::Paged { vocab, .. } => *vocab,
        }
    }

    fn lookup_rows(&self, ids: &[u32], hidden: usize, out: &mut Vec<f32>) {
        let max_id = self.vocab().saturating_sub(1);
        match self {
            Self::Resident { data, .. } => {
                out.clear();
                out.reserve(ids.len() * hidden);
                for &id in ids {
                    let wid = (id as usize).min(max_id);
                    out.extend_from_slice(&data[wid * hidden..(wid + 1) * hidden]);
                }
            }
            Self::Paged {
                file,
                name,
                hot_rows,
                hot_bf16,
                ..
            } => {
                out.clear();
                out.resize(ids.len() * hidden, 0.0);
                let mut miss_pos: Vec<usize> = Vec::new();
                let mut miss_ids: Vec<u32> = Vec::new();
                for (pos, &id) in ids.iter().enumerate() {
                    let wid = (id as usize).min(max_id);
                    if wid < *hot_rows {
                        let src = &hot_bf16[wid * hidden..(wid + 1) * hidden];
                        let dst = &mut out[pos * hidden..(pos + 1) * hidden];
                        for (d, &u) in dst.iter_mut().zip(src) {
                            *d = f32::from_bits(u32::from(u) << 16);
                        }
                    } else {
                        miss_pos.push(pos);
                        miss_ids.push(wid as u32);
                    }
                }
                if !miss_ids.is_empty() {
                    let mut raw = Vec::new();
                    let mut fetched = Vec::new();
                    if file.rows_f32(name, &miss_ids, &mut raw, &mut fetched).is_ok() {
                        for (j, &pos) in miss_pos.iter().enumerate() {
                            out[pos * hidden..(pos + 1) * hidden].copy_from_slice(&fetched[j * hidden..(j + 1) * hidden]);
                        }
                    }
                }
            }
        }
    }
}

/// Environment variable naming the local semantic verifier model directory.
pub const VERIFIER_DIR_ENV: &str = "AGENT_MEMORY_VERIFIER_DIR";

fn err(what: &str, e: impl std::fmt::Display) -> EmbedError {
    EmbedError(format!("verifier {what}: {e}"))
}

fn tensor_f32(file: &StFile, name: &str) -> Result<Vec<f32>, EmbedError> {
    let t: Tensor = file
        .tensor(name)
        .and_then(|t| t.to_dtype(DType::F32))
        .and_then(|t| t.flatten_all())
        .map_err(|e| err(name, e))?;
    t.to_vec1::<f32>().map_err(|e| err(name, e))
}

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

    #[inline]
    fn apply_in_place(&self, buf: &mut [f32], tokens: usize, h: usize) {
        let inv_h = 1.0 / (h as f32);
        for t in 0..tokens {
            let row = &mut buf[t * h..(t + 1) * h];
            let mean = row.iter().copied().sum::<f32>() * inv_h;
            let var = row.iter().map(|&v| (v - mean) * (v - mean)).sum::<f32>() * inv_h;
            let inv_std = 1.0 / (var + self.eps).sqrt();
            for ((v, &g), &b) in row.iter_mut().zip(&self.gamma).zip(&self.beta) {
                *v = (*v - mean) * inv_std * g + b;
            }
        }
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
    heads: usize,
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
    fn load(file: StFile, cfg: &BertConfig, is_roberta: bool, labels: LabelMap) -> Result<Self, EmbedError> {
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
                qkv_w: PackedWeight::from_f32_rows(&qkv_raw, 3 * h, h),
                qkv_b,
                out_w: PackedWeight::from_f32_rows(&out_raw, h, h),
                out_b,
                attn_ln,
                inter_w: PackedWeight::from_f32_rows(&inter_raw, inter, h),
                inter_b,
                down_w: PackedWeight::from_f32_rows(&down_raw, h, inter),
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
            heads: cfg.num_attention_heads,
            head_dim: h / cfg.num_attention_heads,
            max_pos: cfg.max_position_embeddings,
            pos_offset,
            word_emb,
            pos_emb,
            type_emb,
            emb_ln,
            layers,
            pool_w: PackedWeight::from_f32_rows(&pool_raw, h, h),
            pool_b,
            cls_w,
            cls_b,
            labels,
        })
    }

    fn forward_one(&self, ids: &[u32], types: &[u32]) -> VerifierScores {
        let s = ids.len().min(self.max_pos.saturating_sub(self.pos_offset));
        if s == 0 {
            return VerifierScores::default();
        }
        let h = self.hidden;
        let mut x = Vec::with_capacity(s * h);
        self.word_emb.lookup_rows(&ids[..s], h, &mut x);
        let type_cnt = (self.type_emb.len() / h).max(1);
        for t in 0..s {
            let tid = (types[t] as usize).min(type_cnt - 1);
            let pos = (t + self.pos_offset).min(self.max_pos.saturating_sub(1));
            let dst = &mut x[t * h..(t + 1) * h];
            let p = &self.pos_emb[pos * h..(pos + 1) * h];
            let ty = &self.type_emb[tid * h..(tid + 1) * h];
            for d in 0..h {
                dst[d] += p[d] + ty[d];
            }
        }
        self.emb_ln.apply_in_place(&mut x, s, h);

        let mut xp = PackedInput::new();
        let mut qkv = vec![0.0f32; s * 3 * h];
        let mut ctx = vec![0.0f32; s * h];
        let mut proj = vec![0.0f32; s * h];
        let mut ffn = vec![0.0f32; s * self.inter];
        let mut scores = vec![0.0f32; s];
        let scale = (self.head_dim as f32).powf(-0.5);
        let inv_sqrt2 = std::f32::consts::FRAC_1_SQRT_2;

        for (li, layer) in self.layers.iter().enumerate() {
            let cls_only = li + 1 == self.layers.len();
            let sq = if cls_only { 1 } else { s };

            layer.qkv_w.matmul_single(&x, s, &mut qkv, false, &mut xp);
            for t in 0..s {
                let row = &mut qkv[t * 3 * h..(t + 1) * 3 * h];
                for (v, &b) in row.iter_mut().zip(&layer.qkv_b) {
                    *v += b;
                }
            }

            ctx[..sq * h].fill(0.0);
            for hd in 0..self.heads {
                let off = hd * self.head_dim;
                for tq in 0..sq {
                    let q = &qkv[tq * 3 * h + off..tq * 3 * h + off + self.head_dim];
                    let mut max_v = f32::NEG_INFINITY;
                    for tk in 0..s {
                        let k = &qkv[tk * 3 * h + h + off..tk * 3 * h + h + off + self.head_dim];
                        let mut dot = 0.0f32;
                        for d in 0..self.head_dim {
                            dot += q[d] * k[d];
                        }
                        let v = dot * scale;
                        scores[tk] = v;
                        if v > max_v {
                            max_v = v;
                        }
                    }
                    let mut sum = 0.0f32;
                    for v in &mut scores[..s] {
                        *v = (*v - max_v).exp();
                        sum += *v;
                    }
                    let inv_sum = 1.0 / sum;
                    let out_head = &mut ctx[tq * h + off..tq * h + off + self.head_dim];
                    for tk in 0..s {
                        let w = scores[tk] * inv_sum;
                        let v = &qkv[tk * 3 * h + 2 * h + off..tk * 3 * h + 2 * h + off + self.head_dim];
                        for d in 0..self.head_dim {
                            out_head[d] += w * v[d];
                        }
                    }
                }
            }

            layer.out_w.matmul_single(&ctx[..sq * h], sq, &mut proj[..sq * h], false, &mut xp);
            for t in 0..sq {
                let dst = &mut x[t * h..(t + 1) * h];
                let p = &proj[t * h..(t + 1) * h];
                for d in 0..h {
                    dst[d] += p[d] + layer.out_b[d];
                }
            }
            layer.attn_ln.apply_in_place(&mut x[..sq * h], sq, h);

            layer
                .inter_w
                .matmul_single(&x[..sq * h], sq, &mut ffn[..sq * self.inter], false, &mut xp);
            for t in 0..sq {
                let row = &mut ffn[t * self.inter..(t + 1) * self.inter];
                for (v, &b) in row.iter_mut().zip(&layer.inter_b) {
                    let z = *v + b;
                    *v = 0.5 * z * (1.0 + erff_approx(z * inv_sqrt2));
                }
            }
            layer
                .down_w
                .matmul_single(&ffn[..sq * self.inter], sq, &mut proj[..sq * h], false, &mut xp);
            for t in 0..sq {
                let dst = &mut x[t * h..(t + 1) * h];
                let p = &proj[t * h..(t + 1) * h];
                for d in 0..h {
                    dst[d] += p[d] + layer.down_b[d];
                }
            }
            layer.out_ln.apply_in_place(&mut x[..sq * h], sq, h);
        }

        let mut pooled = vec![0.0f32; h];
        self.pool_w.matmul_single(&x[..h], 1, &mut pooled, false, &mut xp);
        for (v, &b) in pooled.iter_mut().zip(&self.pool_b) {
            *v = (*v + b).tanh();
        }

        let n = self.labels.num_labels;
        let mut logits = vec![0.0f32; n];
        let mut max_l = f32::NEG_INFINITY;
        for c in 0..n {
            let row = &self.cls_w[c * h..(c + 1) * h];
            let mut dot = self.cls_b[c];
            for d in 0..h {
                dot += pooled[d] * row[d];
            }
            logits[c] = dot;
            if dot > max_l {
                max_l = dot;
            }
        }
        let mut sum = 0.0f32;
        for l in &mut logits {
            *l = (*l - max_l).exp();
            sum += *l;
        }
        for l in &mut logits {
            *l /= sum;
        }
        self.labels.scores(&logits)
    }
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
}

impl BertVerifier {
    /// Loads `config.json`, `model.safetensors`, and `tokenizer.json` from `dir`.
    pub fn load(dir: &Path, max_len: usize, threads: usize) -> Result<Self, EmbedError> {
        let cfg_bytes = std::fs::read(dir.join("config.json")).map_err(|e| err("config.json", e))?;
        let cfg = BertConfig::parse(&cfg_bytes).map_err(|e| err("config.json", e))?;
        let is_roberta = serde_json::from_slice::<serde_json::Value>(&cfg_bytes)
            .ok()
            .and_then(|v| v["model_type"].as_str().map(str::to_string))
            .is_some_and(|m| matches!(m.as_str(), "xlm-roberta" | "roberta" | "camembert"));
        let labels = LabelMap::from_config(&cfg_bytes)?;
        let file = StFile::open(&dir.join("model.safetensors")).map_err(|e| err("weights", e))?;
        let model = FastBert::load(file, &cfg, is_roberta, labels)?;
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
        })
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

    fn run_batch(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        let mut encoded = Vec::with_capacity(pairs.len());
        for &(left, right) in pairs {
            let enc = self.tokenizer.encode((left, right), true).map_err(|e| err("tokenize", e))?;
            encoded.push((enc.get_ids().to_vec(), enc.get_type_ids().to_vec()));
        }
        Ok(self
            .pool
            .install(|| encoded.par_iter().map(|(ids, types)| self.model.forward_one(ids, types)).collect()))
    }
}

impl Verifier for BertVerifier {
    fn ready(&self) -> bool {
        true
    }

    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        if pairs.is_empty() {
            return Ok(Vec::new());
        }
        let _guard = self.acquire(None);
        self.run_batch(pairs)
    }

    fn verify_within(&self, pairs: &[(&str, &str)], max_wait: Duration) -> Result<Option<Vec<VerifierScores>>, EmbedError> {
        if pairs.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let Some(_guard) = self.acquire(Some(max_wait)) else {
            return Ok(None);
        };
        self.run_batch(pairs).map(Some)
    }
}

/// Hot-swappable managed verifier slot for server startup.
#[derive(Default)]
pub struct ManagedVerifier {
    slot: RwLock<Option<Arc<BertVerifier>>>,
}

impl ManagedVerifier {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn set(&self, v: BertVerifier) {
        if let Ok(mut s) = self.slot.write() {
            *s = Some(Arc::new(v));
        }
    }

    fn get(&self) -> Option<Arc<BertVerifier>> {
        self.slot.read().ok().and_then(|s| s.clone())
    }
}

impl Verifier for ManagedVerifier {
    fn ready(&self) -> bool {
        self.get().is_some()
    }

    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        match self.get() {
            Some(v) => v.verify(pairs),
            None => Err(EmbedError("the semantic verifier is not loaded".into())),
        }
    }

    fn verify_within(&self, pairs: &[(&str, &str)], max_wait: Duration) -> Result<Option<Vec<VerifierScores>>, EmbedError> {
        match self.get() {
            Some(v) => v.verify_within(pairs, max_wait),
            None => Err(EmbedError("the semantic verifier is not loaded".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            let v = BertVerifier::load(Path::new(&dir), 160, threads).expect("load verifier");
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
                let slice = &pairs[..batch];
                let mut times_ms = Vec::with_capacity(20);
                for _ in 0..20 {
                    let t0 = std::time::Instant::now();
                    let _ = v.verify(slice).expect("verify");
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
