//! The token estimator, lexical terms and gist normalization.

use unicode_normalization::UnicodeNormalization;

/// `ceil(bytes / 3.5) + ceil(structural_chars / 2)` over `{ } [ ] < > : ; " \n` (recall §10):
/// conservative by design.
pub fn estimate_tokens(text: &str) -> u32 {
    let bytes = text.len() as u64;
    let structural = text
        .chars()
        .filter(|c| matches!(c, '{' | '}' | '[' | ']' | '<' | '>' | ':' | ';' | '"' | '\n'))
        .count() as u64;
    ((bytes * 2).div_ceil(7) + structural.div_ceil(2)) as u32
}

/// Lower-case alphanumeric terms (E0's lexical match for `list --text`; E1 brings BM25).
pub fn terms(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// NFKC, Unicode lower case, whitespace runs folded to one space, trimmed (ingestion §3.7).
pub fn normalize_gist(text: &str) -> String {
    let folded: String = text.nfkc().flat_map(char::to_lowercase).collect();
    folded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The 64-bit blake3 of the normalized gist (storage §7.4 `text_hash`).
pub fn text_hash(text: &str) -> u64 {
    let h = blake3::hash(normalize_gist(text).as_bytes());
    let mut b = [0u8; 8];
    b.copy_from_slice(&h.as_bytes()[..8]);
    u64::from_be_bytes(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimator_matches_the_fixture_notes() {
        // S2 notes: 395 bytes is 113 tokens, 401 is 115, 405 is 116 (text without structure).
        assert_eq!(estimate_tokens(&"a".repeat(395)), 113);
        assert_eq!(estimate_tokens(&"a".repeat(401)), 115);
        assert_eq!(estimate_tokens(&"a".repeat(405)), 116);
        assert_eq!(estimate_tokens("{}"), 2);
    }

    #[test]
    fn normalization() {
        assert_eq!(normalize_gist("  Hello\n\tWORLD  "), "hello world");
        assert_eq!(text_hash("Hello world"), text_hash("hello   WORLD"));
        assert_eq!(terms("quokka-gauge, Half_Even!"), vec!["quokka", "gauge", "half", "even"]);
    }
}
