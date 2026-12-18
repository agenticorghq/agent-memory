//! The episode generator `E` (recall §3.1, §10): the query's terms against the messages of
//! captured episodes, messages authored by a seed person or agent boosted ×1.5, the 10 best, kept
//! apart from the fusion: the packer gives them their own share of the budget (at most 20 % of
//! what the never-dropped parts leave, at most 3 snippets of at most 300 bytes) as EVIDENCE.

use std::collections::BTreeMap;

use agent_memory_proto::time::{format_day, ms_timestamp};
use agent_memory_proto::v1 as wire;

use crate::read::lexical::{query_terms, Term};
use crate::read::{privacy::Privacy, trace};
use crate::sanitize::for_render;
use crate::storage::*;

/// Hits the generator keeps.
pub const GENERATOR: u32 = 10;
/// Snippets packed, and the bytes of one.
pub const MAX_SNIPPETS: usize = 3;
pub const SNIPPET_BYTES: usize = 300;
/// The share of the remaining budget EVIDENCE may take.
pub const BUDGET_SHARE: f64 = 0.2;

/// One message found, ready to render.
#[derive(Debug, Clone, PartialEq)]
pub struct Snippet {
    pub hit: EpisodeHit,
    pub author_ref: Option<String>,
    pub author_name: Option<String>,
    /// At most [`SNIPPET_BYTES`] around the best match.
    pub text: String,
}

impl Snippet {
    /// `- e-1c2d3e4f5a 2026-11-21 Alice_Martin: "never deploy billing on Fridays"`.
    pub fn line(&self) -> String {
        let who = self
            .author_name
            .as_deref()
            .map(|n| format!(" {}", for_render(n)))
            .unwrap_or_default();
        format!(
            "- {} {}{who}: \"{}\"",
            self.hit.episode_ref,
            format_day(self.hit.at),
            for_render(&self.text).replace('"', "'")
        )
    }

    pub fn to_wire(&self) -> wire::EvidenceSnippet {
        wire::EvidenceSnippet {
            episode: self.hit.episode_ref.clone(),
            seq: self.hit.seq,
            author: self.author_ref.clone(),
            at: Some(ms_timestamp(self.hit.at)),
            score: self.hit.score as f32,
            text: self.text.clone(),
        }
    }
}

/// At most `max` bytes of `text` around the first query term it contains, on character
/// boundaries, with `...` where it is cut.
pub fn snippet_of(text: &str, terms: &[Term], max: usize) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.len() <= max {
        return flat;
    }
    let lower = flat.to_lowercase();
    let at = terms
        .iter()
        .filter_map(|t| lower.find(&t.token.to_lowercase()))
        .min()
        .filter(|i| flat.is_char_boundary(*i))
        .unwrap_or(0);
    let mut start = at.saturating_sub(max / 3);
    while !flat.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (start + max).min(flat.len());
    while !flat.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{}{}{}",
        if start > 0 { "..." } else { "" },
        &flat[start..end],
        if end < flat.len() { "..." } else { "" }
    )
}

/// The generator: up to [`GENERATOR`] snippets, best first. `seeds` are the nodes whose messages
/// are boosted (explicit, spotted and touched entities).
pub fn generate(
    txn: &dyn ReadTxn,
    query: &str,
    seeds: &[NodeRid],
    scope: EpisodeEvidenceScope,
    privacy: &Privacy,
) -> Result<(Vec<Snippet>, bool), StoreError> {
    let (snippets, exhausted, _) = with_speakers(txn, query, seeds, scope, privacy)?;
    Ok((snippets, exhausted))
}

/// Aligned with generator order until the verifier selects its witnesses.
/// A declared role does not authenticate a person. Keep role hints private.
#[derive(Default)]
pub(super) struct Speakers {
    pub first_person: [bool; GENERATOR as usize],
    pub reviewable: [bool; GENERATOR as usize],
}

pub(super) fn with_speakers(
    txn: &dyn ReadTxn,
    query: &str,
    seeds: &[NodeRid],
    scope: EpisodeEvidenceScope,
    privacy: &Privacy,
) -> Result<(Vec<Snippet>, bool, Speakers), StoreError> {
    let mut users = Speakers::default();
    let terms = query_terms(query);
    if terms.is_empty() {
        return Ok((vec![], false, users));
    }
    let q = LexQuery {
        index: LexIndex::Memories,
        terms: terms.iter().map(|t| t.token.clone()).collect(),
        shape: LexShape::Ranked,
        exclude_rules: true,
    };
    let window = if privacy.is_empty() { GENERATOR } else { GENERATOR * 8 };
    let (candidates, exhausted) = txn.lexical_episode_evidence(&q, seeds, window, scope)?;
    let filled_window = candidates.len() == window as usize;
    let mut episodes = BTreeMap::new();
    let mut hits = Vec::new();
    for mut hit in candidates {
        let payload = match episodes.entry(hit.episode) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let mut payload = trace::eligible_episode(txn, hit.episode, scope)?;
                if let Some((_, messages)) = &mut payload {
                    let hidden = privacy.hidden_episode_messages(txn, hit.episode, messages)?;
                    messages.retain(|m| scope.admits_message(m) && !hidden.contains(&m.seq));
                }
                entry.insert(payload)
            }
        };
        let Some((ep, messages)) = payload else {
            continue;
        };
        let Some(message) = messages.iter().find(|m| m.seq == hit.seq) else {
            continue;
        };
        if hit.author.is_some_and(|node| privacy.hides_node(node)) {
            continue;
        }
        hit.episode_ref.clone_from(&ep.r#ref);
        hit.at = ep.occurred_at;
        hit.text.clone_from(&message.text);
        let user = message.role == "user" && message.source != crate::model::enums::Trust::External;
        users.first_person[hits.len()] = user && hit.author.is_none();
        // A permitted tool result can support a lookup. It cannot
        // speak for a user, even when it contains first-person text.
        users.reviewable[hits.len()] = user || (message.role == "tool" && hit.author.is_none());
        hits.push(hit);
        if hits.len() == GENERATOR as usize {
            break;
        }
    }
    let exhausted = (exhausted || filled_window) && hits.len() < GENERATOR as usize;
    let mut authors: Vec<NodeRid> = hits.iter().filter_map(|h| h.author).collect();
    authors.sort();
    authors.dedup();
    let nodes = txn.nodes(&authors)?;
    let snippets = hits
        .into_iter()
        .map(|hit| {
            let node = hit.author.and_then(|a| {
                nodes
                    .iter()
                    .find(|n| n.rid == a && n.created_at <= scope.effective_at && !privacy.hides_text(&n.name))
            });
            Snippet {
                author_ref: node.map(|n| n.r#ref.clone()),
                author_name: node.map(|n| n.name.clone()),
                text: snippet_of(&hit.text, &terms, SNIPPET_BYTES),
                hit,
            }
        })
        .collect();
    Ok((snippets, exhausted, users))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snippet_is_cut_around_the_first_match_on_character_boundaries() {
        let text = format!("{} the canary failed on friday {}", "é".repeat(200), "ü".repeat(200));
        let terms = query_terms("canary");
        let s = snippet_of(&text, &terms, SNIPPET_BYTES);
        assert!(s.len() <= SNIPPET_BYTES + 6, "{}", s.len());
        assert!(s.contains("canary") && s.starts_with("...") && s.ends_with("..."));
        assert_eq!(snippet_of("short  text\nhere", &terms, SNIPPET_BYTES), "short text here");
    }
}
