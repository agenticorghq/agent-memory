//! Entity resolution (recall §2.2) and spotting entities in a query (recall §2.1).
//!
//! Resolution of a named entity: `self` / `me` → the self node; a node ref or UUID; an external identity
//! `<namespace>:<id>`; an exact name or alias key (one node resolves, several are `ambiguous`).
//! Fuzzy resolution is P2: a near miss resolves to nothing.
//!
//! Spotting: every word n-gram of 1-4 words of the query (identifiers kept whole and also split on
//! `_`, `-`, `.`, `/` and camelCase), normalized to name keys and looked up in one indexed query
//! (H1, H2); the longest match wins where matches overlap; a key matching several nodes seeds all
//! of them with its weight split; at most 16 spotted seeds.

use std::collections::HashMap;

use agent_memory_proto::v1::{Candidate, ResolvedBy};

use crate::error::ApiError;
use crate::model::{parse_ref, RefInput, RefKind};
use crate::storage::*;
use crate::text::{is_identity, name_key};

/// The result of resolving one name.
#[derive(Debug, Clone)]
pub enum Resolved {
    One(Box<Node>, ResolvedBy),
    Ambiguous(Vec<Node>),
    NotFound,
}

/// Resolves a named entity (recall §2.2 steps 1-3 and 5; fuzzy is P2).
pub fn resolve(txn: &dyn ReadTxn, name: &str) -> Result<Resolved, StoreError> {
    let name = name.trim();
    if name.is_empty() {
        return Ok(Resolved::NotFound);
    }
    if name.eq_ignore_ascii_case("self") || name.eq_ignore_ascii_case("me") {
        if let Some(n) = txn.self_node()? {
            return Ok(Resolved::One(Box::new(n), ResolvedBy::Self_));
        }
    }
    // SPEC: `.` is the session's workspace repository (recall §2.2); E1b has no workspace (it
    // arrives with the host's workspace root, P1a server), so `.` resolves to nothing.
    if name == "." {
        return Ok(Resolved::NotFound);
    }
    match parse_ref(name) {
        Some(RefInput::Id(id)) => {
            let Some(rid) = txn.node_by_id(&id)? else {
                return Ok(Resolved::NotFound);
            };
            let node = txn.merged_into(&[rid])?.first().map_or(rid, |(_, survivor)| *survivor);
            return Ok(match txn.nodes(&[node])?.pop() {
                Some(n) => Resolved::One(Box::new(n), ResolvedBy::Ref),
                None => Resolved::NotFound,
            });
        }
        Some(RefInput::Short(RefKind::Node, s)) => {
            let mut found = txn.node_by_ref(&s)?;
            found.sort_by_key(|n| n.rid);
            return Ok(match found.len() {
                0 => Resolved::NotFound,
                1 => Resolved::One(Box::new(found.remove(0)), ResolvedBy::Ref),
                _ => Resolved::Ambiguous(found),
            });
        }
        _ => {}
    }
    if is_identity(name) {
        if let Some(n) = txn.node_by_identity(name)? {
            return Ok(Resolved::One(Box::new(n), ResolvedBy::Identity));
        }
        return Ok(Resolved::NotFound);
    }
    let key = name_key(name);
    let mut found = txn.nodes_by_key(std::slice::from_ref(&key))?;
    found.sort_by_key(|n| n.rid);
    Ok(match found.len() {
        0 => Resolved::NotFound,
        1 => {
            let n = found.remove(0);
            let by = if n.name_key == key { ResolvedBy::Name } else { ResolvedBy::Alias };
            Resolved::One(Box::new(n), by)
        }
        _ => Resolved::Ambiguous(found),
    })
}

