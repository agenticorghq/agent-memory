//! The second verifier: twice as deep as the first one, it reads the few memories that Recall is about to
//! answer with once more ([`agent_memory_core::ports::Verifier::deeper`]).
//!
//! It is the encoder of the embedder, trained to say whether a memory answers a question. The word vectors did
//! not change in that training, so they and the tokenizer are the embedder's own, and the model directory only
//! holds the layers and the classifier.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use agent_memory_core::ports::{EmbedError, Verifier, VerifierScores};
use tokenizers::Tokenizer;

use crate::crew::Crew;
use crate::gate::Gate;
use crate::granite::{Config, Granite};
use crate::manifest::{GRANITE_R2, WEIGHTS};
use crate::quant::WeightQuant;
use crate::stfile::StFile;
use crate::verifier::LabelMap;
use crate::word_emb::err;

/// Tokens of a question and a memory together, as in training.
const MAX_TOKENS: usize = 160;

/// Environment variable naming the directory of the second verifier.
pub const DEEP_VERIFIER_DIR_ENV: &str = "AGENT_MEMORY_DEEP_VERIFIER_DIR";

pub struct DeepVerifier {
    model: Arc<Granite>,
    tokenizer: Arc<Tokenizer>,
    labels: LabelMap,
    /// `[hidden, hidden]`, applied to the first token of the pair, before a SiLU and `norm`.
    dense: Vec<f32>,
    norm: Vec<f32>,
    /// `[labels, hidden]`.
    classifier: Vec<f32>,
    bias: Vec<f32>,
    crew: Crew,
    gate: Gate,
}

impl DeepVerifier {
    /// Checks that `dir` holds the files and a configuration that [`DeepVerifier::load`] can read.
    pub fn check_dir(dir: &Path) -> Result<(), EmbedError> {
        let json = std::fs::read(dir.join("config.json")).map_err(|e| err("config.json", e))?;
        Config::parse(&json).map_err(|e| err("config.json", e))?;
        LabelMap::from_config(&json)?;
        std::fs::File::open(dir.join(WEIGHTS)).map_err(|e| err(WEIGHTS, e))?;
        Ok(())
    }

    /// `dir` holds `config.json` and the layers, `embedder` the word vectors and the tokenizer.
    pub fn load(dir: &Path, embedder: &Path, threads: usize, quant: WeightQuant) -> Result<Self, EmbedError> {
        let json = std::fs::read(dir.join("config.json")).map_err(|e| err("config.json", e))?;
        let config = Config::parse(&json).map_err(|e| err("config.json", e))?;
        let labels = LabelMap::from_config(&json)?;
        let open = |dir: &Path, what| StFile::open(&dir.join(WEIGHTS)).map_err(|e| err(what, e));
        let (file, words) = (open(dir, "weights")?, open(embedder, "weights of the embedder")?);
        let read = |name: &str, dims: &[usize]| match file.f32_vec(name) {
            Ok((found, values)) if found == dims => Ok(values),
            Ok((found, _)) => Err(err(name, format!("expected {dims:?}, got {found:?}"))),
            Err(e) => Err(err(name, e)),
        };
        let h = config.hidden_size;
        Ok(Self {
            dense: read("head.dense.weight", &[h, h])?,
            norm: read("head.norm.weight", &[h])?,
            classifier: read("classifier.weight", &[labels.num_labels, h])?,
            bias: read("classifier.bias", &[labels.num_labels])?,
            tokenizer: crate::shared_tokenizer(embedder, GRANITE_R2.max_tokens as usize)?,
            model: Arc::new(Granite::load(&file, Arc::new(words), &config, MAX_TOKENS, quant).map_err(|e| err("model", e))?),
            labels,
            crew: Crew::new(threads, "am-verify-deep").map_err(|e| err("threads", e))?,
            gate: Gate::default(),
        })
    }

    /// Both texts with their special tokens, the longer one cut until they fit.
    fn encode(&self, (question, memory): (&str, &str)) -> Result<Vec<u32>, EmbedError> {
        let ids = |text: &str| {
            Ok::<_, EmbedError>(
                self.tokenizer
                    .encode(text, true)
                    .map_err(|e| err("tokenize", e))?
                    .get_ids()
                    .to_vec(),
            )
        };
        let (mut a, mut b) = (ids(question)?, ids(memory)?);
        while a.len() + b.len() > self.model.max_len {
            let longer = if a.len() > b.len() { &mut a } else { &mut b };
            longer.remove(longer.len() - 2);
        }
        a.extend(b);
        Ok(a)
    }

    /// `None`: the model was busy for `max_wait`.
    fn score(&self, pairs: &[(&str, &str)], max_wait: Option<Duration>) -> Result<Option<Vec<VerifierScores>>, EmbedError> {
        let ids = pairs.iter().map(|&pair| self.encode(pair)).collect::<Result<Vec<_>, _>>()?;
        let ids: Vec<&[u32]> = ids.iter().map(Vec::as_slice).collect();
        let Some(_entered) = self.gate.enter(max_wait) else {
            return Ok(None);
        };
        let states = self.model.first_tokens(&ids, &self.crew).map_err(|e| err("forward", e))?;
        Ok(Some(states.iter().map(|state| self.labels.scores(&self.classify(state))).collect()))
    }

    /// The probability of each label.
    fn classify(&self, state: &[f32]) -> Vec<f32> {
        let dot = |row: &[f32], x: &[f32]| row.iter().zip(x).map(|(a, b)| a * b).sum::<f32>();
        let mut x: Vec<f32> = self.dense.chunks_exact(state.len()).map(|row| dot(row, state)).collect();
        for v in &mut x {
            *v /= 1.0 + (-*v).exp();
        }
        self.model.norm(&mut x, &self.norm);
        let logits: Vec<f32> = self
            .classifier
            .chunks_exact(x.len())
            .zip(&self.bias)
            .map(|(row, bias)| dot(row, &x) + bias)
            .collect();
        let top = logits.iter().copied().fold(f32::MIN, f32::max);
        let sum: f32 = logits.iter().map(|l| (l - top).exp()).sum();
        logits.iter().map(|l| (l - top).exp() / sum).collect()
    }
}

impl Verifier for DeepVerifier {
    fn ready(&self) -> bool {
        true
    }

    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        Ok(self.score(pairs, None)?.unwrap_or_default())
    }

    fn verify_within(&self, pairs: &[(&str, &str)], max_wait: Duration) -> Result<Option<Vec<VerifierScores>>, EmbedError> {
        self.score(pairs, Some(max_wait))
    }
}
