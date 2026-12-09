//! The cross-encoder of recall §3.7: a BERT sequence classifier on candle (CPU, f32) that scores
//! a (query, passage) pair jointly. Two pinned models (round 28, [`crate::RERANK_FAST`] and
//! [`crate::RERANK_BEST`]): ms-marco-TinyBERT-L2-v2 (2 layers of 128) within recall's 99 ms budget,
//! and ms-marco-MiniLM-L6-v2 (6 of 384) when a call allows about 400 ms. On LongMemEval-S,
//! reordering the top 20 took turn NDCG@10 from 0.736 to 0.786 and 0.825.
//!
//! Post-LN BERT: word, position and token-type embeddings, LayerNorm, then per layer
//! self-attention and a GELU (erf) MLP, each followed by a residual LayerNorm; the pooler
//! (`tanh(W · CLS)`) and a one-logit classifier. The pair is `[CLS] q [SEP] p [SEP]` with token
//! type 0 for the query part and 1 for the passage part, truncated longest-first at `max_len`.

use std::path::Path;
use std::sync::{Arc, RwLock};

use agent_memory_core::ports::{EmbedError, Reranker};
use candle_core::{DType, Device, IndexOp, Module, Result, Tensor};
use candle_nn::{ops::softmax_last_dim, LayerNorm, Linear, VarBuilder};
use tokenizers::{Tokenizer, TruncationParams, TruncationStrategy};

use crate::manifest::{self, Manifest};
use crate::stfile::StFile;

