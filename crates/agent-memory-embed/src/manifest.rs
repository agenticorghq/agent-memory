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

/// A thinner copy of [`VERIFIER_V4_2`] that needs half the time: 8 of 12 attention heads and a third of the
/// feed-forward neurons in each layer (`docs/plans/v2.2-thinner-verifier.md`).
pub const VERIFIER_V4_3: Manifest = Manifest {
    model: "verifier-v4.3",
    repo: "agenticorghq/agent-memory-verifier-v4.3",
    revision: "v2.2",
    files: &[
        ModelFile {
            name: "config.json",
            size: 1126,
            blake3: "c19908c7499db400e4bddaca0553448092229d452b8409fbe39c0e0b632e987b",
        },
        ModelFile {
            name: WEIGHTS,
            size: 67_245_772,
            blake3: "b1d72fce12190d893cbef592b75cbf9a8c1651ab47a41aa4bfec4984f3db7edf",
        },
        VERIFIER_V4.files[2],
    ],
    ..VERIFIER_V4
};

/// A thinner copy of [`VERIFIER_V4_4_MULTILINGUAL`], as [`VERIFIER_V4_3`] is of the English one.
pub const VERIFIER_V4_5_MULTILINGUAL: Manifest = Manifest {
    model: "verifier-v4.5-multilingual",
    repo: "agenticorghq/agent-memory-verifier-v4.5-multilingual",
    revision: "v2.2",
    files: &[
        ModelFile {
            name: "config.json",
            size: 966,
            blake3: "83ebb647a49101831f9e99464dd3ee128776b80be78c3a384fb98141f981df96",
        },
        ModelFile {
            name: WEIGHTS,
            size: 212_367_284,
            blake3: "4fdd9599300731a0c909ef0f4427650ba474f15aa7edbb7bb8088790401ff3b8",
        },
        VERIFIER_V4_1_MULTILINGUAL.files[2],
    ],
    ..VERIFIER_V4_1_MULTILINGUAL
};

/// `verifier-v4`, trained further to refuse a memory about the right thing that lacks what was
/// asked, and to tell what a query asks for (`docs/plans/v2.2-answerability-results.md`).
pub const VERIFIER_V4_2: Manifest = Manifest {
    model: "verifier-v4.2",
    repo: "agenticorghq/agent-memory-verifier-v4.2",
    revision: "v2.2",
    files: &[
        ModelFile {
            name: "config.json",
            size: 1099,
            blake3: "967fa704f891f6be31475208aa34e1514c987791af980b2f8a42c903a0a55da9",
        },
        ModelFile {
            name: WEIGHTS,
            size: 90_872_540,
            blake3: "9e9d241a7a098b0efdf6e73eb261f48253ff3c85a6c26b3b5636c43f76be3268",
        },
        VERIFIER_V4.files[2],
    ],
    ..VERIFIER_V4
};

/// `verifier-v4.1-multilingual` with the training of [`VERIFIER_V4_2`] in English, Spanish and
/// Portuguese, also for a question in another language than the memory
/// (`docs/plans/v2.2-across-languages.md`).
pub const VERIFIER_V4_4_MULTILINGUAL: Manifest = Manifest {
    model: "verifier-v4.4-multilingual",
    repo: "agenticorghq/agent-memory-verifier-v4.4-multilingual",
    revision: "v2.2",
    files: &[
        ModelFile {
            name: "config.json",
            size: 939,
            blake3: "f937d37141af59fdff381f85ab79bcb31c9761e24e183f540b03afc9a7a620b5",
        },
        ModelFile {
            name: WEIGHTS,
            size: 235_994_092,
            blake3: "960526490aa0e0c0c2aa587a1620755b2d49caecc77568fdf1a60434b8df4fc1",
        },
        VERIFIER_V4_1_MULTILINGUAL.files[2],
    ],
    ..VERIFIER_V4_1_MULTILINGUAL
};

