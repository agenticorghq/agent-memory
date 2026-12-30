//! Cuts a memory into the parts that news can replace one by one: sentences, `;` clauses and
//! the items of a coordinated list. Also tells news that only adds from news that changes.

use std::borrow::Cow;

use crate::model::feedback::STOP;
use crate::pipeline::listen;

/// Clause openers that cannot begin an item of a list (relative pronouns, subordinators,
/// coordinating conjunctions, and leading prepositional phrases).
pub(super) const NON_STANDALONE_OPENERS: &[&str] = &[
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
pub(super) const RELATIONAL_LEADERS: &[&str] = &[
    "between",
    "entre",
    "zwischen",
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
    "to", "for", "with", "from", "by", "in", "on", "at", "about", "during", "before", "after", "until", "as", "is", "are", "was", "were",
    "will", "should", "shall", "can", "could", "must", "may", "might", "have", "has", "had", "that", "which", "who", "where", "when",
];

const DETERMINERS: &[&str] = &[
    "the", "a", "an", "our", "my", "your", "their", "his", "her", "this", "that", "these", "those",
];

/// Words that open a sentence which only says more about the one before it.
const LEANING: &[&str] = &[
    "he", "she", "it", "they", "his", "her", "its", "their", "this", "that", "these", "those",
];

/// Words of a lead-in or filler ("Oh, one more thing") beyond [`STOP`]: a sentence of nothing but
/// these states nothing that news could end.
#[rustfmt::skip]
pub(super) const FILLER: &[&str] = &[
    "actually", "ah", "alright", "also", "anyway", "anyways", "btw", "come", "d", "fyi", "great", "hello", "here", "hey",
    "hi", "hmm", "honestly", "i", "just", "listen", "ll", "look", "m", "me", "more", "my", "no", "note", "now", "oh", "ok",
    "okay", "one", "quick", "re", "right", "s", "so", "sure", "t", "thank", "thanks", "that", "thing", "things", "think",
    "this", "um", "update", "ve", "way", "well", "yeah", "yes", "you",
];

/// Verbs that put something next to what is known.
#[rustfmt::skip]
const ADDING: &[&str] = &[
    "add", "added", "bring", "cc", "copied", "copy", "enjoy", "enjoys", "include", "included", "invite", "invited", "like",
    "likes", "love", "loves", "notify", "send",
];

/// Words that take something away again, so that an addition is not all the news says.
#[rustfmt::skip]
const CHANGING: &[&str] = &[
    "anymore", "but", "cancel", "cancelled", "drop", "dropped", "instead", "longer", "never", "no", "not", "only", "rather",
    "remove", "removed", "replace", "replaced", "stop", "stopped",
];

/// Splits `text` into standalone parts (borrowed when unprojected, owned when a coordinated list
/// is expanded into single-item sentences).
///
/// 1. Sentences and line breaks via [`listen::parts`], then `;` / `；` within each sentence. Parts
///    that state nothing of their own (a lead-in, a filler, a header, "Her style is vivid") are
///    left out.
/// 2. Only when one part is left, expands a coordinated list inside it
///    (`"<prefix> A, B, and C <suffix>"` or `"<prefix> A and B <suffix>"`) into projected
///    single-item sentences (`"<prefix> A <suffix>"`, ...). Otherwise returns that part.
///
/// Known limit: whole statements joined by commas ("A runs v1, B runs v2, and C runs v3") are not
/// told apart, so such a memory stays whole.
pub(super) fn split_parts(text: &str) -> Vec<Cow<'_, str>> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    match statements(trimmed)[..] {
        [] => vec![Cow::Borrowed(trimmed)],
        [only] => match split_coordinated_list(only) {
            Some(items) => items.into_iter().map(Cow::Owned).collect(),
            None => vec![Cow::Borrowed(only)],
        },
        ref parts => parts.iter().copied().map(Cow::Borrowed).collect(),
    }
}

/// The sentences and `;` clauses of `text` that state something of their own.
pub(super) fn statements(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    for range in listen::parts(text) {
        let sent = text[range].trim();
        let semi: Vec<&str> = sent.split([';', '；']).map(str::trim).filter(|s| !s.is_empty()).collect();
        if semi.len() >= 2 && semi.iter().all(|s| token_count(s) >= 2) {
            parts.extend(semi);
        } else {
            parts.push(sent);
        }
    }
    parts.retain(|part| states_something(part));
    let mut first = true;
    parts.retain(|part| std::mem::take(&mut first) || !leans_back(part));
    parts
}

pub(super) fn leans_back(part: &str) -> bool {
    let first = part.split(|c: char| !c.is_alphanumeric()).find(|w| !w.is_empty());
    first.is_some_and(|w| LEANING.contains(&w.to_lowercase().as_str()))
}