/// The fields of `config.json` the port reads.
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
    pub fn parse(json: &[u8]) -> Result<BertConfig> {
        let v: serde_json::Value = serde_json::from_slice(json).map_err(candle_core::Error::wrap)?;
        let u = |k: &str| -> Result<usize> {
            v[k].as_u64()
                .map(|x| x as usize)
                .ok_or_else(|| candle_core::Error::Msg(format!("config.json: {k}")))
        };
        if v["hidden_act"].as_str() != Some("gelu") {
            candle_core::bail!("only gelu BERT models are supported");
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

fn linear(vb: &VarBuilder, i: usize, o: usize, p: &str) -> Result<Linear> {
    Ok(Linear::new(
        vb.get((o, i), &format!("{p}.weight"))?,
        Some(vb.get(o, &format!("{p}.bias"))?),
    ))
}

fn norm(vb: &VarBuilder, n: usize, eps: f64, p: &str) -> Result<LayerNorm> {
    Ok(LayerNorm::new(
        vb.get(n, &format!("{p}.weight"))?,
        vb.get(n, &format!("{p}.bias"))?,
        eps,
    ))
}

struct Layer {
    qkv: Linear,
    out: Linear,
    attn_norm: LayerNorm,
    inter: Linear,
    down: Linear,
    out_norm: LayerNorm,
}

/// The encoder and its classification head.
pub struct CrossEncoder {
    word: Tensor,
    pos: Tensor,
    types: Tensor,
    emb_norm: LayerNorm,
    layers: Vec<Layer>,
    pooler: Linear,
    classifier: Linear,
    heads: usize,
    head_dim: usize,
}

impl CrossEncoder {
    /// Reads every tensor (f32) of a `BertForSequenceClassification` checkpoint with one logit.
    pub fn load(file: &StFile, cfg: &BertConfig) -> Result<Self> {
        let mut ts = std::collections::HashMap::new();
        for name in file.names().filter(|n| !n.ends_with("position_ids")) {
            ts.insert(name.clone(), file.tensor(name)?.to_dtype(DType::F32)?);
        }
        let vb = VarBuilder::from_tensors(ts, DType::F32, &Device::Cpu);
        let (h, eps) = (cfg.hidden_size, cfg.layer_norm_eps);
        let e = vb.pp("bert.embeddings");
        let mut layers = Vec::with_capacity(cfg.num_hidden_layers);
        for i in 0..cfg.num_hidden_layers {
            let l = vb.pp(format!("bert.encoder.layer.{i}"));
            let a = l.pp("attention.self");
            // One (3h, h) projection instead of three.
            let w = Tensor::cat(
                &[
                    a.get((h, h), "query.weight")?,
                    a.get((h, h), "key.weight")?,
                    a.get((h, h), "value.weight")?,
                ],
                0,
            )?;
            let b = Tensor::cat(&[a.get(h, "query.bias")?, a.get(h, "key.bias")?, a.get(h, "value.bias")?], 0)?;
            layers.push(Layer {
                qkv: Linear::new(w, Some(b)),
                out: linear(&l, h, h, "attention.output.dense")?,
                attn_norm: norm(&l, h, eps, "attention.output.LayerNorm")?,
                inter: linear(&l, h, cfg.intermediate_size, "intermediate.dense")?,
                down: linear(&l, cfg.intermediate_size, h, "output.dense")?,
                out_norm: norm(&l, h, eps, "output.LayerNorm")?,
            });
        }
        Ok(Self {
            word: e.get_unchecked("word_embeddings.weight")?,
            pos: e.get((cfg.max_position_embeddings, h), "position_embeddings.weight")?,
            types: e.get_unchecked("token_type_embeddings.weight")?,
            emb_norm: norm(&e, h, eps, "LayerNorm")?,
            layers,
            pooler: linear(&vb, h, h, "bert.pooler.dense")?,
            classifier: linear(&vb, h, 1, "classifier")?,
            heads: cfg.num_attention_heads,
            head_dim: h / cfg.num_attention_heads,
        })
    }

    /// `ids`, `types`: (batch, seq) u32; `mask`: (batch, seq) with 1 for tokens, or `None` when
    /// nothing is padded. Returns one logit per row.
    pub fn forward(&self, ids: &Tensor, types: &Tensor, mask: Option<&Tensor>) -> Result<Vec<f32>> {
        let (b, s) = ids.dims2()?;
        let h = self.heads * self.head_dim;
        let x = self.word.embedding(&ids.flatten_all()?)?.reshape((b, s, h))?;
        let t = self.types.embedding(&types.flatten_all()?)?.reshape((b, s, h))?;
        let p = self.pos.narrow(0, 0, s)?;
        let mut x = (x + t)?.broadcast_add(&p)?.apply(&self.emb_norm)?;
        let m = match mask {
            Some(m) => Some((m.to_dtype(DType::F32)?.affine(-1.0, 1.0)? * -1.0e9)?.reshape((b, 1, 1, s))?),
            None => None,
        };
        let n = self.layers.len();
        for (i, l) in self.layers.iter().enumerate() {
            x = self.layer(l, &x, m.as_ref(), i + 1 == n)?;
        }
        let cls = x.i((.., 0, ..))?;
        let pooled = self.pooler.forward(&cls)?.tanh()?;
        self.classifier.forward(&pooled)?.flatten_all()?.to_vec1::<f32>()
    }

    /// One post-LN layer; the last computes the CLS position only (the head reads nothing else).
    fn layer(&self, l: &Layer, x: &Tensor, mask: Option<&Tensor>, cls_only: bool) -> Result<Tensor> {
        let (b, s, h) = x.dims3()?;
        let qkv = l
            .qkv
            .forward(x)?
            .reshape((b, s, 3, self.heads, self.head_dim))?
            .permute((2, 0, 3, 1, 4))?;
        let q = (qkv.get(0)? * (self.head_dim as f64).powf(-0.5))?;
        let k = qkv.get(1)?.contiguous()?;
        let v = qkv.get(2)?.contiguous()?;
        let (q, sq) = if cls_only {
            (q.narrow(2, 0, 1)?.contiguous()?, 1)
        } else {
            (q.contiguous()?, s)
        };
        let mut att = q.matmul(&k.t()?)?;
        if let Some(m) = mask {
            att = att.broadcast_add(m)?;
        }
        let y = softmax_last_dim(&att)?.matmul(&v)?.transpose(1, 2)?.reshape((b, sq, h))?;
        let x = if cls_only { x.narrow(1, 0, 1)? } else { x.clone() };
        let x = (l.out.forward(&y)? + x)?.apply(&l.attn_norm)?;
        let f = l.down.forward(&l.inter.forward(&x)?.gelu_erf()?)?;
        (f + x)?.apply(&l.out_norm)
    }
}

/// A loaded cross-encoder with its tokenizer and thread pool: the engine's [`Reranker`].
pub struct BertReranker {
    model: CrossEncoder,
    tokenizer: Tokenizer,
    pad_id: u32,
    max_batch: usize,
    pool: rayon::ThreadPool,
}

fn e(what: &str, err: impl std::fmt::Display) -> EmbedError {
    EmbedError(format!("{what}: {err}"))
}

impl BertReranker {
    /// Loads `config.json`, `model.safetensors` and `tokenizer.json` from `dir`; pairs are cut at
    /// `max_len` tokens and scored on `threads` threads.
    pub fn load(dir: &Path, max_len: usize, threads: usize) -> std::result::Result<BertReranker, EmbedError> {
        let cfg = BertConfig::parse(&std::fs::read(dir.join("config.json")).map_err(|x| e("config.json", x))?)
            .map_err(|x| e("config.json", x))?;
        let file = StFile::open(&dir.join("model.safetensors")).map_err(|x| e("weights", x))?;
        let model = CrossEncoder::load(&file, &cfg).map_err(|x| e("model", x))?;
        let mut tokenizer = Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|x| e("tokenizer.json", x))?;
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: max_len.clamp(16, cfg.max_position_embeddings),
                strategy: TruncationStrategy::LongestFirst,
                ..Default::default()
            }))
            .map_err(|x| e("tokenizer truncation", x))?;
        tokenizer.with_padding(None);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads.max(1))
            .thread_name(|i| format!("am-rerank-{i}"))
            .build()
            .map_err(|x| e("thread pool", x))?;
        Ok(BertReranker {
            model,
            tokenizer,
            pad_id: cfg.pad_token_id,
            max_batch: 32,
            pool,
        })
    }

    /// Verifies `dir` against the manifest (sizes and blake3), then loads it.
    pub fn load_pinned(m: &Manifest, dir: &Path, threads: usize) -> std::result::Result<BertReranker, EmbedError> {
        manifest::verify(m, dir).map_err(|x| e("model verification", x))?;
        Self::load(dir, m.max_tokens as usize, threads)
    }

    fn score_pairs(&self, query: &str, passages: &[&str]) -> std::result::Result<Vec<f32>, EmbedError> {
        let mut enc = Vec::with_capacity(passages.len());
        for p in passages {
            let x = self.tokenizer.encode((query, *p), true).map_err(|x| e("tokenize", x))?;
            enc.push((x.get_ids().to_vec(), x.get_type_ids().to_vec()));
        }
        // Similar lengths share a batch, so little is padded.
        let mut order: Vec<usize> = (0..enc.len()).collect();
        order.sort_by_key(|&i| enc[i].0.len());
        let mut out = vec![0f32; enc.len()];
        for chunk in order.chunks(self.max_batch) {
            let s = chunk.iter().map(|&i| enc[i].0.len()).max().unwrap_or(0);
            let padded = chunk.iter().any(|&i| enc[i].0.len() != s);
            let (mut ids, mut types, mut mask) = (Vec::new(), Vec::new(), Vec::new());
            for &i in chunk {
                let (a, t) = &enc[i];
                ids.extend_from_slice(a);
                ids.extend(std::iter::repeat_n(self.pad_id, s - a.len()));
                types.extend_from_slice(t);
                types.extend(std::iter::repeat_n(0u32, s - t.len()));
                mask.extend(std::iter::repeat_n(1u8, a.len()));
                mask.extend(std::iter::repeat_n(0u8, s - a.len()));
            }
            let dev = Device::Cpu;
            let shape = (chunk.len(), s);
            let r = (|| -> Result<Vec<f32>> {
                let ids = Tensor::from_vec(ids, shape, &dev)?;
                let types = Tensor::from_vec(types, shape, &dev)?;
                let mask = if padded { Some(Tensor::from_vec(mask, shape, &dev)?) } else { None };
                self.model.forward(&ids, &types, mask.as_ref())
            })()
            .map_err(|x| e("forward", x))?;
            for (&i, v) in chunk.iter().zip(r) {
                out[i] = v;
            }
        }
        Ok(out)
    }
}

