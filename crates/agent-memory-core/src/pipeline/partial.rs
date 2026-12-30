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

use super::consolidate::{askable, may_replace, verdict, Verdict, LIKELY, SURE};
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

/// Relational words right before a coordinated pair (`between A and B`) that bind the two items
/// into one inseparable relation rather than independent list entries.
const RELATIONAL_LEADERS: &[&str] = &[
    "between",
    "among",
    "amongst",
    "both",
    "neither",
    "either",
    "compare",
    "compared",
    "comparing",
    "comparison",
    "difference",
    "differences",
    "versus",
    "vs",
];

/// Words that introduce the start of a coordinated list inside a single sentence (e.g.
/// `"sent to A and B"`, `"invite A, B, and C"`, `"stakeholders include A and B"`).
const LIST_INTRODUCERS: &[&str] = &[
    "to",
    "for",
    "with",
    "from",
    "by",
    "on",
    "in",
    "at",
    "into",
    "onto",
    "about",
    "include",
    "includes",
    "included",
    "including",
    "involve",
    "involves",
    "involved",
    "involving",
    "invite",
    "invites",
    "invited",
    "inviting",
    "send",
    "sent",
    "copy",
    "copied",
    "cc",
    "notify",
    "notified",
    "add",
    "added",
    "assign",
    "assigned",
    "cover",
    "covers",
    "covered",
    "contain",
    "contains",
    "list",
    "lists",
    "feature",
    "features",
    "mention",
    "mentions",
    "likes",
    "like",
    "loves",
    "love",
    "prefers",
    "prefer",
    "uses",
    "use",
    "needs",
    "need",
    "wants",
    "want",
    "are",
    "were",
    "is",
    "was",
    "has",
    "have",
    "had",
];

/// Words that begin a trailing clause/prepositional phrase after the last item of a coordinated
/// list (e.g. `"Invite Clara, Mateo, and Priya to the review."` -> suffix `" to the review."`).
const SUFFIX_BOUNDARIES: &[&str] = &[
    "to",
    "for",
    "with",
    "from",
    "by",
    "in",
    "on",
    "at",
    "about",
    "during",
    "before",
    "after",
    "until",
    "as",
    "is",
    "are",
    "was",
    "were",
    "will",
    "should",
    "shall",
    "can",
    "could",
    "must",
    "may",
    "might",
    "have",
    "has",
    "had",
    "that",
    "which",
    "who",
    "where",
    "when",
];

const DETERMINERS: &[&str] = &["the", "a", "an", "our", "my", "your", "their", "his", "her", "this", "that", "these", "those"];

/// Splits `text` into standalone parts (borrowed when unprojected, owned when a coordinated list
/// is expanded into single-item sentences).
///
/// 1. Sentences and line breaks via [`listen::parts`], then `;` / `；` within each sentence.
///    Pure header lines ending in `:` (with nothing after `:`) are dropped if `>= 2` real parts
///    remain.
/// 2. Only when step 1 yields a single piece, splits on `, ` if **every** resulting piece can
///    stand alone (at least two tokens, no relative/conjunction/preposition opener, and looks like
///    an independent assertion).
/// 3. Only when steps 1 and 2 yield a single piece, expands a coordinated list inside one sentence
///    (`"<prefix> A, B, and C <suffix>"` or `"<prefix> A and B <suffix>"`) into projected
///    single-item sentences (`"<prefix> A <suffix>"`, ...). Otherwise returns the original text.
pub(super) fn split_parts(text: &str) -> Vec<Cow<'_, str>> {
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
        return primary.into_iter().map(Cow::Borrowed).collect();
    }

    // Only attempt comma splitting when sentences + semicolons did not split the text.
    if let Some(items) = split_comma_list(trimmed) {
        return items.into_iter().map(Cow::Borrowed).collect();
    }

    // Expand a single-sentence coordinated list ("sent to A and B", "invite A, B, and C to X").
    if let Some(projected) = split_coordinated_list(trimmed) {
        return projected.into_iter().map(Cow::Owned).collect();
    }

    vec![Cow::Borrowed(trimmed)]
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

fn word_lower(tok: &str) -> String {
    tok.trim_matches(|c: char| !c.is_alphanumeric())
        .to_ascii_lowercase()
}

fn first_word_lower(s: &str) -> String {
    s.split_whitespace().next().map(word_lower).unwrap_or_default()
}