/// `ambiguous` with candidates (ref, name, kind and a one-line summary), at most 10.
pub fn ambiguous(txn: &dyn ReadTxn, name: &str, nodes: &[Node], field: &str, now: Millis) -> Result<ApiError, StoreError> {
    let mut candidates = Vec::new();
    for n in nodes.iter().take(10) {
        candidates.push(Candidate {
            r#ref: n.r#ref.clone(),
            name: n.name.clone(),
            kind: n.kind.clone(),
            summary: summary(txn, n, now)?,
        });
    }
    let mut e = ApiError::new(
        agent_memory_proto::v1::ErrorCode::Ambiguous,
        format!("{} entities match \"{}\"", nodes.len(), crate::sanitize::for_render(name)),
    )
    .field(field);
    if let Some(c) = candidates.first() {
        e = e.hint(format!("about {}", c.r#ref));
    }
    e.candidates = candidates;
    Ok(e)
}

/// A one-line summary of a node: its stored summary, else its most recent current memory's gist.
pub fn summary(txn: &dyn ReadTxn, n: &Node, now: Millis) -> Result<String, StoreError> {
    if let Some(s) = &n.summary {
        return Ok(s.clone());
    }
    let f = MemoryFilter::current(now);
    let page = txn.mentions_of(n.rid, MentionOrder::Recent, &f, 4)?;
    for m in txn.memories(&page.items.iter().map(|x| x.memory).collect::<Vec<_>>())? {
        if !m.is_rule() {
            let text: String = m.text.chars().take(120).collect();
            return Ok(crate::sanitize::for_render(&text));
        }
    }
    Ok(String::new())
}

/// The names and aliases of these nodes that no other node bears: a text with one of them speaks of
/// the node, also when nobody linked it. A name that two people share tells nothing, and neither does
/// the agent's own node name, the word "self".
pub(super) fn unique_names<'a>(txn: &dyn ReadTxn, nodes: &'a [Node]) -> Result<Vec<&'a str>, StoreError> {
    let mut out: Vec<&str> = Vec::new();
    for n in nodes {
        for name in std::iter::once(&n.name).filter(|_| !n.is_self).chain(&n.aliases) {
            let bearers = txn.nodes_by_key(&[name_key(name)])?;
            if bearers.iter().all(|b| b.rid == n.rid) {
                out.push(name);
            }
        }
    }
    Ok(out)
}

/// A spotted seed: the node, its weight, and the query span it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Spotted {
    pub node: Node,
    pub weight: f64,
}

/// One word of the query: its text and the parts of an identifier.
struct Word {
    text: String,
    parts: Vec<String>,
}

fn is_ident_sep(c: char) -> bool {
    matches!(c, '_' | '-' | '.' | '/')
}

/// Splits camelCase and identifier separators: `BillingService` → `Billing`, `Service`.
fn identifier_parts(word: &str) -> Vec<String> {
    let mut parts = Vec::new();
    for piece in word.split(is_ident_sep).filter(|p| !p.is_empty()) {
        let mut cur = String::new();
        let mut prev_lower = false;
        for c in piece.chars() {
            if c.is_uppercase() && prev_lower && !cur.is_empty() {
                parts.push(std::mem::take(&mut cur));
            }
            prev_lower = c.is_lowercase() || c.is_ascii_digit();
            cur.push(c);
        }
        if !cur.is_empty() {
            parts.push(cur);
        }
    }
    parts
}

/// The words of a query: split on whitespace and punctuation other than the identifier
/// separators, which are trimmed at a word's ends.
fn words(query: &str) -> Vec<Word> {
    query
        .split(|c: char| c.is_whitespace() || (!c.is_alphanumeric() && !is_ident_sep(c)))
        .map(|w| w.trim_matches(is_ident_sep))
        .filter(|w| !w.is_empty())
        .map(|w| Word {
            text: w.to_string(),
            parts: identifier_parts(w),
        })
        .collect()
}

/// A candidate key with the span of parts it covers.
struct KeySpan {
    key: String,
    start: usize,
    end: usize,
}

