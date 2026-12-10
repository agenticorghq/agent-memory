//! C4b: rules from documents (ingestion §9.4, V17). Only an `admin` source yields rules, and only
//! per its rule policy: `ignore` drops them, `propose` stores rule suggestions (status `proposed`,
//! until the admin's `rule confirm`), `adopt` stores active `admin` rules, in both cases only when
//! the `quote` is a verbatim substring of the submitted chunk text whose blake3 is the registered
//! hash. The key `src:<blake3(uri), 16 hex>#<blake3(anchor), 8 hex>:<blake3(quote), 12 hex>` makes
//! re-reading idempotent; a re-read of the chunk that no longer yields a rule retracts it.

use agent_memory_proto::v1::EventKind;
use serde_json::Value;

use super::projection::Job;
use crate::error::ApiError;
use crate::model::enums::*;
use crate::model::memory::Origin;
use crate::model::source::{MemSource, SourceAuthority};
use crate::model::{short_ref, RefKind};
use crate::ports::IdSource;
use crate::redact::redact;
use crate::sanitize::sanitize;
use crate::storage::*;
use crate::text::{name_key, text_hash};

const QUOTE_MIN: usize = 12;
const QUOTE_MAX: usize = 4_096;

/// A rule that passed V17.
#[derive(Debug, Clone)]
pub struct PRule {
    pub text: String,
    pub polarity: Polarity,
    pub target: String,
    pub applies_to: Option<String>,
    pub key: String,
    pub status: Status,
}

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

fn live(m: &Memory) -> bool {
    matches!(m.status, Status::Active | Status::Proposed) && m.valid_to.is_none()
}

fn clean(s: &str) -> String {
    sanitize(&redact(s.trim()).text)
}

/// V17 for the payload's `rules`; `verified` is the chunk text when its hash matched.
pub fn validate(j: &Job, rules: Option<&Value>, verified: Option<&str>, rejected: &mut Vec<(String, String)>) -> Vec<PRule> {
    let Some(Value::Array(rules)) = rules else { return vec![] };
    let mut out: Vec<PRule> = Vec::new();
    for (i, r) in rules.iter().enumerate() {
        let path = format!("rules[{i}]");
        let mut no = |why: &str| rejected.push((path.clone(), why.to_string()));
        if j.source.authority != SourceAuthority::Admin {
            no("rules come only from a source an admin asserted as admin");
            continue;
        }
        let status = match j.source.rule_policy {
            1 => Status::Proposed,
            2 => Status::Active,
            _ => {
                no("the source's rule policy is ignore");
                continue;
            }
        };
        let Some(o) = r.as_object() else {
            no("not an object");
            continue;
        };
        let anchor = match o.get("anchor").and_then(Value::as_str) {
            None => j.anchor.clone(),
            a => crate::write::sources::normalize_anchor(a),
        };
        if anchor != j.anchor {
            no("outside the job's anchor");
            continue;
        }
        let text = clean(o.get("text").and_then(Value::as_str).unwrap_or(""));
        let target = clean(o.get("target").and_then(Value::as_str).unwrap_or(""));
        let applies_to = o.get("applies_to").and_then(Value::as_str).map(clean).filter(|s| !s.is_empty());
        if text.is_empty() || text.len() > crate::write::rules::RULE_TEXT_MAX || target.is_empty() || target.len() > 128 {
            no("a rule needs text (at most 500 bytes) and a target (at most 128)");
            continue;
        }
        if applies_to.as_ref().is_some_and(|a| a.len() > 128) {
            no("applies_to is over 128 bytes");
            continue;
        }
        let polarity = match o.get("polarity").and_then(Value::as_str) {
            Some("forbid") => Polarity::Forbid,
            Some("require") => Polarity::Require,
            _ => {
                no("polarity is forbid or require");
                continue;
            }
        };
        let quote = o.get("quote").and_then(Value::as_str).map(str::trim).unwrap_or("");
        let ok = quote.len() >= QUOTE_MIN && quote.len() <= QUOTE_MAX && verified.is_some_and(|t| t.contains(quote));
        if !ok {
            no("a rule needs a verbatim quote (12 bytes or more) of hash-verified chunk text");
            continue;
        }
        let key = key(&j.source.uri, &j.anchor, quote);
        if out.iter().any(|x| x.key == key) {
            no("the same quote twice");
            continue;
        }
        out.push(PRule {
            text,
            polarity,
            target,
            applies_to,
            key,
            status,
        });
    }
    out
}

/// What applying the rules did: the keys added and the keys retracted.
#[derive(Debug, Default)]
pub struct RuleEffects {
    pub added: Vec<String>,
    pub retracted: Vec<String>,
    /// Rules added as suggestions (`proposed`).
    pub proposed: u32,
    /// Suggestions made active because the policy is now `adopt`.
    pub adopted: u32,
}

