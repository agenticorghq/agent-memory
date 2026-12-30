//! Fast pure-Rust CPU SIMD `BertForSequenceClassification` semantic verifier (`ports::Verifier`).
//!
//! The network is in [`bert`]: the matrix kernels of `granite::short` without tensor allocations on the hot path
//! (`<= 1e-6` numerical parity against PyTorch with exact weights).
//!
//! Automatically adapts via `config.json`'s `id2label` to:
//! - 5-class Laya-style System-1 Memory Decision Model (`absent`, `supports`, `contradicts`,
//!   `context_only`, `supersedes`)
//! - 4-class Memory Verifier (`absent`, `supports`, `contradicts`, `context_only`)
//! - 3-class standard NLI (`contradiction`, `entailment`, `neutral`)
//!
//! Works identically across both 22M `MiniLM-L6-H384` and 4.4M `BERT-Tiny L2-H128` checkpoints.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use agent_memory_core::ports::{EmbedError, Relation, Verifier, VerifierScores};
use tokenizers::{Encoding, TruncationParams, TruncationStrategy};

use crate::crew::Crew;
use crate::gate::Gate;
use crate::pieces::PairTokenizer;
use crate::quant::WeightQuant;
use crate::relation::{Addition, ReadOut};
use crate::stfile::StFile;
use crate::word_emb::err;
use crate::{hash_file, manifest::VERIFIER_V5_MULTILINGUAL, manifest::WEIGHTS};

mod bert;
use bert::{BertConfig, Encoded, FastBert, Layers};

/// Scores remembered at most (about 200 KiB).
const RECENT_PAIRS: usize = 4_096;

/// Environment variable naming the local semantic verifier model directory.
pub const VERIFIER_DIR_ENV: &str = "AGENT_MEMORY_VERIFIER_DIR";

#[derive(Clone, Copy)]
pub(crate) struct LabelMap {
    pub(crate) num_labels: usize,
    absent: Option<usize>,
    support: Option<usize>,
    contradict: Option<usize>,
    context_only: Option<usize>,
    supersedes: Option<usize>,
}

impl LabelMap {
    pub(crate) fn from_config(json: &[u8]) -> Result<Self, EmbedError> {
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

    pub(crate) fn scores(self, probs: &[f32]) -> VerifierScores {
        VerifierScores {
            absent: self.absent.and_then(|i| probs.get(i).copied()).unwrap_or(0.0),
            support: self.support.and_then(|i| probs.get(i).copied()).unwrap_or(0.0),
            contradict: self.contradict.and_then(|i| probs.get(i).copied()).unwrap_or(0.0),
            context_only: self.context_only.and_then(|i| probs.get(i).copied()).unwrap_or(0.0),
            supersedes: self.supersedes.and_then(|i| probs.get(i).copied()).unwrap_or(0.0),
        }
    }
}

/// Pure-Rust CPU SIMD cross-encoder implementing [`Verifier`].
pub struct BertVerifier {
    model: Arc<FastBert>,
    tokenizer: PairTokenizer,
    crew: Crew,
    /// Single-flight CPU gate: bounds concurrent neural batches so 2-vCPU servers never thrash.
    gate: Gate,
    /// Scores of recent pairs by a keyed hash of their texts, which are not kept. The same two
    /// memories are compared again and again by different questions, and a score never changes.
    recent: Mutex<HashMap<u64, VerifierScores>>,
    hasher: RandomState,
    /// The model was trained to tell what kind of request a query is (`query_intent` in `config.json`).
    reads_intent: bool,
    weights: PathBuf,
    cfg: BertConfig,
    quant: WeightQuant,
    /// `None` inside for weights that no addition was trained on. Made by the first call that needs it: that
    /// reads the weights once more, which a read waiting for the model should not wait for.
    comparison: OnceLock<Option<Comparison>>,
}

/// What compares two memories: the layers with an addition of their own, and how to read what they leave.
struct Comparison {
    /// Added to the vectors of what both memories have.
    shared: Arc<[f32]>,
    layers: Layers,
    read_out: ReadOut,
}

impl BertVerifier {
    /// Checks that `dir` holds a verifier this build can run, without reading the weights.
    pub fn check_dir(dir: &Path) -> Result<(), EmbedError> {
        let cfg = std::fs::read(dir.join("config.json")).map_err(|e| err("config.json", e))?;
        BertConfig::parse(&cfg).map_err(|e| err("config.json", e))?;
        LabelMap::from_config(&cfg)?;
        StFile::open(&dir.join("model.safetensors")).map_err(|e| err("model.safetensors", e))?;
        let tok = std::fs::File::open(dir.join("tokenizer.json")).map_err(|e| err("tokenizer.json", e))?;
        serde_json::from_reader::<_, serde::de::IgnoredAny>(std::io::BufReader::new(tok)).map_err(|e| err("tokenizer.json", e))?;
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
        let truncation = TruncationParams {
            max_length: max_len.clamp(32, pos_cap),
            strategy: TruncationStrategy::LongestFirst,
            ..Default::default()
        };
        let tokenizer = PairTokenizer::load(dir, truncation)?;
        let crew = Crew::new(threads, "am-verify").map_err(|e| err("threads", e))?;
        Ok(Self {
            model: Arc::new(model),
            tokenizer,
            crew,
            gate: Gate::default(),
            recent: Mutex::default(),
            hasher: RandomState::new(),
            reads_intent: json["query_intent"] == true,
            weights,
            cfg,
            quant,
            comparison: OnceLock::new(),
        })
    }