/// Whether `part` says something of its own: not a question, a header, a lead-in or a filler.
pub(super) fn states_something(part: &str) -> bool {
    !part.trim_end().ends_with([':', '?', '？'])
        && part.split(|c: char| !c.is_alphanumeric()).any(|word| {
            let word = word.to_lowercase();
            !word.is_empty() && !STOP.contains(&word.as_str()) && !FILLER.contains(&word.as_str())
        })
}

/// Whether `news` only puts something next to what is known ("please also invite Nora"), so that
/// it ends nothing.
pub(in crate::pipeline) fn only_adds(news: &str) -> bool {
    let mut said = listen::parts(news)
        .into_iter()
        .map(|range| news[range].to_lowercase())
        .filter(|sentence| states_something(sentence))
        .peekable();
    said.peek().is_some() && said.all(|sentence| sentence_only_adds(&sentence))
}

fn sentence_only_adds(sentence: &str) -> bool {
    let words: Vec<&str> = sentence
        .split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '’'))
        .filter(|w| !w.is_empty())
        .collect();
    if words
        .iter()
        .any(|w| CHANGING.contains(w) || w.ends_with("n't") || w.ends_with("n’t"))
    {
        return false;
    }
    let adds = |w: &&str| ADDING.contains(w);
    let before = words
        .iter()
        .enumerate()
        .any(|(i, w)| matches!(*w, "also" | "additionally") && words[i + 1..].iter().take(2).any(adds));
    let after = matches!(words[..], [.., "too" | "also"] | [.., "as", "well"]) || words.windows(2).any(|w| w == ["in", "addition"]);
    before || (after && words.iter().any(adds))
}

/// Counts whitespace-delimited tokens that contain at least one alphanumeric character.
fn token_count(s: &str) -> usize {
    s.split_whitespace().filter(|tok| tok.chars().any(char::is_alphanumeric)).count()
}

fn word_lower(tok: &str) -> String {
    tok.trim_matches(|c: char| !c.is_alphanumeric()).to_ascii_lowercase()
}

fn first_word_lower(s: &str) -> String {
    s.split_whitespace().next().map(word_lower).unwrap_or_default()
}

fn last_word_lower(s: &str) -> String {
    s.split_whitespace().last().map(word_lower).unwrap_or_default()
}

/// `text` with what stands in brackets or quotes blanked out, byte for byte, so that no list is
/// cut there ("Nora Falk (Sales, North)").
pub(super) fn mask(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut closing = Vec::new();
    for c in text.chars() {
        if closing.last() == Some(&c) {
            closing.pop();
            if closing.is_empty() {
                out.push(c);
                continue;
            }
        } else if let Some(end) = match c {
            '(' => Some(')'),
            '[' => Some(']'),
            '"' => Some('"'),
            '“' => Some('”'),
            '«' => Some('»'),
            _ => None,
        } {
            closing.push(end);
            if closing.len() == 1 {
                out.push(c);
                continue;
            }
        }
        if closing.is_empty() {
            out.push(c);
        } else {
            out.extend(std::iter::repeat_n('x', c.len_utf8()));
        }
    }
    out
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
    !first.is_empty() && !NON_STANDALONE_OPENERS.contains(&first.as_str()) && states_something(s)
}

/// Expands a single-sentence coordinated list (`"<prefix> A, B, and C <suffix>"` or
/// `"<prefix> A and B <suffix>"`) into projected single-item sentences.
fn split_coordinated_list(text: &str) -> Option<Vec<String>> {
    // The list is found in the masked text and quoted from the original.
    let masked = mask(text);
    let original = |s: &str| {
        if s.is_empty() {
            return "";
        }
        let at = s.as_ptr() as usize - masked.as_ptr() as usize;
        &text[at..at + s.len()]
    };
    let (body, punct) = match masked.chars().last() {
        Some(c @ ('.' | '!' | '?')) => (&masked[..masked.len() - c.len_utf8()], &text[text.len() - c.len_utf8()..]),
        _ => (masked.as_str(), ""),
    };

    // Prefer ", and " (Oxford comma) before bare " and " or " & ".
    let (left, right, had_oxford) = if let Some(pos) = body.rfind(", and ") {
        (&body[..pos], &body[pos + 6..], true)
    } else if let Some(pos) = body.rfind(" and ") {
        (&body[..pos], &body[pos + 5..], false)
    } else {
        let pos = body.rfind(" & ")?;
        (&body[..pos], &body[pos + 3..], false)
    };

    let mut left_parts: Vec<&str> = left.split(", ").map(str::trim).filter(|s| !s.is_empty()).collect();
    if left_parts.is_empty() {
        return None;
    }
    // If there are commas in `left` without an Oxford comma, check that middle items are short
    // list items (not a leading adverbial clause like "On Monday, Ana and Bob met").
    if !had_oxford && left_parts.len() == 2 && NON_STANDALONE_OPENERS.contains(&first_word_lower(left_parts[0]).as_str()) {
        return None;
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
            .map(|item| format!("{}{}{}{punct}", original(prefix), original(item), original(suffix)))
            .collect(),
    )
}
