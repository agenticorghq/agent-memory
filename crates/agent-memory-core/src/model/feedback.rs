//! F1: feedback marks ([plan](../../../../docs/plans/f1-feedback.md), recall §3.2).
//!
//! A harmful or irrelevant verdict leaves a **mark** on the memory: for questions like one query
//! (`query` scope, the question's content terms kept as 8-byte hashes, never the text) or for any
//! question. Recall multiplies a marked memory's score by `D`, the smallest `d` of the open marks
//! that apply, with `d = 1 − 0.5 · 2^(−age / 30 days)`: demoted, never hidden, fading with age. A
//! helpful verdict deletes the memory's marks. Pure functions; the ports store the rows.

use crate::storage::{MemRid, Millis};

/// The verdict a mark records (the wire's `UseVerdict` numbers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MarkVerdict {
    Harmful,
    Irrelevant,
}

impl MarkVerdict {
    pub fn to_i64(self) -> i64 {
        match self {
            MarkVerdict::Harmful => 2,
            MarkVerdict::Irrelevant => 3,
        }
    }

    pub fn from_i64(v: i64) -> Option<Self> {
        match v {
            2 => Some(MarkVerdict::Harmful),
            3 => Some(MarkVerdict::Irrelevant),
            _ => None,
        }
    }

    /// The word recall's text uses.
    pub fn word(self) -> &'static str {
        match self {
            MarkVerdict::Harmful => "misleading",
            MarkVerdict::Irrelevant => "not relevant",
        }
    }
}

/// One open mark on a memory. `terms` is empty for an `any` mark, and sorted and deduplicated for
/// a `query` mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedbackMark {
    pub memory: MemRid,
    pub verdict: MarkVerdict,
    /// `true`: applies to any question; `false`: to questions like the one `terms` came from.
    pub any: bool,
    pub terms: Vec<u64>,
    pub at: Millis,
}

/// The half-life of a mark's effect (30 days).
pub const HALF_LIFE_MS: f64 = 30.0 * 86_400_000.0;
/// A fresh mark's multiplier.
pub const FRESH: f64 = 0.5;
/// The Jaccard similarity of term sets at which a `query` mark applies.
pub const MATCH: f64 = 0.5;
/// Recall names a mark to the agent while its `d` is below this.
pub const SHOW_BELOW: f64 = 0.95;
/// The most bytes of a query a mark is computed from.
pub const MAX_QUERY_BYTES: usize = 1_000;

/// Words that carry no topic in a question: left out of a mark's terms (stemmed forms included).
pub(crate) const STOP: &[&str] = &[
    "a",
    "an",
    "the",
    "and",
    "or",
    "but",
    "if",
    "of",
    "to",
    "in",
    "on",
    "at",
    "for",
    "from",
    "by",
    "with",
    "about",
    "as",
    "into",
    "is",
    "are",
    "was",
    "were",
    "be",
    "been",
    "being",
    "am",
    "do",
    "doe",
    "does",
    "did",
    "done",
    "have",
    "ha",
    "has",
    "had",
    "it",
    "its",
    "this",
    "that",
    "these",
    "those",
    "there",
    "here",
    "i",
    "me",
    "my",
    "we",
    "our",
    "us",
    "you",
    "your",
    "he",
    "she",
    "him",
    "her",
    "they",
    "them",
    "their",
    "what",
    "which",
    "who",
    "whom",
    "whose",
    "when",
    "where",
    "why",
    "how",
    "can",
    "could",
    "should",
    "would",
    "will",
    "shall",
    "may",
    "might",
    "must",
    "not",
    "no",
    "yes",
    "so",
    "than",
    "then",
    "too",
    "very",
    "just",
    "any",
    "all",
    "some",
    "anyth",
    "anything",
    "someth",
    "something",
    "pleas",
    "please",
    "know",
    "tell",
];

/// The 8-byte hash of one normalised term (the first 8 bytes of its BLAKE3, little-endian).
pub fn term_hash(term: &str) -> u64 {
    let h = blake3::hash(term.as_bytes());
    let mut b = [0u8; 8];
    b.copy_from_slice(&h.as_bytes()[..8]);
    u64::from_le_bytes(b)
}

/// The content-term hashes of a question: the lexical engine's terms (folded, stemmed) without
/// stop words, from the first [`MAX_QUERY_BYTES`] bytes; sorted and deduplicated.
pub fn query_terms(query: &str) -> Vec<u64> {
    let mut cut = query.len().min(MAX_QUERY_BYTES);
    while !query.is_char_boundary(cut) {
        cut -= 1;
    }
    let mut out: Vec<u64> = crate::text::fts::terms(&query[..cut])
        .into_iter()
        .filter(|t| !STOP.contains(&t.as_str()))
        .map(|t| term_hash(&t))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The term hashes of names (a person's forms, for forgetting): every term of every form, stop
/// words included, so nothing that could carry a name stays behind.
pub fn name_terms(forms: &[String]) -> Vec<u64> {
    let mut out: Vec<u64> = forms
        .iter()
        .flat_map(|f| crate::text::fts::terms(f))
        .map(|t| term_hash(&t))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Jaccard similarity of two sorted, deduplicated sets.
pub fn jaccard(a: &[u64], b: &[u64]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let (mut i, mut j, mut both) = (0, 0, 0usize);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                both += 1;
                i += 1;
                j += 1;
            }
        }
    }
    both as f64 / (a.len() + b.len() - both) as f64
}