    fn comparison(&self) -> Option<Comparison> {
        let Some(mut addition) = Addition::of(&hash_file(&self.weights).ok()?) else {
            eprintln!(
                "agent-memoryd: the verifier in {} cannot relate memories, so none are compared by meaning in the background ({} can)",
                self.weights.parent().unwrap_or(&self.weights).display(),
                VERIFIER_V5_MULTILINGUAL.model
            );
            return None;
        };
        let file = StFile::open(&self.weights).ok()?;
        let shared = addition.shared(self.cfg.hidden_size).ok()?.into();
        let layers = self.model.layers_with(&file, &self.cfg, self.quant, &mut addition).ok()?;
        let read_out = addition.read_out(self.cfg.hidden_size).ok()?;
        Some(Comparison { shared, layers, read_out })
    }

    fn tokens(&self, pair: (&str, &str)) -> Result<Encoding, EmbedError> {
        self.tokenizer.encode(pair)
    }

    fn encode(&self, pair: (&str, &str)) -> Result<Encoded, EmbedError> {
        self.tokens(pair).map(|t| encoded(&t))
    }

    /// Scores `pairs`, running the model only for those it has not scored lately. `None`: the model
    /// was busy for `max_wait`.
    fn score(&self, pairs: &[(&str, &str)], max_wait: Option<Duration>) -> Result<Option<Vec<VerifierScores>>, EmbedError> {
        let keys: Vec<u64> = pairs.iter().map(|pair| self.hasher.hash_one(pair)).collect();
        let mut scores: Vec<Option<VerifierScores>> = {
            let recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
            keys.iter().map(|key| recent.get(key).copied()).collect()
        };
        // A message often says what the memory made from it says, word for word: such a pair is read once.
        let mut first = HashMap::new();
        let missing: Vec<usize> = (0..pairs.len())
            .filter(|&i| scores[i].is_none() && *first.entry(keys[i]).or_insert(i) == i)
            .collect();
        if !missing.is_empty() {
            let Some(_guard) = self.gate.enter(max_wait) else {
                return Ok(None);
            };
            let encoded = missing.iter().map(|&i| self.encode(pairs[i])).collect::<Result<Vec<_>, _>>()?;
            let new = self.model.forward(&encoded, &self.crew);
            self.remember(missing.iter().map(|&i| keys[i]).zip(new.iter().copied()));
            for (i, score) in missing.into_iter().zip(new) {
                scores[i] = Some(score);
            }
            for i in 0..pairs.len() {
                scores[i] = scores[i].or_else(|| scores[first[&keys[i]]]);
            }
        }
        Ok(scores.into_iter().collect())
    }