/// v2.1 Calibrated English System-1 5-class decision encoder (22M MiniLM-L6-H384, Apache-2.0):
/// trained with balanced SQuADv2 same-paragraph hard negatives & multi-slot entity-bank QA
/// calibration (`87 MB`, `7.78 ms` 1-pair CPU, `8.34e-7` PyTorch parity, `174/176 = 98.86%`
/// sealed blind `m19-independent` with `0` unsupported returns).
pub const VERIFIER_V4: Manifest = Manifest {
    model: "verifier-v4",
    repo: "agenticorghq/agent-memory-verifier-v4",
    revision: "v2.1",
    files: &[
        ModelFile {
            name: "config.json",
            size: 1_075,
            blake3: "d4d319c0f4edd74ed2a727958b225cc145a4890f0f18a1d779c5d1573cd356ac",
        },
        ModelFile {
            name: WEIGHTS,
            size: 90_872_540,
            blake3: "dc7b4022c9330ef34643e87205939d8e17453386f5606932f5cd13947b0687af",
        },
        ModelFile {
            name: "tokenizer.json",
            size: 711_494,
            blake3: "09dc22a86a784c6af6e7c1616e805baa8c69cd3d296928c3ecb8f47d02cab2b5",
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

/// v2.1 System-1 5-class Laya-style decision encoder (22M MiniLM-L6-H384, Apache-2.0):
/// classifies `(absent, supports, contradicts, context_only, supersedes)` at ~8 ms/pair CPU.
pub const VERIFIER_V3: Manifest = Manifest {
    model: "verifier-v3",
    repo: "agenticorghq/agent-memory-verifier-v3",
    revision: "v2.1",
    files: &[
        ModelFile {
            name: "config.json",
            size: 1_075,
            blake3: "d4d319c0f4edd74ed2a727958b225cc145a4890f0f18a1d779c5d1573cd356ac",
        },
        ModelFile {
            name: WEIGHTS,
            size: 90_872_540,
            blake3: "cc1f017332c9a25c5e6d80b2cfcbd3844ad3bcd7eb47e0a3fda841606642d4fb",
        },
        ModelFile {
            name: "tokenizer.json",
            size: 711_494,
            blake3: "09dc22a86a784c6af6e7c1616e805baa8c69cd3d296928c3ecb8f47d02cab2b5",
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

/// v2.1 KL-distilled 4.4M System-1 5-class decision encoder (BERT-Tiny L2-H128, Apache-2.0):
/// ~0.35 ms/pair CPU, 17.5 MB footprint.
pub const VERIFIER_TINY_V3: Manifest = Manifest {
    model: "verifier-tiny-v3",
    repo: "agenticorghq/agent-memory-verifier-tiny-v3",
    revision: "v2.1",
    files: &[
        ModelFile {
            name: "config.json",
            size: 1_073,
            blake3: "987ace038e79bf7d0e6b338b0d26d4392241ede11ff71a91fa2de0175d48cb71",
        },
        ModelFile {
            name: WEIGHTS,
            size: 17_550_828,
            blake3: "fd7687be62dd6690e34e5ad67d0fb0edd3fad17bcc157639e185b68e09816492",
        },
        ModelFile {
            name: "tokenizer.json",
            size: 711_494,
            blake3: "09dc22a86a784c6af6e7c1616e805baa8c69cd3d296928c3ecb8f47d02cab2b5",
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

/// v2.1 Calibrated Multilingual System-1 5-class decision encoder (mMiniLMv2-L6-H384 distilled
/// from XLM-RoBERTa-Large + cross-tokenizer English KL-distillation from calibrated `verifier-v4`
/// with 1:1 SQuADv2 same-paragraph hard negatives & entity-bank QA calibration, Apache-2.0):
/// 250k BF16 paged vocabulary (`12 MiB` hot prefix RAM), `100.0%` ES/PT Pool B F1 (`560/560`),
/// `98.8%` EN Pool B supersedes / `100.0%` contradicts / `99.7%` absent, `2.56e-6` pure-Rust
/// parity vs PyTorch, **`166/176` (`94.32%`, beats 25k-line M19)** sealed blind `m19-independent`
/// sync (`0` unsupported) and `166/176` 4-split sync (`+13` vs `verifier-v4-multilingual`).
pub const VERIFIER_V4_1_MULTILINGUAL: Manifest = Manifest {
    model: "verifier-v4.1-multilingual",
    repo: "agenticorghq/agent-memory-verifier-v4.1-multilingual",
    revision: "v2.1",
    files: &[
        ModelFile {
            name: "config.json",
            size: 915,
            blake3: "9a9431799e1ca23d71ee5adb4245846551dc175eae701f966da46cfb7a000334",
        },
        ModelFile {
            name: WEIGHTS,
            size: 235_994_092,
            blake3: "e963281e8bf649ada45b3b6c53d8348ba740b4c5d37eb976076726160984fd57",
        },
        ModelFile {
            name: "tokenizer.json",
            size: 17_082_832,
            blake3: "847d1803e6c50e9e64e4367843d5417830b2145ab5eccd7cf6315969e130910d",
        },
    ],
    dims: 5,
    pooling: "logits",
    query_prefix: "",
    doc_prefix: "",
    max_tokens: 160,
    cls_id: 0,
    sep_id: 2,
    pad_id: 1,
    centre: &[],
    centre_blake3: EMPTY_BLAKE3,
};

/// v2.1 Multilingual System-1 5-class decision encoder (mMiniLMv2-L6-H384 distilled from
/// XLM-RoBERTa-Large + cross-tokenizer English KL-distillation from `verifier-v3`, Apache-2.0):
/// 250k BF16 paged vocabulary (`12 MiB` hot prefix RAM), `100.0%` ES/PT Pool B F1, `98.8%` EN
/// Pool B supersedes F1, `9.5e-6` pure-Rust parity vs PyTorch.
pub const VERIFIER_V4_MULTILINGUAL: Manifest = Manifest {
    model: "verifier-v4-multilingual",
    repo: "agenticorghq/agent-memory-verifier-v4-multilingual",
    revision: "v2.1",
    files: &[
        ModelFile {
            name: "config.json",
            size: 915,
            blake3: "9a9431799e1ca23d71ee5adb4245846551dc175eae701f966da46cfb7a000334",
        },
        ModelFile {
            name: WEIGHTS,
            size: 235_994_092,
            blake3: "de661b8eeddfb061c24c1466a6aefd5df00755c416b50a98b3db3f14054e8d3f",
        },
        ModelFile {
            name: "tokenizer.json",
            size: 17_082_832,
            blake3: "847d1803e6c50e9e64e4367843d5417830b2145ab5eccd7cf6315969e130910d",
        },
    ],
    dims: 5,
    pooling: "logits",
    query_prefix: "",
    doc_prefix: "",
    max_tokens: 160,
    cls_id: 0,
    sep_id: 2,
    pad_id: 1,
    centre: &[],
    centre_blake3: EMPTY_BLAKE3,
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
