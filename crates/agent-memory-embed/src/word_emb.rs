//! Token embedding tables of the verifiers.

use agent_memory_core::ports::EmbedError;
use candle_core::{DType, Tensor};

use crate::stfile::StFile;

/// Number of leading SentencePiece tokens kept hot in BF16 RAM for paged multilingual tables
/// (`16_384 * 384 * 2 B = 12 MiB`, avoiding >70% of `pread` syscalls across concurrent threads).
const PAGED_HOT_ROWS: usize = 16_384;

/// Token embedding table: small English vocabularies stay resident in F32 RAM, while large
/// multilingual vocabularies (e.g. 250k XLM-RoBERTa) or BF16 embedding tables stay paged in the
/// OS page cache with a tiny 12 MiB BF16 prefix cache (`97%` RAM savings vs resident F32).
pub(crate) enum WordEmb {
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
    pub(crate) fn load(file: StFile, name: &str, hidden: usize) -> Result<Self, EmbedError> {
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

    pub(crate) fn lookup_rows(&self, ids: &[u32], hidden: usize, out: &mut Vec<f32>) {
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

pub(crate) fn err(what: &str, e: impl std::fmt::Display) -> EmbedError {
    EmbedError(format!("verifier {what}: {e}"))
}

pub(crate) fn tensor_f32(file: &StFile, name: &str) -> Result<Vec<f32>, EmbedError> {
    let t: Tensor = file
        .tensor(name)
        .and_then(|t| t.to_dtype(DType::F32))
        .and_then(|t| t.flatten_all())
        .map_err(|e| err(name, e))?;
    t.to_vec1::<f32>().map_err(|e| err(name, e))
}
