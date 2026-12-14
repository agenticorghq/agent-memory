//! A location follow-up about a person or object identified in a first
//! question needs a second assertion. Work only on already eligible facts.

use super::{fts, query_names_subject, terms, Decision, HashSet, Kind, MemRid, Memory, NodeRid, ReadTxn, StoreError};
use crate::read::privacy::Privacy;
use crate::read::recall::graph::relational_mention;
use crate::read::recall::pack::GIST_MAX;

struct Request<'a> {
    first: &'a str,
    second: &'a str,
    refers_back: bool,
}

fn request(query: &str) -> Option<Request<'_>> {
    let (first, second) = if let Some((i, mark)) = query.char_indices().find(|&(_, c)| matches!(c, '?' | '？')) {
        let tail = query[i + mark.len_utf8()..].trim();
        if tail.is_empty() {
            coordinated(query)?
        } else {
            (&query[..i], tail)
        }
    } else {
        coordinated(query)?
    };
    let asks_identity = fts::unicode61(first)
        .iter()
        .any(|t| matches!(t.text.as_str(), "who" | "what" | "which"));
    let tail = fts::unicode61(second);
    let place = tail
        .iter()
        .any(|t| matches!(t.text.as_str(), "where" | "location" | "address" | "whereabouts"));
    let reference = tail
        .iter()
        .any(|t| matches!(t.text.as_str(), "that" | "this" | "their" | "his" | "her" | "its" | "they" | "it"));
    (asks_identity && place).then_some(Request {
        first,
        second,
        refers_back: reference,
    })
}

fn coordinated(query: &str) -> Option<(&str, &str)> {
    if !query.as_bytes().windows(5).any(|s| s.eq_ignore_ascii_case(b"where")) {
        return None;
    }
    let tokens = fts::unicode61(query);
    let link = tokens.windows(2).find(|p| p[0].text == "and" && p[1].text == "where")?;
    Some((&query[..link[0].start], &query[link[1].start..]))
}

fn anchors(query: &str, names: &[String]) -> HashSet<String> {
    let mut keys = terms(query);
    for name in names {
        for t in fts::terms(name) {
            keys.remove(&t);
        }
    }
    for w in [
        "where",
        "what",
        "which",
        "who",
        "location",
        "find",
        "keep",
        "need",
        "person",
        "also",
        "well",
        "say",
        "tell",
        "know",
        "his",
        "address",
        "whereabouts",
    ] {
        keys.remove(&fts::stem(w));
    }
    keys
}

fn assertion(text: &str) -> bool {
    let words = fts::unicode61(text);
    !text.contains(['?', '？']) && !super::attribute::is_prospective_or_denied(&words)
}

fn names_entity(text: &str, forms: &[String]) -> bool {
    forms.iter().any(|f| query_names_subject(text, f))
}

// For "its spare keys" require "keys". Matching the modifier alone
// would let an unrelated spare object supply the requested location.
fn focus(query: &str, keys: &HashSet<String>) -> Option<String> {
    let tokens = fts::unicode61(query);
    let start = tokens
        .iter()
        .rposition(|t| matches!(t.text.as_str(), "its" | "his" | "her" | "their" | "s" | "the"))?;
    tokens[start + 1..]
        .iter()
        .take_while(|t| {
            !matches!(
                t.text.as_str(),
                "for" | "of" | "in" | "at" | "on" | "as" | "with" | "to" | "are" | "is" | "which" | "that" | "who"
            )
        })
        .filter(|t| !matches!(t.text.as_str(), "kept" | "stored" | "located" | "found" | "held"))
        .map(|w| fts::stem(&w.text))
        .filter(|w| keys.contains(w))
        .last()
}