fn last_word_lower(s: &str) -> String {
    s.split_whitespace().last().map(word_lower).unwrap_or_default()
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
    let mut parts: Vec<&str> = text
        .split(", ")
        .map(|s| s.trim().trim_end_matches('.').trim())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() < 2 {
        return None;
    }
    // Allow an Oxford-comma final clause ("A runs v1, B runs v2, and C runs v3").
    if let Some(last) = parts.last_mut() {
        if let Some(rest) = last.strip_prefix("and ") {
            if looks_like_standalone_comma_item(rest) {
                *last = rest;
            }
        }
    }
    if parts.iter().all(|p| looks_like_standalone_comma_item(p)) {
        Some(parts)
    } else {
        None
    }
}

/// Splits the first segment of a coordinated list into `(prefix, first_item)`.
/// Preserves trailing whitespace on `prefix` when non-empty.
fn split_list_prefix(first_seg: &str) -> Option<(&str, &str)> {
    // Explicit colon header: "Stakeholders: Finance Lead" -> ("Stakeholders: ", "Finance Lead")
    if let Some(colon) = first_seg.rfind(':') {
        let after = first_seg[colon + 1..].trim();
        if !after.is_empty() && token_count(after) <= 6 {
            let prefix_end = first_seg.len() - first_seg[colon + 1..].trim_start().len();
            return Some((&first_seg[..prefix_end], after));
        }
    }

    // Collect `(byte_start, byte_end, word)` spans in `first_seg`.
    let mut words = Vec::new();
    let mut in_word = false;
    let mut start = 0;
    for (idx, ch) in first_seg.char_indices() {
        if ch.is_whitespace() {
            if in_word {
                words.push((start, idx, &first_seg[start..idx]));
                in_word = false;
            }
        } else if !in_word {
            start = idx;
            in_word = true;
        }
    }
    if in_word {
        words.push((start, first_seg.len(), &first_seg[start..]));
    }
    if words.is_empty() {
        return None;
    }

    // Scan from the right for the last list introducer leaving 1..=6 words for `first_item`.
    for i in (0..words.len()).rev() {
        let item_words = words.len() - 1 - i;
        if item_words == 0 {
            continue;
        }
        if item_words > 6 {
            break;
        }
        let w = word_lower(words[i].2);
        if RELATIONAL_LEADERS.contains(&w.as_str()) {
            return None;
        }
        if LIST_INTRODUCERS.contains(&w.as_str()) {
            let item_start = words[i + 1].0;
            return Some((&first_seg[..item_start], first_seg[item_start..].trim()));
        }
    }

    // Subject-position list ("Clara and Mateo are attending...") has an empty prefix.
    if words.len() <= 5 {
        let first = word_lower(words[0].2);
        if !RELATIONAL_LEADERS.contains(&first.as_str()) && !NON_STANDALONE_OPENERS.contains(&first.as_str()) {
            return Some(("", first_seg.trim()));
        }
    }
    None
}

/// Splits the last segment of a coordinated list into `(last_item, suffix)`.
/// Preserves leading whitespace on `suffix` when non-empty.
fn split_list_suffix(last_seg: &str) -> (&str, &str) {
    let mut words = Vec::new();
    let mut in_word = false;
    let mut start = 0;
    for (idx, ch) in last_seg.char_indices() {
        if ch.is_whitespace() {
            if in_word {
                words.push((start, idx, &last_seg[start..idx]));
                in_word = false;
            }
        } else if !in_word {
            start = idx;
            in_word = true;
        }
    }
    if in_word {
        words.push((start, last_seg.len(), &last_seg[start..]));
    }
    if words.len() < 2 {
        return (last_seg.trim(), "");
    }

    let first_is_det = DETERMINERS.contains(&word_lower(words[0].2).as_str());
    let min_item_words = if first_is_det { 2 } else { 1 };
    for &(w_start, _, tok) in words.iter().skip(min_item_words) {
        let w = word_lower(tok);
        if SUFFIX_BOUNDARIES.contains(&w.as_str()) {
            let item = last_seg[..w_start].trim_end();
            // Include the space before the boundary word in `suffix`.
            let suffix = &last_seg[item.len()..];
            return (item, suffix);
        }
    }
    (last_seg.trim(), "")
}

fn looks_like_list_item(s: &str) -> bool {
    let n = token_count(s);
    if !(1..=6).contains(&n) {
        return false;
    }
    let first = first_word_lower(s);
    !first.is_empty() && !NON_STANDALONE_OPENERS.contains(&first.as_str())
}