/// Whether a mark applies to a recall with these query terms at time `t` (a mark given after `t`,
/// an `as_of` recall's time, does not).
pub fn applies(m: &FeedbackMark, query: &[u64], t: Millis) -> bool {
    m.at <= t && (m.any || jaccard(&m.terms, query) >= MATCH)
}

/// `d` of one mark at time `t`: `1 − 0.5 · 2^(−age / 30 days)`.
pub fn mark_factor(m: &FeedbackMark, t: Millis) -> f64 {
    let age = (t - m.at).max(0) as f64;
    1.0 - FRESH * (-(age / HALF_LIFE_MS) * std::f64::consts::LN_2).exp()
}

/// `D` of a memory and the mark behind it: the smallest `d` of its marks that apply, or `(1.0,
/// None)`.
pub fn demotion<'a>(marks: impl IntoIterator<Item = &'a FeedbackMark>, query: &[u64], t: Millis) -> (f64, Option<&'a FeedbackMark>) {
    let mut best: (f64, Option<&FeedbackMark>) = (1.0, None);
    for m in marks {
        if applies(m, query, t) {
            let d = mark_factor(m, t);
            if d < best.0 {
                best = (d, Some(m));
            }
        }
    }
    best
}

/// The note a demoted memory's line in recall's text ends with.
pub fn note(m: &FeedbackMark) -> String {
    let day = day(m.at);
    if m.any {
        format!("[marked {} on {day} for any question]", m.verdict.word())
    } else {
        format!("[marked {} on {day} for a similar question]", m.verdict.word())
    }
}

/// `YYYY-MM-DD` (UTC) of an instant.
pub fn day(at: Millis) -> String {
    agent_memory_proto::time::format_day(at)
}

/// A mark's terms as stored: 8 bytes per hash, little-endian.
pub fn encode_terms(terms: &[u64]) -> Vec<u8> {
    terms.iter().flat_map(|t| t.to_le_bytes()).collect()
}

pub fn decode_terms(b: &[u8]) -> Vec<u64> {
    b.chunks_exact(8)
        .map(|c| u64::from_le_bytes(c.try_into().unwrap_or([0; 8])))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000;

    fn mark(any: bool, q: &str, at: Millis) -> FeedbackMark {
        FeedbackMark {
            memory: MemRid(1),
            verdict: MarkVerdict::Irrelevant,
            any,
            terms: if any { vec![] } else { query_terms(q) },
            at,
        }
    }

    #[test]
    fn rewordings_match_and_other_topics_do_not() {
        let m = mark(false, "How do we deploy the billing service?", 0);
        assert!(applies(&m, &query_terms("how is the billing service deployed"), DAY));
        assert!(applies(&m, &query_terms("Deploying billing service"), DAY));
        assert!(!applies(&m, &query_terms("what is the billing currency"), DAY));
        assert!(!applies(&m, &query_terms("who reviews frontend changes"), DAY));
    }

    #[test]
    fn any_applies_everywhere_but_not_before_it_was_given() {
        let m = mark(true, "", 10 * DAY);
        assert!(applies(&m, &query_terms("anything at all"), 11 * DAY));
        assert!(!applies(&m, &query_terms("anything at all"), 9 * DAY));
    }

    #[test]
    fn the_demotion_halves_then_fades() {
        let m = mark(true, "", 0);
        assert!((mark_factor(&m, 0) - 0.5).abs() < 1e-9);
        assert!((mark_factor(&m, 30 * DAY) - 0.75).abs() < 1e-9);
        assert!((mark_factor(&m, 90 * DAY) - 0.9375).abs() < 1e-9);
        let old = mark(true, "", -60 * DAY);
        let (d, by) = demotion([&m, &old], &[], 0);
        assert!(
            (d - 0.5).abs() < 1e-9 && by == Some(&m),
            "the strongest mark wins; marks do not compound"
        );
    }

    #[test]
    fn terms_round_trip_and_hold_no_text() {
        let t = query_terms("Where does Alice keep the deploy keys?");
        assert_eq!(decode_terms(&encode_terms(&t)), t);
        assert!(!t.is_empty() && t.windows(2).all(|w| w[0] < w[1]));
        assert!(
            name_terms(&["Alice".into()]).iter().all(|h| t.contains(h)),
            "a name's hash is findable for forgetting"
        );
    }

    #[test]
    fn notes_and_days() {
        assert_eq!(day(0), "1970-01-01");
        assert_eq!(day(1_797_033_600_000), "2026-12-12");
        let mut m = mark(false, "x", 1_797_033_600_000);
        assert_eq!(note(&m), "[marked not relevant on 2026-12-12 for a similar question]");
        m.any = true;
        m.verdict = MarkVerdict::Harmful;
        assert_eq!(note(&m), "[marked misleading on 2026-12-12 for any question]");
    }
}