    /// How the pairs are related. `None`: the model can't tell, or was busy for `max_wait`.
    fn compare(&self, pairs: &[(&str, &str)], max_wait: Option<Duration>) -> Result<Option<Vec<Relation>>, EmbedError> {
        let Some(comparison) = self.comparison.get_or_init(|| self.comparison()) else {
            return Ok(None);
        };
        let tokens = pairs.iter().map(|&pair| self.tokens(pair)).collect::<Result<Vec<_>, _>>()?;
        let (pairs_read, shared): (Vec<_>, Vec<_>) = tokens.iter().map(|t| (encoded(t), in_both(t))).unzip();
        let Some(guard) = self.gate.enter(max_wait) else {
            return Ok(None);
        };
        let states = self
            .model
            .states(&pairs_read, (comparison.shared.clone(), shared), &comparison.layers, &self.crew);
        drop(guard);
        Ok(Some(comparison.read_out.read(states)))
    }

    fn remember(&self, scores: impl ExactSizeIterator<Item = (u64, VerifierScores)>) {
        let mut recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
        if recent.len() + scores.len() > RECENT_PAIRS {
            recent.clear();
        }
        recent.extend(scores);
    }
}

fn encoded(tokens: &Encoding) -> Encoded {
    (tokens.get_ids().to_vec(), tokens.get_type_ids().to_vec())
}

/// Which tokens of a pair are in both texts.
fn in_both(tokens: &Encoding) -> Vec<bool> {
    let (ids, of) = (tokens.get_ids(), tokens.get_sequence_ids());
    let text = |n| ids.iter().zip(&of).filter(move |(_, of)| **of == Some(n)).map(|(id, _)| *id);
    let (a, b): (HashSet<u32>, HashSet<u32>) = (text(0).collect(), text(1).collect());
    ids.iter()
        .zip(&of)
        .map(|(id, of)| of.is_some() && a.contains(id) && b.contains(id))
        .collect()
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
        let Some(relations) = self.compare(pairs, None)? else {
            return Ok(None);
        };
        // A question that both memories answer compares them too, and then it need not wait.
        let related = pairs.iter().zip(&relations).filter(|(_, r)| r.related() > 0.5);
        let both: Vec<_> = related.flat_map(|(&(a, b), _)| [(a, b), (b, a)]).collect();
        self.verify(&both)?;
        Ok(Some(relations))
    }

    fn relate_within(&self, pairs: &[(&str, &str)], max_wait: Duration) -> Result<Option<Vec<Relation>>, EmbedError> {
        self.compare(pairs, Some(max_wait))
    }

    fn reads_intent(&self) -> bool {
        self.reads_intent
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
            let v = BertVerifier::load(Path::new(&dir), 160, threads, WeightQuant::VERIFIER.or_env()).expect("load verifier");
            let scores = v.verify(&pairs).expect("verify");
            // A pair gets the same scores alone and next to others, also when it is there twice.
            let forget = || v.recent.lock().unwrap().clear();
            forget();
            let twice: Vec<_> = pairs.iter().chain(&pairs).rev().copied().collect();
            for (pair, among) in twice.iter().zip(v.verify(&twice).expect("verify twice")) {
                forget();
                assert_eq!(v.verify(&[*pair]).expect("verify alone"), [among]);
            }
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
            for batch in [1usize, 2, 3, 4, 6] {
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

    #[test]
    #[ignore = "requires AGENT_MEMORY_VERIFIER_DIR on disk"]
    fn memories_related_in_the_background_are_not_scored_again() {
        let dir = std::env::var(VERIFIER_DIR_ENV).expect("set AGENT_MEMORY_VERIFIER_DIR");
        let load = || BertVerifier::load(Path::new(&dir), 160, 4, WeightQuant::VERIFIER).expect("load verifier");
        let (a, b) = (
            "The payroll-engine service listens on port 8080.",
            "Since the cutover, payroll-engine listens on port 9443.",
        );
        let (verifier, fresh) = (load(), load());
        verifier.relate(&[(b, a)]).expect("relate").expect("an addition for these weights");
        for pair in [(a, b), (b, a)] {
            let known = verifier.recent.lock().unwrap().get(&verifier.hasher.hash_one(pair)).copied();
            let (known, scored) = (known.expect("scores of a related pair"), fresh.verify(&[pair]).expect("verify")[0]);
            assert!((known.contradict - scored.contradict).abs() < 1e-3 && (known.support - scored.support).abs() < 1e-3);
        }
    }
}
