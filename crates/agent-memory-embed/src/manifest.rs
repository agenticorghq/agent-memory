//! The model manifest (server and CLI §9.3): the pinned revision, every file the embedder loads
//! with its size and blake3, the model's constants (dimensions, pooling, prefixes, token limit,
//! special tokens) and the code centre of its embedding space (storage §10.3). Every byte loaded
//! is verified against it; no download in E1a (the model directory is given by configuration or
//! `AGENT_MEMORY_MODEL_DIR`).

use std::io::Read;
use std::path::Path;

/// One pinned file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFile {
    pub name: &'static str,
    pub size: u64,
    /// blake3, lower-case hex.
    pub blake3: &'static str,
}

/// A model and its pinned files.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Manifest {
    pub model: &'static str,
    pub repo: &'static str,
    pub revision: &'static str,
    pub files: &'static [ModelFile],
    pub dims: u32,
    pub pooling: &'static str,
    pub query_prefix: &'static str,
    pub doc_prefix: &'static str,
    pub max_tokens: u32,
    pub cls_id: u32,
    pub sep_id: u32,
    pub pad_id: u32,
    /// The space's code centre (f32 little-endian, `dims` values) and its blake3.
    pub centre: &'static [u8],
    pub centre_blake3: &'static str,
}

/// The weights file (its hash names the embedding space).
pub const WEIGHTS: &str = "model.safetensors";
/// The quantized weights file for GGUF models (e.g. local Curator SLM).
pub const GGUF_WEIGHTS: &str = "model.gguf";

/// The default model (S-2): granite-embedding-97m-multilingual-r2 at revision 835ad140….
///
/// The centre is the mean of the 100,000 Simple English Wikipedia sentences of spike S-6
/// (`data/wiki/c100k.f32`, embedded at this revision), whose norm is 0.834 as S-6 measured
/// (storage §10.3: "computed once per model revision from a pinned reference corpus").
pub const GRANITE_R2: Manifest = Manifest {
    model: "granite-embedding-97m-multilingual-r2",
    repo: "ibm-granite/granite-embedding-97m-multilingual-r2",
    revision: "835ad14087e140460703cf0fae09f97d469d65c2",
    files: &[
        ModelFile {
            name: "config.json",
            size: 1_216,
            blake3: "993a09678dc9dfaf163d472927e05fa042fdc0e36cc55b857e1bcf7f06fac099",
        },
        ModelFile {
            name: WEIGHTS,
            size: 194_889_568,
            blake3: "c359dc278c8629c64f62073c112a7ac6eb2d2af01f45bddc683b5ff1470743ee",
        },
        ModelFile {
            name: "tokenizer.json",
            size: 25_301_672,
            blake3: "a4c80932105ba8e1f1d02320f297d45e18ee5aa1f9cb97f384687c5c55e27949",
        },
    ],
    dims: 384,
    pooling: "cls",
    query_prefix: "",
    doc_prefix: "",
    max_tokens: 512,
    cls_id: 179_934,
    sep_id: 179_938,
    pad_id: 179_935,
    centre: include_bytes!("../model/granite-r2.center.f32"),
    centre_blake3: "f7c1a2dffe638ae63cf9abefa7f8dfec7387b57ee1de583d62f8e22a248eb33f",
};

/// blake3 of no bytes: the cross-encoders have no code centre.
const EMPTY_BLAKE3: &str = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";

/// The fast cross-encoder of recall §3.7 (round 28): ms-marco-TinyBERT-L2-v2, Apache-2.0, 2 layers
/// of 128. On LongMemEval-S, reordering the top 20 took turn NDCG@10 from 0.736 to 0.786 for about
/// 20 to 30 ms of CPU.
pub const RERANK_FAST: Manifest = Manifest {
    model: "ms-marco-TinyBERT-L2-v2",
    repo: "cross-encoder/ms-marco-TinyBERT-L2-v2",
    revision: "81d1926f67cb8eee2c2be17ca9f793c7c3bd20cc",
    files: &[
        ModelFile {
            name: "config.json",
            size: 787,
            blake3: "59abdfa33a0d45232ea5d22498b9ef4798423df03374083980ffa55ef31ed87a",
        },
        ModelFile {
            name: WEIGHTS,
            size: 17_552_980,
            blake3: "50860a9a6651c93dbf80a1ddd76b089282e2c21de3d1ad2cec8e42f17dadd4b7",
        },
        ModelFile {
            name: "tokenizer.json",
            size: 711_396,
            blake3: "6e933bf59db40b8b2a0de480fe5006662770757e1e1671eb7e48ff6a5f00b0b4",
        },
    ],
    dims: 1,
    pooling: "logit",
    query_prefix: "",
    doc_prefix: "",
    max_tokens: 256,
    cls_id: 101,
    sep_id: 102,
    pad_id: 0,
    centre: &[],
    centre_blake3: EMPTY_BLAKE3,
};

