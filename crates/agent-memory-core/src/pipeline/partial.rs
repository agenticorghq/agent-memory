//! Partial updates to multi-part memories (T-A1459).
//!
//! A single memory often records several independent facts (for example, the running versions of
//! several services). When a later memory updates only one part, whole-memory comparison can only
//! close the entire older memory (losing the unchanged parts) or flag a conflict (leaving Recall
//! ambiguous).
//!
//! To avoid extra model work, parts are compared **only** when the whole-memory comparison already
//! says the two memories disagree (`Verdict::Contradicts`) or that the older one is over
//! (`Verdict::Replaces`). Splitting prefers sentences and `;`, and only splits on `, ` when every
//! resulting piece can stand alone. When in doubt, the memory stays as it is today.
//!
//! When some (but not all) parts are replaced, consolidation keeps `older.valid_to` open and
//! records a `LinkType::Supersedes(newer -> older)` edge. Recall uses that edge to put `newer`
//! first when both match a question about the changed part, while unchanged parts stay answered by
//! `older`.

use std::borrow::Cow;

use crate::ports::{MemoryCurator, Verifier};
use crate::read::said_by::SaidBy;
use crate::storage::Memory;

use super::consolidate::{may_replace, verdict, Verdict, LIKELY, SURE};
use super::listen;

/// Result of comparing a newer memory against the standalone parts of an older multi-part memory.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Outcome {
    /// Leave the whole-memory verdict unchanged (not multi-part, ineligible, or no part replaced).
    Unchanged,
    /// Every standalone part of `older` is replaced by `newer`: close `older.valid_to`.
    Full(f32),
    /// Some (`1..N-1`) parts of `older` are replaced by `newer`: keep `older.valid_to` open,
    /// drop any `Contradicts` edge, and record `LinkType::Supersedes(newer -> older)`.
    Partial(f32),
}

/// Clause openers that cannot begin a standalone comma-separated item (relative pronouns,
/// subordinators, coordinating conjunctions, and leading prepositional phrases).
const NON_STANDALONE_OPENERS: &[&str] = &[
    "who",
    "whom",
    "whose",
    "which",
    "that",
    "where",
    "when",
    "while",
    "although",
    "though",
    "because",
    "since",
    "unless",
    "until",
    "if",
    "as",
    "than",
    "whether",
    "but",
    "or",
    "nor",
    "yet",
    "so",
    "for",
    "and",
    "not",
    "including",
    "except",
    "especially",
    "such",
    "in",
    "on",
    "at",
    "by",
    "from",
    "to",
    "with",
    "without",
    "after",
    "before",
    "during",
    "under",
    "over",
    "between",
    "through",
    "about",
    "into",
    "onto",
    "upon",
];