impl Reranker for BertReranker {
    fn ready(&self) -> bool {
        true
    }

    fn score(&self, query: &str, passages: &[&str]) -> std::result::Result<Vec<f32>, EmbedError> {
        self.pool.install(|| self.score_pairs(query, passages))
    }
}

/// A cross-encoder slot the server fills in the background (download, verify, load): not
/// [`Reranker::ready`] until then, so recall reports `rerank_unavailable` or uses the other model.
#[derive(Default)]
pub struct ManagedReranker {
    slot: RwLock<Option<Arc<BertReranker>>>,
}

impl ManagedReranker {
    pub fn new() -> Arc<ManagedReranker> {
        Arc::new(ManagedReranker::default())
    }

    pub fn set(&self, r: BertReranker) {
        if let Ok(mut s) = self.slot.write() {
            *s = Some(Arc::new(r));
        }
    }

    fn get(&self) -> Option<Arc<BertReranker>> {
        self.slot.read().ok().and_then(|s| s.clone())
    }
}

impl Reranker for ManagedReranker {
    fn ready(&self) -> bool {
        self.get().is_some()
    }

    fn score(&self, query: &str, passages: &[&str]) -> std::result::Result<Vec<f32>, EmbedError> {
        match self.get() {
            Some(r) => r.score(query, passages),
            None => Err(EmbedError("the cross-encoder is not loaded".into())),
        }
    }
}
