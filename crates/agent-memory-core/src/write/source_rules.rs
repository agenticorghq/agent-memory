//! C4b: rule keys of rules projected from documents, and ending them (shared by `source read`,
//! which needs them without the extraction feature, and `ingest/projection_rules.rs`).

use agent_memory_proto::v1::EventKind;

use crate::error::ApiError;
use crate::model::enums::*;
use crate::model::source::SourceAuthority;
use crate::storage::*;

/// The key prefix of a chunk's rules: `src:<uri 16>#<anchor 8>:`.
pub fn key_prefix(uri: &str, anchor: &str) -> String {
    format!(
        "src:{}#{}:",
        &blake3::hash(uri.as_bytes()).to_hex()[..16],
        &blake3::hash(anchor.as_bytes()).to_hex()[..8]
    )
}

/// The key prefix of every rule from one source: `src:<uri 16>#`.
pub fn source_prefix(uri: &str) -> String {
    format!("src:{}#", &blake3::hash(uri.as_bytes()).to_hex()[..16])
}

/// A rule's key hashes its quote normalized (case, runs of whitespace, trailing punctuation), so
/// the same sentence quoted with or without its full stop keeps its key.
pub fn key(uri: &str, anchor: &str, quote: &str) -> String {
    let norm = quote
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(|c: char| c.is_ascii_punctuation())
        .to_lowercase();
    format!("{}{}", key_prefix(uri, anchor), &blake3::hash(norm.as_bytes()).to_hex()[..12])
}

/// Whether the source yields rules at all (authority `admin`, policy `propose` or `adopt`).
pub fn yields_rules(authority: SourceAuthority, policy: u8) -> bool {
    authority == SourceAuthority::Admin && policy > 0
}

/// Ends the live rules (active or proposed) whose key starts with `prefix`: the source no longer
/// says them (reason `deprecated`, so a later projection may bring them back, unlike an admin's
/// `rule retract`). Returns the keys.
pub fn deprecate(txn: &mut dyn WriteTxn, prefix: &str, why: &str, now: Millis) -> Result<Vec<String>, ApiError> {
    let mut out = Vec::new();
    for old in txn.rules(None)? {
        let Some(k) = old.rule_key.clone() else { continue };
        if !live(&old) || !k.starts_with(prefix) {
            continue;
        }
        txn.update_memories(&[MemoryChange {
            rid: old.rid,
            status: Some((Status::Retired, Some(RetiredReason::Deprecated), Some(now))),
            ..Default::default()
        }])?;
        txn.append_events(&[NewEvent {
            at: now,
            kind: EventKind::RuleChanged as i32,
            subject: format!("m:{}", old.id.hyphenated()),
            session: None,
            data: vec![("change".into(), "retracted".into()), ("why".into(), why.into())],
        }])?;
        out.push(k);
    }
    Ok(out)
}

pub(crate) fn live(m: &Memory) -> bool {
    matches!(m.status, Status::Active | Status::Proposed) && m.valid_to.is_none()
}
