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
    }
}