/// The best cross-encoder of recall §3.7 (round 28): ms-marco-MiniLM-L6-v2, Apache-2.0, 6 layers
/// of 384. Turn NDCG@10 0.736 to 0.825 through the engine, for about 250 ms of CPU.
pub const RERANK_BEST: Manifest = Manifest {
    model: "ms-marco-MiniLM-L6-v2",
    repo: "cross-encoder/ms-marco-MiniLM-L6-v2",
    revision: "233902d25c440f23af6f7d6e94d2946bac0bee0a",
    files: &[
        ModelFile {
            name: "config.json",
            size: 794,
            blake3: "ee19a087f289e669bdff26489f2906364763fc3d4968558793191c0105371b92",
        },
        ModelFile {
            name: WEIGHTS,
            size: 90_870_598,
            blake3: "b920ca7ccc042c2ec25f1a86dede1783ddb6f2e8147d672889b898c016c7b8ce",
        },
        ModelFile {
            name: "tokenizer.json",
            size: 711_396,
            blake3: "6e933bf59db40b8b2a0de480fe5006662770757e1e1671eb7e48ff6a5f00b0b4",
        },
    ],
    dims: 1,
    pooling: "logit",
    query_prefix: "",
    doc_prefix: "",
    max_tokens: 256,
    cls_id: 101,
    sep_id: 102,
    pad_id: 0,
    centre: &[],
    centre_blake3: EMPTY_BLAKE3,
};

/// Tells which memories answer a question, in English. Trained from Microsoft's MiniLMv2 on data that allow commercial
/// use and ask for no share-alike (`docs/plans/v2.2-open-checkers.md`). 6 layers with 8 of 12 attention heads and a third
/// of the feed-forward neurons.
pub const VERIFIER_V5: Manifest = Manifest {
    model: "verifier-v5",
    repo: "agenticorghq/agent-memory-verifier-v5",
    revision: "v2.2",
    files: &[
        ModelFile {
            name: "config.json",
            size: 1_167,
            blake3: "1a0d728cc00a0c0d03fcfe939a5be169a16623f0fc3ff1a706bcd64ecb61f819",
        },
        ModelFile {
            name: WEIGHTS,
            size: 67_245_772,
            blake3: "566ca12f25234161955e8be0a73ad04ccb7214e01e2c819154263faa9a1b91da",
        },
        ModelFile {
            name: "tokenizer.json",
            size: 466_081,
            blake3: "9fdb27c8a17d86ed639265aaca37d031ae8605169cd245d10f6e7e3e9d0b4ea1",
        },
    ],
    dims: 5,
    pooling: "logits",
    query_prefix: "",
    doc_prefix: "",
    max_tokens: 160,
    cls_id: 101,
    sep_id: 102,
    pad_id: 0,
    centre: &[],
    centre_blake3: EMPTY_BLAKE3,
};

/// [`VERIFIER_V5`] for many languages, trained most in English, Spanish and Portuguese, also for a question in another
/// language than the memory. Its base is Microsoft's mMiniLMv2, with 250,000 word vectors that are read from the disk.
pub const VERIFIER_V5_MULTILINGUAL: Manifest = Manifest {
    model: "verifier-v5-multilingual",
    repo: "agenticorghq/agent-memory-verifier-v5-multilingual",
    files: &[
        ModelFile {
            name: "config.json",
            size: 1_216,
            blake3: "3c96c9150e381e22c05486dee1eb02197521a89772fd9af032a858454a46ca6a",
        },
        ModelFile {
            name: WEIGHTS,
            size: 212_367_284,
            blake3: "095b43d00c190c5a1b3139b22f30129e4945f49ae020416043cfe149fb123fc1",
        },
        ModelFile {
            name: "tokenizer.json",
            size: 17_098_273,
            blake3: "d119c3ebedf4da7ad37c9d46458786e6a89a7047ff8fda06afed12bec192c3d4",
        },
    ],
    cls_id: 0,
    sep_id: 2,
    pad_id: 1,
    ..VERIFIER_V5
};

