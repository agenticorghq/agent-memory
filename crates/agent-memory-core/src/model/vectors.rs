//! Embedding spaces, canonical vectors and their centred binary codes (storage §7.4, §10.3).

use crate::model::enums::{Status, Tier};
use crate::model::memory::{MemRid, Millis, VecRid};

/// An `embedding_spaces.id`.
pub type SpaceId = i64;

/// The state of a space (`embedding_spaces.state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceState {
    Building,
    Active,
    Retiring,
}

impl SpaceState {
    pub fn word(self) -> &'static str {
        match self {
            SpaceState::Building => "building",
            SpaceState::Active => "active",
            SpaceState::Retiring => "retiring",
        }
    }

    pub fn from_word(w: &str) -> Option<SpaceState> {
        Some(match w {
            "building" => SpaceState::Building,
            "active" => SpaceState::Active,
            "retiring" => SpaceState::Retiring,
            _ => return None,
        })
    }
}

/// An embedding space: the model, its weights hash and dimensions, and the code centre copied
/// from the model manifest when the space is created (a new centre is a new space).
#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddingSpace {
    pub id: SpaceId,
    /// `<model>@<weights hash12>/<dims>/c<centre hash8>`.
    pub name: String,
    pub model: String,
    pub weights_hash: String,
    pub dims: u32,
    pub pooling: String,
    pub query_prefix: String,
    pub doc_prefix: String,
    pub max_tokens: u32,
    pub code_center: Vec<f32>,
    /// blake3 hex of `code_center` (f32 little-endian).
    pub center_hash: String,
    pub state: SpaceState,
    pub created_at: Millis,
}

impl EmbeddingSpace {
    /// Whether it is in use and holds the vectors of whole memories, not of what they say in passing.
    pub fn is_main(&self) -> bool {
        self.state == SpaceState::Active && !self.name.ends_with(ASIDE_SUFFIX)
    }
}

/// A vector to store with its centred code (computed by the core, so both backends hold the same
/// bits).
#[derive(Debug, Clone, PartialEq)]
pub struct VectorWrite {
    pub memory: MemRid,
    /// Unit L2 norm, `dims` values.
    pub vec: Vec<f32>,
    /// `dims / 8` bytes: bit `d % 8` of byte `d / 8` is set when `vec[d] - centre[d] > 0`.
    pub code: Vec<u8>,
}

/// A canonical vector row (`memory_vectors`), read by primary key for the exact rerank.
#[derive(Debug, Clone, PartialEq)]
pub struct VectorRow {
    pub rid: VecRid,
    pub memory: MemRid,
    pub vec: Vec<f32>,
}

/// A `memory_codes` row: the resident code index's source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeRow {
    pub rid: VecRid,
    pub code: Vec<u8>,
    pub flags: u8,
}

/// `memory_codes.flags`: the tier (bits 0-1), the status (bits 2-4) and whether the memory has a
/// `valid_to` (bit 5: superseded or time-bounded), mirrored from the memory row by the writer.
pub fn code_flags(tier: Tier, status: Status, has_valid_to: bool) -> u8 {
    (tier.as_int() as u8) | ((status.as_int() as u8) << 2) | (u8::from(has_valid_to) << 5)
}

/// Decodes [`code_flags`].
pub fn flags_tier(flags: u8) -> Option<Tier> {
    Tier::from_int(i64::from(flags & 0b11))
}

pub fn flags_status(flags: u8) -> Option<Status> {
    Status::from_int(i64::from((flags >> 2) & 0b111))
}

pub fn flags_bounded(flags: u8) -> bool {
    flags & 0b10_0000 != 0
}

/// The centred sign code of `v` (storage §10.3): one bit per dimension, set when
/// `v[d] - centre[d] > 0`, packed little-endian (byte `d / 8`, bit `d % 8`).
pub fn centred_code(v: &[f32], centre: &[f32]) -> Vec<u8> {
    let mut code = vec![0u8; v.len().div_ceil(8)];
    for (d, x) in v.iter().enumerate() {
        if x - centre.get(d).copied().unwrap_or(0.0) > 0.0 {
            code[d / 8] |= 1 << (d % 8);
        }
    }
    code
}

/// f32 little-endian bytes (`memory_vectors.vec`, `embedding_spaces.code_center`).
pub fn f32_bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

pub fn f32_from_bytes(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect()
}

/// The suffix of the aside space's name: `<space>#aside` (recall §3.1, round 31).
pub const ASIDE_SUFFIX: &str = "#aside";

/// Shortest sentence that counts (characters): shorter pieces are greetings or fragments.
const MIN_SENTENCE: usize = 16;

/// The aside key of a gist (recall §3.1, round 31): the text after its first sentence, when the
/// gist has at least two sentences. A long message usually opens with its topic, and the facts said
/// in passing ("by the way, I saw an ENT specialist") are lost in its one embedding; a second
/// vector of the rest lets vector search find them. `None` for a single sentence.
pub fn aside_text(gist: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    let mut start = 0;
    let b = gist.as_bytes();
    for (i, c) in gist.char_indices() {
        if matches!(c, '.' | '!' | '?') && b.get(i + 1).is_some_and(|n| n.is_ascii_whitespace()) {
            parts.push(&gist[start..=i]);
            start = i + 1;
        }
    }
    parts.push(&gist[start..]);
    let parts: Vec<&str> = parts
        .into_iter()
        .map(str::trim)
        .filter(|p| p.chars().count() >= MIN_SENTENCE)
        .collect();
    (parts.len() >= 2).then(|| parts[1..].join(" "))
}

/// blake3 hex of a centre's bytes (`embedding_spaces.center_hash`).
pub fn center_hash(centre: &[f32]) -> String {
    blake3::hash(&f32_bytes(centre)).to_hex().to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_aside_is_the_text_after_the_first_sentence() {
        let t = "I need tips on energy levels. By the way, an ENT specialist diagnosed me with sinusitis. Thanks!";
        assert_eq!(
            super::aside_text(t).as_deref(),
            Some("By the way, an ENT specialist diagnosed me with sinusitis.")
        );
        assert_eq!(super::aside_text("One sentence only, with no second one."), None);
        assert_eq!(super::aside_text("v1.2 is out and works well for us now"), None);
    }

    use super::*;

    #[test]
    fn codes_and_flags() {
        let v = [0.5, -0.5, 0.1, 0.0, 0.3, 0.3, 0.3, 0.3, 0.9];
        let c = [0.0, 0.0, 0.2, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        assert_eq!(centred_code(&v, &c), vec![0b1111_0001, 0b1]);
        let f = code_flags(Tier::Cold, Status::Retired, true);
        assert_eq!(flags_tier(f), Some(Tier::Cold));
        assert_eq!(flags_status(f), Some(Status::Retired));
        assert!(flags_bounded(f));
        assert_eq!(f32_from_bytes(&f32_bytes(&v)), v.to_vec());
    }
}