/// Expands a single-sentence coordinated list (`"<prefix> A, B, and C <suffix>"` or
/// `"<prefix> A and B <suffix>"`) into projected single-item sentences.
fn split_coordinated_list(text: &str) -> Option<Vec<String>> {
    let (body, punct) = match text.chars().last() {
        Some(c @ ('.' | '!' | '?')) => (&text[..text.len() - c.len_utf8()], &text[text.len() - c.len_utf8()..]),
        _ => (text, ""),
    };

    // Prefer ", and " (Oxford comma) before bare " and " or " & ".
    let (left, right, had_oxford) = if let Some(pos) = body.rfind(", and ") {
        (&body[..pos], &body[pos + 6..], true)
    } else if let Some(pos) = body.rfind(" and ") {
        (&body[..pos], &body[pos + 5..], false)
    } else if let Some(pos) = body.rfind(" & ") {
        (&body[..pos], &body[pos + 3..], false)
    } else {
        return None;
    };

    let mut left_parts: Vec<&str> = left.split(", ").map(str::trim).filter(|s| !s.is_empty()).collect();
    if left_parts.is_empty() {
        return None;
    }
    // If there are commas in `left` without an Oxford comma, check that middle items are short
    // list items (not a leading adverbial clause like "On Monday, Ana and Bob met").
    if !had_oxford && left_parts.len() == 2 && first_word_lower(left_parts[0]) != "" {
        let opener = first_word_lower(left_parts[0]);
        if NON_STANDALONE_OPENERS.contains(&opener.as_str()) {
            return None;
        }
    }

    let first_seg = left_parts.remove(0);
    let (prefix, first_item) = split_list_prefix(first_seg)?;
    let (last_item, suffix) = split_list_suffix(right.trim());

    // Must have sentence context on at least one side of the list.
    if prefix.is_empty() && suffix.is_empty() {
        return None;
    }
    // Reject relational leaders right before the list ("between A and B").
    if !prefix.is_empty() && RELATIONAL_LEADERS.contains(&last_word_lower(prefix).as_str()) {
        return None;
    }
    // Guard against compound predicates like "She works at Acme and lives in Porto." where
    // `prefix` ends with a preposition and `right` is a second verb phrase that triggered a
    // suffix split on a 1-word verb.
    if left_parts.is_empty() && !prefix.is_empty() && !suffix.is_empty() {
        let pre_last = last_word_lower(prefix);
        if matches!(pre_last.as_str(), "at" | "in" | "on") && !last_item.chars().next().is_some_and(char::is_uppercase) {
            return None;
        }
    }

    let mut items = Vec::with_capacity(left_parts.len() + 2);
    items.push(first_item);
    items.extend(left_parts);
    items.push(last_item);

    if items.len() < 2 || !items.iter().all(|item| looks_like_list_item(item)) {
        return None;
    }

    Some(
        items
            .into_iter()
            .map(|item| format!("{prefix}{item}{suffix}{punct}"))
            .collect(),
    )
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
        .map(|p| match older_speaker {
            Some(name) => Cow::Owned(format!("{name}: {p}")),
            None => Cow::Borrowed(p.as_ref()),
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
                let texts: Vec<&str> = ask_indices.iter().map(|&i| parts[i].as_ref()).collect();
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

    summarize(&replaced)
}

/// Compares `newer` against each standalone part of `older` using the curator alone, called only
/// after whole-memory `update` or `overtake` already decided `older` is over.
///
/// Makes zero model calls for ineligible or single-part memories.
pub(super) fn assess_curator(
    curator: &dyn MemoryCurator,
    newer: &Memory,
    older: &Memory,
    said_by: &SaidBy,
) -> Outcome {
    if !askable(newer, older) {
        return Outcome::Unchanged;
    }

    let parts = split_parts(&older.text);
    if parts.len() < 2 {
        return Outcome::Unchanged;
    }

    let differ = said_by.differ(newer, older);
    let news: Cow<'_, str> = if differ {
        said_by.voice(newer)
    } else {
        Cow::Borrowed(&newer.text)
    };
    let older_speaker = if differ { said_by.name(older.rid) } else { None };
    let older_voices: Vec<Cow<'_, str>> = parts
        .iter()
        .map(|p| match older_speaker {
            Some(name) => Cow::Owned(format!("{name}: {p}")),
            None => Cow::Borrowed(p.as_ref()),
        })
        .collect();

    let texts: Vec<&str> = older_voices.iter().map(|p| p.as_ref()).collect();
    let Ok(Some(odds)) = curator.outdated(&news, &texts) else {
        return Outcome::Unchanged;
    };
    if odds.len() != parts.len() {
        return Outcome::Unchanged;
    }

    let replaced: Vec<Option<f32>> = odds
        .into_iter()
        .map(|score| (score >= LIKELY).then_some(score))
        .collect();
    summarize(&replaced)
}

fn summarize(replaced: &[Option<f32>]) -> Outcome {
    let replaced_count = replaced.iter().filter(|r| r.is_some()).count();
    if replaced_count == 0 {
        return Outcome::Unchanged;
    }
    let max_conf = replaced.iter().flatten().copied().fold(0.0f32, f32::max);
    if replaced_count == replaced.len() {
        Outcome::Full(max_conf)
    } else {
        Outcome::Partial(max_conf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(text: &str) -> Vec<String> {
        split_parts(text).into_iter().map(Cow::into_owned).collect()
    }

    #[test]
    fn splits_sentences_semicolons_and_newlines() {
        assert_eq!(
            parts("Depot-1 runs v2.1.4. Depot-2 runs v2.1.4. Depot-3 runs v2.1.3."),
            vec!["Depot-1 runs v2.1.4.", "Depot-2 runs v2.1.4.", "Depot-3 runs v2.1.3."]
        );
        assert_eq!(
            parts("Depot-1: v2.1.4; Depot-2: v2.1.4; Depot-3: v2.1.3"),
            vec!["Depot-1: v2.1.4", "Depot-2: v2.1.4", "Depot-3: v2.1.3"]
        );
        assert_eq!(
            parts("Current versions:\nDepot-1 runs v2.1.4\nDepot-2 runs v2.1.4"),
            vec!["Depot-1 runs v2.1.4", "Depot-2 runs v2.1.4"]
        );
    }

    #[test]
    fn does_not_split_non_list_commas_or_relations() {
        assert_eq!(
            parts("Ana, who leads the team, lives in Porto."),
            vec!["Ana, who leads the team, lives in Porto."]
        );
        assert_eq!(
            parts("Depot-1, south gate, closes at nine."),
            vec!["Depot-1, south gate, closes at nine."]
        );
        assert_eq!(
            parts("On Monday, Ana moved to Porto."),
            vec!["On Monday, Ana moved to Porto."]
        );
        assert_eq!(
            parts("Ana works at Acme, which is in Porto."),
            vec!["Ana works at Acme, which is in Porto."]
        );
        assert_eq!(
            parts("The difference between Oslo and Turin is clear."),
            vec!["The difference between Oslo and Turin is clear."]
        );
        assert_eq!(
            parts("She works at Acme and lives in Porto."),
            vec!["She works at Acme and lives in Porto."]
        );
    }

    #[test]
    fn splits_standalone_comma_lists() {
        assert_eq!(
            parts("Depot-1 runs v2.1.4, Depot-2 runs v2.1.4, Depot-3 runs v2.1.3, Depot-4 runs v2.1.4."),
            vec![
                "Depot-1 runs v2.1.4",
                "Depot-2 runs v2.1.4",
                "Depot-3 runs v2.1.3",
                "Depot-4 runs v2.1.4"
            ]
        );
        assert_eq!(
            parts("EU-01: v2.1.4, EU-02: v2.1.4, EU-03: v2.1.3"),
            vec!["EU-01: v2.1.4", "EU-02: v2.1.4", "EU-03: v2.1.3"]
        );
        assert_eq!(
            parts("Depot-1 runs v2.1.4, Depot-2 runs v2.1.4, and Depot-3 runs v2.1.3."),
            vec!["Depot-1 runs v2.1.4", "Depot-2 runs v2.1.4", "Depot-3 runs v2.1.3"]
        );
    }

    #[test]
    fn splits_coordinated_lists_into_projected_sentences() {
        assert_eq!(
            parts("The brief should be sent to the Operations Lead and the Design Reviewer."),
            vec![
                "The brief should be sent to the Operations Lead.",
                "The brief should be sent to the Design Reviewer."
            ]
        );
        assert_eq!(
            parts("Invite Clara, Mateo, and Priya to the Friday review."),
            vec![
                "Invite Clara to the Friday review.",
                "Invite Mateo to the Friday review.",
                "Invite Priya to the Friday review."
            ]
        );
        assert_eq!(
            parts("Stakeholders: Finance Lead, Ops Manager, and Legal Counsel."),
            vec![
                "Stakeholders: Finance Lead.",
                "Stakeholders: Ops Manager.",
                "Stakeholders: Legal Counsel."
            ]
        );
        assert_eq!(
            parts("Clara and Mateo are on the release team."),
            vec![
                "Clara are on the release team.",
                "Mateo are on the release team."
            ]
        );
        assert_eq!(
            parts("She likes tea, coffee, and juice."),
            vec!["She likes tea.", "She likes coffee.", "She likes juice."]
        );
    }

    #[test]
    fn sentences_win_over_commas() {
        assert_eq!(
            parts("Ana, who leads the team, lives in Porto. Bob lives in Madrid."),
            vec!["Ana, who leads the team, lives in Porto.", "Bob lives in Madrid."]
        );
    }
}