/// The candidate keys of a query (at most 256): word n-grams of 1-4 words, and within each
/// identifier the n-grams of its parts.
fn candidate_keys(query: &str) -> Vec<KeySpan> {
    let ws = words(query);
    let mut offsets = Vec::with_capacity(ws.len());
    let mut total = 0;
    for w in &ws {
        offsets.push(total);
        total += w.parts.len().max(1);
    }
    let mut out = Vec::new();
    for i in 0..ws.len() {
        for n in 1..=4.min(ws.len() - i) {
            let text = ws[i..i + n].iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
            let end = offsets[i + n - 1] + ws[i + n - 1].parts.len().max(1);
            out.push(KeySpan {
                key: name_key(&text),
                start: offsets[i],
                end,
            });
        }
        let parts = &ws[i].parts;
        if parts.len() > 1 {
            for a in 0..parts.len() {
                for n in 1..=4.min(parts.len() - a) {
                    if n == parts.len() {
                        continue;
                    }
                    out.push(KeySpan {
                        key: name_key(&parts[a..a + n].join(" ")),
                        start: offsets[i] + a,
                        end: offsets[i] + a + n,
                    });
                }
            }
        }
    }
    out.retain(|k| !k.key.is_empty());
    out.truncate(256);
    out
}

/// Spots entities in a query (recall §2.1): weight 0.7 per matched key, split among the nodes it
/// matches; the longest match wins where spans overlap; at most 16 seeds.
pub fn spot(txn: &dyn ReadTxn, query: &str) -> Result<Vec<Spotted>, StoreError> {
    let mut out: Vec<Spotted> = Vec::new();
    for nodes in spot_matches(txn, query)? {
        let weight = 0.7 / nodes.len() as f64;
        for node in nodes {
            match out.iter_mut().find(|s| s.node.rid == node.rid) {
                Some(s) => s.weight = s.weight.max(weight),
                None => out.push(Spotted { node, weight }),
            }
        }
    }
    out.truncate(16);
    Ok(out)
}

/// Retains the matches for each name or alias so recall can resolve each ambiguity independently.
pub(super) fn spot_matches(txn: &dyn ReadTxn, query: &str) -> Result<Vec<Vec<Node>>, StoreError> {
    let cands = candidate_keys(query);
    if cands.is_empty() {
        return Ok(vec![]);
    }
    let mut keys: Vec<String> = cands.iter().map(|c| c.key.clone()).collect();
    keys.sort();
    keys.dedup();
    let nodes = txn.nodes_by_key(&keys)?;
    let mut by_key: HashMap<String, Vec<Node>> = HashMap::new();
    for n in nodes {
        let mut ks: Vec<String> = vec![n.name_key.clone()];
        ks.extend(n.aliases.iter().map(|a| name_key(a)));
        for k in ks {
            if keys.binary_search(&k).is_ok() {
                let v = by_key.entry(k).or_default();
                if !v.iter().any(|x| x.rid == n.rid) {
                    v.push(n.clone());
                }
            }
        }
    }
    // Longest span first, then the earlier position.
    let mut matched: Vec<&KeySpan> = cands.iter().filter(|c| by_key.contains_key(&c.key)).collect();
    matched.sort_by(|a, b| (b.end - b.start).cmp(&(a.end - a.start)).then(a.start.cmp(&b.start)));
    let mut taken: Vec<(usize, usize)> = Vec::new();
    let mut out = Vec::new();
    for m in matched {
        if taken.iter().any(|(s, e)| m.start < *e && *s < m.end) {
            continue;
        }
        taken.push((m.start, m.end));
        if let Some(nodes) = by_key.remove(&m.key) {
            out.push(nodes);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_cover_ngrams_and_identifier_parts() {
        let keys: Vec<String> = candidate_keys("What did Ana_Ruiz say about BillingService?")
            .into_iter()
            .map(|k| k.key)
            .collect();
        for k in [
            "ana_ruiz",
            "ana",
            "ruiz",
            "billingservice",
            "billing",
            "service",
            "say_about",
            "what_did_ana_ruiz",
        ] {
            assert!(keys.contains(&k.to_string()), "{k} in {keys:?}");
        }
        assert!(!keys.iter().any(|k| k.contains('?')));
        assert_eq!(identifier_parts("ops/deploy.sh"), ["ops", "deploy", "sh"]);
    }
}