fn located(text: &str, keys: &HashSet<String>, forms: &[String]) -> bool {
    text.split(['.', '!', ';', '?', '？', '\n']).any(|s| {
        if !assertion(s) || !names_entity(s, forms) {
            return false;
        }
        let tokens = fts::unicode61(s);
        tokens.iter().enumerate().any(|(i, t)| {
            if i == 0
                || i + 1 == tokens.len()
                || !matches!(
                    t.text.as_str(),
                    "in" | "on"
                        | "at"
                        | "inside"
                        | "under"
                        | "near"
                        | "behind"
                        | "beside"
                        | "above"
                        | "below"
                        | "beneath"
                        | "by"
                        | "within"
                        | "from"
                        | "outside"
                )
            {
                return false;
            }
            let tail = &tokens[i + 1..];
            let Some(first) = tail.iter().find(|t| !crate::model::feedback::STOP.contains(&t.text.as_str())) else {
                return false;
            };
            if first.text.starts_with(|c: char| c.is_ascii_digit())
                || matches!(
                    first.text.as_str(),
                    "noon" | "midnight" | "time" | "advance" | "progress" | "somewhere" | "morning" | "evening" | "night" | "afternoon"
                )
            {
                return false;
            }
            // A location can follow the object or contain it as a
            // qualified place name. An unqualified repeat adds no fact.
            let place = terms(&s[t.end..]);
            !place.is_subset(keys)
                && (!terms(&s[..t.start]).is_disjoint(keys)
                    || (!place.is_disjoint(keys) && s[first.start..].starts_with(char::is_uppercase)))
        })
    })
}

pub(super) fn select(
    txn: &dyn ReadTxn,
    privacy: &Privacy,
    query: &str,
    owner: NodeRid,
    names: &[String],
    rows: &[(Memory, f64)],
) -> Result<Option<Decision>, StoreError> {
    let Some(q) = request(query) else { return Ok(None) };
    // A detail or a long gist may not reach the output. Do not rely on
    // either for a derived link. Exclude typed state and duplicate notes.
    let facts: Vec<_> = rows
        .iter()
        .map(|(m, _)| m)
        .filter(|m| m.kind() == Kind::Fact && m.triple.is_none() && m.text.len() <= GIST_MAX)
        .collect();
    let ids: Vec<_> = facts.iter().map(|m| m.rid).collect();
    let mut mentions = txn.mentions_in(&ids)?;
    mentions.retain(|m| relational_mention(m) && !privacy.hides_node(m.node));
    let has = |id: MemRid, node: NodeRid| mentions.iter().any(|m| m.memory == id && m.node == node);
    let first = anchors(q.first, names);
    let mut asked = q.refers_back;
    let mut candidates = Vec::new();
    let mut ids = Vec::new();
    for anchor in facts.iter().filter(|m| has(m.rid, owner)) {
        let words = terms(&anchor.text);
        if words.is_disjoint(&first) || !assertion(&anchor.text) || !names_entity(&anchor.text, names) {
            continue;
        }
        let mut bridges: Vec<_> = mentions
            .iter()
            .filter(|m| m.memory == anchor.rid && m.node != owner)
            .map(|m| m.node)
            .collect();
        bridges.sort_unstable();
        bridges.dedup();
        if bridges.is_empty() || bridges.len() > 2 {
            continue;
        }
        ids.extend_from_slice(&bridges);
        candidates.push((anchor, words, bridges));
    }
    if ids.is_empty() {
        return Ok(asked.then_some(Decision::Abstain));
    }
    // At most two bridge nodes per eligible anchor, one batch read.
    ids.sort_unstable();
    ids.dedup();
    let nodes: std::collections::HashMap<_, Vec<_>> = txn
        .nodes(&ids)?
        .into_iter()
        .map(|node| (node.rid, std::iter::once(node.name).chain(node.aliases).collect()))
        .collect();
    let mut found = None;
    for (anchor, words, bridges) in candidates {
        for id in &bridges {
            let Some(forms) = nodes.get(id) else { continue };
            let explicit = names_entity(q.second, forms);
            if !explicit && (!q.refers_back || bridges.len() != 1) {
                continue;
            }
            asked = true;
            if !names_entity(&anchor.text, forms) {
                continue;
            }
            let mut keys = anchors(q.second, forms);
            keys.retain(|w| !words.contains(w));
            if let Some(head) = focus(q.second, &keys) {
                keys.retain(|w| *w == head);
            }
            if keys.is_empty() {
                continue;
            }
            for other in facts
                .iter()
                .filter(|m| m.rid != anchor.rid && m.text_hash != anchor.text_hash && has(m.rid, *id))
            {
                if !assertion(&other.text) || !located(&other.text, &keys, forms) {
                    continue;
                }
                let pair = [anchor.rid, other.rid];
                if found.is_some_and(|p| p != pair) {
                    return Ok(Some(Decision::Abstain));
                }
                found = Some(pair);
            }
        }
    }
    Ok(asked.then(|| found.map_or(Decision::Abstain, Decision::Linked)))
}