/// v2 System-2 Q8_0 quantized local GGUF Memory Curator (Qwen2.5-0.5B, full 152k multilingual
/// vocab, 500.8 MiB, 54.8 tok/s CPU, 100% JSON syntax & prompt-injection refusal).
pub const CURATOR_0_5B_V2_Q8: Manifest = Manifest {
    model: "curator-0.5b-v2-q8",
    repo: "agenticorghq/agent-memory-curator-0.5b-v2-q8",
    revision: "v2.1",
    files: &[
        ModelFile {
            name: GGUF_WEIGHTS,
            size: 525_142_080,
            blake3: "f0b226f27e7aaa5dc406c245ade2842f85e23a39e2a66255950ee7baf9176c43",
        },
        ModelFile {
            name: "tokenizer.json",
            size: 11_421_892,
            blake3: "4626cfb950f52b57e5bd38f1f922112a41e99b2169c669f2323d22a581458de7",
        },
    ],
    dims: 896,
    pooling: "gguf",
    query_prefix: "",
    doc_prefix: "",
    max_tokens: 4096,
    cls_id: 0,
    sep_id: 0,
    pad_id: 0,
    centre: &[],
    centre_blake3: EMPTY_BLAKE3,
};

/// v3 System-2 Q8_0 quantized local GGUF Memory Curator (Qwen2.5-0.5B, full 152k multilingual
/// vocab, 500.8 MiB; multi-turn `[user]/[assistant]` transcripts, EN/ES/PT multilingual, 100% JSON
/// syntax & schema validity, 96.7% pure-Rust CPU 7-class Macro-F1, 98.1% exact target-ref).
pub const CURATOR_0_5B_V3_Q8: Manifest = Manifest {
    model: "curator-0.5b-v3-q8",
    repo: "agenticorghq/agent-memory-curator-0.5b-v3-q8",
    revision: "v2.1",
    files: &[
        ModelFile {
            name: GGUF_WEIGHTS,
            size: 525_142_080,
            blake3: "cb243c4d0226c69216fdf71c65590b25e0df5ad01b01325b1b3db88c29d193b4",
        },
        ModelFile {
            name: "tokenizer.json",
            size: 11_421_892,
            blake3: "4626cfb950f52b57e5bd38f1f922112a41e99b2169c669f2323d22a581458de7",
        },
    ],
    dims: 896,
    pooling: "gguf",
    query_prefix: "",
    doc_prefix: "",
    max_tokens: 4096,
    cls_id: 0,
    sep_id: 0,
    pad_id: 0,
    centre: &[],
    centre_blake3: EMPTY_BLAKE3,
};

impl Manifest {
    pub fn file(&self, name: &str) -> Option<&ModelFile> {
        self.files.iter().find(|f| f.name == name)
    }

    /// The code centre as f32 values.
    pub fn centre(&self) -> Vec<f32> {
        self.centre
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect()
    }
}

/// Why a model directory does not match its manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyError {
    Missing(&'static str),
    Size { file: &'static str, expected: u64, found: u64 },
    Hash { file: &'static str },
    Io { file: &'static str, kind: String },
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VerifyError::Missing(n) => write!(f, "model file {n} is missing"),
            VerifyError::Size { file, expected, found } => write!(f, "model file {file}: {found} bytes, expected {expected}"),
            VerifyError::Hash { file } => write!(f, "model file {file}: blake3 does not match the manifest"),
            VerifyError::Io { file, kind } => write!(f, "model file {file}: {kind}"),
        }
    }
}

/// blake3 of a file, streamed.
pub fn blake3_file(path: &Path) -> std::io::Result<String> {
    let mut h = blake3::Hasher::new();
    let mut f = std::fs::File::open(path)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().to_hex().to_string())
}

/// Checks every file of the manifest in `dir`: present, the pinned size, the pinned blake3.
pub fn verify(m: &Manifest, dir: &Path) -> Result<(), VerifyError> {
    if blake3::hash(m.centre).to_hex().as_str() != m.centre_blake3 {
        return Err(VerifyError::Hash { file: "code centre" });
    }
    for f in m.files {
        let p = dir.join(f.name);
        let meta = std::fs::metadata(&p).map_err(|_| VerifyError::Missing(f.name))?;
        if meta.len() != f.size {
            return Err(VerifyError::Size {
                file: f.name,
                expected: f.size,
                found: meta.len(),
            });
        }
        let h = blake3_file(&p).map_err(|e| VerifyError::Io {
            file: f.name,
            kind: e.kind().to_string(),
        })?;
        if h != f.blake3 {
            return Err(VerifyError::Hash { file: f.name });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centre_is_pinned() {
        let c = GRANITE_R2.centre();
        assert_eq!(c.len(), GRANITE_R2.dims as usize);
        let norm = c.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
        assert!((norm - 0.8336).abs() < 1e-3, "{norm}");
        assert!(verify(&GRANITE_R2, Path::new("/nonexistent")).is_err_and(|e| e == VerifyError::Missing("config.json")));
        for m in [RERANK_FAST, RERANK_BEST] {
            assert!(verify(&m, Path::new("/nonexistent")).is_err_and(|e| e == VerifyError::Missing("config.json")));
        }
    }
}
