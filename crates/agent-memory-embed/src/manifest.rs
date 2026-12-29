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
/// The centre is the mean of 20,000 English Wikinews sentences (CC BY 2.5, dump 2026-12-01,
/// strided across 9,624 articles, embedded at this revision), whose norm is 0.8464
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
    centre_blake3: "19d08f1503d89d63468fa08483ccc00bd2ead06d37002e9404455d9eeef5362a",
};

/// blake3 of no bytes: only an embedder has a code centre.
const EMPTY_BLAKE3: &str = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";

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
            blake3: "3788ef42e2aa244c235e9a170408719a684e11d6095bad761a6ec92072c866fb",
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
            blake3: "93a42541e120bbb6b7855de7ab6b3f5e345ed6da07054a42de2d6e2b50050acf",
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

/// Reads the memories that Recall is about to answer with once more ([`crate::deep`]), after one of the verifiers above.
/// Trained from the encoder of [`GRANITE_R2`], whose word vectors and tokenizer it uses, on the data of the others
/// (`docs/plans/v2.2-deep-verifier.md`).
pub const VERIFIER_DEEP_V1: Manifest = Manifest {
    model: "verifier-deep-v1",
    repo: "agenticorghq/agent-memory-verifier-deep-v1",
    files: &[
        ModelFile {
            name: "config.json",
            size: 1_497,
            blake3: "73a39aec52cea5301b800b9412f76bdcc8e19d53146dd1c8454417a90561b248",
        },
        ModelFile {
            name: WEIGHTS,
            size: 24_237_532,
            blake3: "70a0a1fc1fb10e983da80dcb92f12b4b10e276b30552cce59f13e447d016dce6",
        },
    ],
    cls_id: GRANITE_R2.cls_id,
    sep_id: GRANITE_R2.sep_id,
    pad_id: GRANITE_R2.pad_id,
    ..VERIFIER_V5
};

/// The deep verifier that goes on from [`VERIFIER_DEEP_V1`]: it declines fewer known preferences, and tells apart what is said about
/// different people, projects and servers.
pub const VERIFIER_DEEP_V2: Manifest = Manifest {
    model: "verifier-deep-v2",
    repo: "agenticorghq/agent-memory-verifier-deep-v2",
    files: &[
        ModelFile {
            name: "config.json",
            size: 1_497,
            blake3: "73a39aec52cea5301b800b9412f76bdcc8e19d53146dd1c8454417a90561b248",
        },
        ModelFile {
            name: WEIGHTS,
            size: 24_237_532,
            blake3: "a117faabbffe77b2ac1d412fdfa7c600a2446682d782047a78d1a68bc850ad46",
        },
    ],
    ..VERIFIER_DEEP_V1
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
        self.centre.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect()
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
        assert_eq!(blake3::hash(GRANITE_R2.centre).to_hex().as_str(), GRANITE_R2.centre_blake3);
        let norm = c.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
        assert!((norm - 0.8464).abs() < 1e-3, "{norm}");
        assert!(verify(&GRANITE_R2, Path::new("/nonexistent")).is_err_and(|e| e == VerifyError::Missing("config.json")));
    }
}