/// Writes the new rules and, when the chunk text was verified, changed since the rules were
/// read, and the payload listed `rules`, deprecates this chunk's rules the projection no longer
/// yields. A key (or the same text, polarity and target from this chunk) the store holds is kept;
/// a proposed one turns active when the policy is now `adopt`; a key an admin retracted stays
/// retracted.
#[allow(clippy::too_many_arguments)]
pub fn apply(
    txn: &mut dyn WriteTxn,
    j: &Job,
    rules: &[PRule],
    verified: bool,
    listed: bool,
    budget: u32,
    ids: &std::sync::Arc<dyn IdSource>,
    now: Millis,
) -> Result<RuleEffects, ApiError> {
    let mut fx = RuleEffects::default();
    let prefix = key_prefix(&j.source.uri, &j.anchor);
    let mine: Vec<Memory> = txn
        .rules(None)?
        .into_iter()
        .filter(|m| m.rule_key.as_deref().is_some_and(|k| k.starts_with(&prefix)))
        .collect();
    let mut keep: Vec<String> = Vec::new();
    for r in rules {
        let held = mine.iter().filter(|m| live(m)).find(|m| {
            m.rule_key.as_deref() == Some(r.key.as_str()) || (name_key(&m.text) == name_key(&r.text) && m.polarity == Some(r.polarity))
        });
        if let Some(old) = held {
            keep.push(old.rule_key.clone().unwrap_or_default());
            if old.status == Status::Proposed && r.status == Status::Active {
                txn.update_memories(&[MemoryChange {
                    rid: old.rid,
                    status: Some((Status::Active, None, None)),
                    ..Default::default()
                }])?;
                txn.append_events(&[NewEvent {
                    at: now,
                    kind: EventKind::RuleChanged as i32,
                    subject: format!("m:{}", old.id.hyphenated()),
                    session: None,
                    data: vec![("change".into(), "adopted".into())],
                }])?;
                fx.adopted += 1;
            }
            continue;
        }
        let rejected = mine.iter().any(|m| {
            m.rule_key.as_deref() == Some(r.key.as_str())
                && m.status == Status::Retired
                && m.retired_reason == Some(RetiredReason::Retracted)
        });
        if rejected {
            continue;
        }
        let id = ids.uuid_v7(now);
        let target = crate::write::rules::node(ids.uuid_v7(now), &r.target, now);
        let applies = r.applies_to.as_ref().map(|a| crate::write::rules::node(ids.uuid_v7(now), a, now));
        let rule = Memory {
            rid: MemRid(0),
            id,
            r#ref: short_ref(RefKind::Memory, &id),
            authority: Authority::Rule,
            stored_kind: StoredKind::World,
            origin: Origin::Projection,
            trust: Trust::Admin,
            status: r.status,
            retired_reason: None,
            stage: Stage::Received,
            tier: Tier::Hot,
            sensitivity: Sensitivity::Normal,
            polarity: Some(r.polarity),
            rule_scope: Some(RuleScope::OnMatch),
            rule_key: Some(r.key.clone()),
            text_hash: text_hash(&r.text),
            search_extra: [Some(target.name.clone()), applies.as_ref().map(|a| a.name.clone())]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" "),
            text: r.text.clone(),
            triple: None,
            subject_rid: None,
            object_rid: None,
            confidence: 1.0,
            stack: None,
            epoch: crate::write::epochs::current(&*txn)?,
            session: None,
            trajectory: None,
            supersedes: None,
            valid_from: now,
            valid_to: None,
            recorded_at: now,
            retired_at: None,
            appraisal: Appraisal::default(),
            tags: vec![],
            created_by: format!("source:{}", j.source.r#ref),
            has_detail: false,
            source: Some(MemSource {
                source: j.source.rid,
                uri: j.source.uri.clone(),
                anchor: j.anchor.clone(),
                hash: Some(j.hash.clone()),
            }),
            stale: false,
            row_version: 0,
        };
        let d = crate::write::rules::Draft {
            rule,
            target,
            applies,
            polarity: r.polarity,
            scope: RuleScope::OnMatch,
        };
        crate::write::rules::place(txn, d, budget, now, None)?;
        if r.status == Status::Proposed {
            fx.proposed += 1;
        }
        fx.added.push(r.key.clone());
        keep.push(r.key.clone());
    }
    if verified && listed && yields_rules(j.source.authority, j.source.rule_policy) {
        for old in mine.iter().filter(|m| live(m)) {
            let k = old.rule_key.clone().unwrap_or_default();
            // A rule read from this very text still has its quote there.
            let same_text = old.source.as_ref().and_then(|s| s.hash.as_deref()) == Some(j.hash.as_str());
            if same_text || keep.contains(&k) {
                continue;
            }
            fx.retracted.extend(deprecate(txn, &k, "quote gone from the source", now)?);
        }
    }
    Ok(fx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_fit_and_share_the_chunk_prefix() {
        let k = key(&"x".repeat(1024), "#deploy", "Billing is never deployed on Fridays.");
        assert!(k.len() <= 46, "{k}");
        assert!(k.starts_with(&key_prefix(&"x".repeat(1024), "#deploy")));
        assert_ne!(key("u", "#a", "q one here!!"), key("u", "#b", "q one here!!"));
        assert_eq!(
            key("u", "#a", "Billing is never  deployed."),
            key("u", "#a", "billing is never deployed")
        );
    }
}
