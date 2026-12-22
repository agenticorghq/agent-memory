//! How linear weights are held in memory. The files on disk are the same either way.

use crate::granite::short::PackedWeight;

/// `int8`, `int16` or `bf16`: overrides `[embedding] quant` and `[recall] verifier_quant`, for A/B runs
/// of one binary.
pub const WEIGHT_QUANT_ENV: &str = "AGENT_MEMORY_WEIGHT_QUANT";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WeightQuant {
    /// Per-output symmetric INT8, quantized at load.
    #[default]
    Int8,
    /// Per-output symmetric 14-bit weights in 16-bit lanes, rounded at load. As fast as INT8 and close
    /// to exact. Without AVX2 the same as `Bf16`.
    Int16,
    /// The file's own precision: BF16 for the embedder, F32 for the verifier.
    Bf16,
}

impl WeightQuant {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "int8" => Some(Self::Int8),
            "int16" => Some(Self::Int16),
            "bf16" => Some(Self::Bf16),
            _ => None,
        }
    }

    /// What a verifier uses when nothing is configured. Its answer is a score against fixed floors,
    /// and INT8 moves close calls across them; an embedding only has to rank.
    pub const VERIFIER: Self = Self::Int16;

    /// The environment's choice, else `self`.
    pub fn or_env(self) -> Self {
        std::env::var(WEIGHT_QUANT_ENV).ok().and_then(|v| Self::parse(&v)).unwrap_or(self)
    }

    /// The environment's choice, else the default.
    pub fn from_env() -> Self {
        Self::default().or_env()
    }

    pub(crate) fn pack_f32(self, raw: &[f32], outputs: usize, depth: usize) -> PackedWeight {
        match self {
            Self::Int8 => PackedWeight::from_f32_rows_int8(raw, outputs, depth),
            Self::Int16 => PackedWeight::from_f32_rows_int16(raw, outputs, depth),
            Self::Bf16 => PackedWeight::from_f32_rows(raw, outputs, depth),
        }
    }

    pub(crate) fn pack_bf16(self, raw: &[u8], outputs: usize, depth: usize) -> PackedWeight {
        match self {
            Self::Int8 => PackedWeight::from_bf16_le_bytes_int8(raw, outputs, depth),
            Self::Int16 | Self::Bf16 => PackedWeight::from_bf16_le_bytes(raw, outputs, depth),
        }
    }
}