/// Splits `text` into standalone parts.
///
/// 1. Sentences and line breaks via [`listen::parts`], then `;` / `；` within each sentence.
///    Pure header lines ending in `:` (with nothing after `:`) are dropped if `>= 2` real parts
///    remain.
/// 2. Only when step 1 yields a single piece, splits on `, ` if **every** resulting piece can
///    stand alone (at least two tokens, no relative/conjunction/preposition opener, and looks like
///    an independent assertion). Otherwise returns the original text unsplit.
pub(super) fn split_parts(text: &str) -> Vec<&str> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut primary = Vec::new();
    for range in listen::parts(trimmed) {
        let sent = trimmed[range].trim();
        if sent.is_empty() {
            continue;
        }
        let semi: Vec<&str> = sent
            .split([';', '；'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if semi.len() >= 2 && semi.iter().all(|s| token_count(s) >= 2) {
            primary.extend(semi);
        } else {
            primary.push(sent);
        }
    }

    // Drop pure header lines like "Current versions:" when at least two content parts remain.
    if primary.len() >= 3 {
        let content: Vec<&str> = primary.iter().copied().filter(|s| !is_header_line(s)).collect();
        if content.len() >= 2 {
            primary = content;
        }
    }

    if primary.len() >= 2 {
        return primary;
    }

    // Only attempt comma splitting when sentences + semicolons did not split the text.
    if let Some(items) = split_comma_list(trimmed) {
        return items;
    }

    vec![trimmed]
}

fn is_header_line(s: &str) -> bool {
    let t = s.trim();
    t.ends_with(':') && token_count(t) <= 6
}

/// Counts whitespace-delimited tokens that contain at least one alphanumeric character.
fn token_count(s: &str) -> usize {
    s.split_whitespace()
        .filter(|tok| tok.chars().any(char::is_alphanumeric))
        .count()
}

fn first_word_lower(s: &str) -> String {
    s.split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_ascii_lowercase()
}

fn looks_like_standalone_comma_item(s: &str) -> bool {
    let tokens = token_count(s);
    if tokens < 2 {
        return false;
    }
    let first = first_word_lower(s);
    if first.is_empty() || NON_STANDALONE_OPENERS.contains(&first.as_str()) {
        return false;
    }
    // Two-token items must carry a value separator (`:`, `=`) or a digit (e.g. "EU-01 v2.1.4").
    // Longer items (>= 3 tokens, e.g. "Ana lives in Porto") can stand alone without digits.
    tokens >= 3 || s.contains(':') || s.contains('=') || s.chars().any(|c| c.is_ascii_digit())
}

fn split_comma_list(text: &str) -> Option<Vec<&str>> {
    if !text.contains(", ") {
        return None;
    }
    let parts: Vec<&str> = text
        .split(", ")
        .map(|s| s.trim().trim_end_matches('.').trim())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() < 2 {
        return None;
    }
    if parts.iter().all(|p| looks_like_standalone_comma_item(p)) {
        Some(parts)
    } else {
        None
    }
}

/// Compares `newer` against each standalone part of `older` when the whole-memory `verdict`
/// already says they disagree (`Contradicts`) or that `older` is over (`Replaces`).
///
/// Makes zero model calls for any other verdict, ineligible pairs, or single-part memories.
pub(super) fn assess(
    verifier: &dyn Verifier,
    curator: Option<&dyn MemoryCurator>,
    newer: &Memory,
    older: &Memory,
    whole: Verdict,
    said_by: &SaidBy,
) -> Outcome {
    if !matches!(whole, Verdict::Replaces(_) | Verdict::Contradicts(_)) {
        return Outcome::Unchanged;
    }
    if !may_replace(newer, older) {
        return Outcome::Unchanged;
    }

    let parts = split_parts(&older.text);
    if parts.len() < 2 {
        return Outcome::Unchanged;
    }

    // Preserve speaker framing when two different people spoke, matching `consolidate::matches`.
    let differ = said_by.differ(newer, older);
    let newer_voice: Cow<'_, str> = if differ {
        said_by.voice(newer)
    } else {
        Cow::Borrowed(&newer.text)
    };
    let older_speaker = if differ { said_by.name(older.rid) } else { None };
    let older_voices: Vec<Cow<'_, str>> = parts
        .iter()
        .map(|&p| match older_speaker {
            Some(name) => Cow::Owned(format!("{name}: {p}")),
            None => Cow::Borrowed(p),
        })
        .collect();

    let pairs: Vec<(&str, &str)> = older_voices
        .iter()
        .map(|p| (newer_voice.as_ref(), p.as_ref()))
        .collect();
    let Ok(Some(relations)) = verifier.relate(&pairs) else {
        return Outcome::Unchanged;
    };
    if relations.len() != parts.len() {
        return Outcome::Unchanged;
    }

    let mut replaced: Vec<Option<f32>> = vec![None; parts.len()];
    let mut disputed: Vec<usize> = Vec::new();
    for (idx, rel) in relations.iter().enumerate() {
        match verdict(rel, newer, older) {
            Verdict::Replaces(conf) => replaced[idx] = Some(conf),
            Verdict::Contradicts(conf) if conf >= SURE => disputed.push(idx),
            _ => {}
        }
    }

    // Ask the curator once (batched) for any part where the verifier is SURE they disagree,
    // matching `consolidate::update`'s one-voice and short-quote guards.
    let newer_short = !newer.has_detail && newer.text.chars().count() <= listen::MAX_QUOTE_CHARS;
    if !disputed.is_empty() && newer_short && !older.has_detail && said_by.one_voice(newer, older) {
        if let Some(c) = curator {
            let ask_indices: Vec<usize> = disputed
                .into_iter()
                .filter(|&i| parts[i].chars().count() <= listen::MAX_QUOTE_CHARS)
                .collect();
            if !ask_indices.is_empty() {
                let texts: Vec<&str> = ask_indices.iter().map(|&i| parts[i]).collect();
                if let Ok(Some(odds)) = c.outdated(&newer.text, &texts) {
                    for (idx, score) in ask_indices.into_iter().zip(odds) {
                        if score >= LIKELY {
                            replaced[idx] = Some(score);
                        }
                    }
                }
            }
        }
    }

    let replaced_count = replaced.iter().filter(|r| r.is_some()).count();
    if replaced_count == 0 {
        return Outcome::Unchanged;
    }
    let max_conf = replaced.into_iter().flatten().fold(0.0f32, f32::max);
    if replaced_count == parts.len() {
        Outcome::Full(max_conf)
    } else {
        Outcome::Partial(max_conf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_sentences_semicolons_and_newlines() {
        assert_eq!(
            split_parts("Depot-1 runs v2.1.4. Depot-2 runs v2.1.4. Depot-3 runs v2.1.3."),
            vec!["Depot-1 runs v2.1.4.", "Depot-2 runs v2.1.4.", "Depot-3 runs v2.1.3."]
        );
        assert_eq!(
            split_parts("Depot-1: v2.1.4; Depot-2: v2.1.4; Depot-3: v2.1.3"),
            vec!["Depot-1: v2.1.4", "Depot-2: v2.1.4", "Depot-3: v2.1.3"]
        );
        assert_eq!(
            split_parts("Current versions:\nDepot-1 runs v2.1.4\nDepot-2 runs v2.1.4"),
            vec!["Depot-1 runs v2.1.4", "Depot-2 runs v2.1.4"]
        );
    }

    #[test]
    fn does_not_split_non_list_commas() {
        assert_eq!(
            split_parts("Ana, who leads the team, lives in Porto."),
            vec!["Ana, who leads the team, lives in Porto."]
        );
        assert_eq!(
            split_parts("Depot-1, south gate, closes at nine."),
            vec!["Depot-1, south gate, closes at nine."]
        );
        assert_eq!(
            split_parts("On Monday, Ana moved to Porto."),
            vec!["On Monday, Ana moved to Porto."]
        );
        assert_eq!(
            split_parts("She likes tea, coffee, and juice."),
            vec!["She likes tea, coffee, and juice."]
        );
        assert_eq!(
            split_parts("Ana works at Acme, which is in Porto."),
            vec!["Ana works at Acme, which is in Porto."]
        );
    }

    #[test]
    fn splits_standalone_comma_lists() {
        assert_eq!(
            split_parts("Depot-1 runs v2.1.4, Depot-2 runs v2.1.4, Depot-3 runs v2.1.3, Depot-4 runs v2.1.4."),
            vec![
                "Depot-1 runs v2.1.4",
                "Depot-2 runs v2.1.4",
                "Depot-3 runs v2.1.3",
                "Depot-4 runs v2.1.4"
            ]
        );
        assert_eq!(
            split_parts("EU-01: v2.1.4, EU-02: v2.1.4, EU-03: v2.1.3"),
            vec!["EU-01: v2.1.4", "EU-02: v2.1.4", "EU-03: v2.1.3"]
        );
    }

    #[test]
    fn sentences_win_over_commas() {
        assert_eq!(
            split_parts("Ana, who leads the team, lives in Porto. Bob lives in Madrid."),
            vec!["Ana, who leads the team, lives in Porto.", "Bob lives in Madrid."]
        );
    }
}
