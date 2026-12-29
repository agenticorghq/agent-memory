//! A query describes what we need to prove. A rank or an empty result from a
//! particular generator must never change that requirement.

pub(in crate::read::recall) use crate::ports::QueryIntent as Intent;
use crate::text::fts;

/// The most words of a query without a question mark that still reads as a label.
const LABEL_WORDS: usize = 8;

/// Japanese, Chinese, Thai, Lao, Burmese and Khmer put no spaces between words, so a whole question
/// counts as one word.
fn unspaced(c: char) -> bool {
    matches!(c, '\u{0e00}'..='\u{0eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}' | '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}')
}

#[derive(Clone, Copy, Debug)]
pub(in crate::read::recall) struct Plan<'a> {
    pub query: &'a str,
    pub intent: Intent,
    /// Only the question mark was read so far. The verifier settles it together with the candidates.
    pub open: bool,
    /// The query has no mark, and this is why a verifier that can tell what it asks for did not. It
    /// isn't asked again in this call. `None` also without such a verifier: then the length counts.
    pub unread: Option<&'static str>,
}

impl<'a> Plan<'a> {
    /// `read` asks a model what a query without a question mark asks for. When it cannot tell (no
    /// verifier, no time), the length decides, which works the same in every language.
    pub(in crate::read::recall) fn compile(query: &'a str, read: impl FnOnce(&str) -> Option<Intent>) -> Self {
        let words = fts::unicode61(query).len().max(if query.contains(unspaced) { 2 } else { 0 });
        let body = query.trim().trim_end_matches(['?', '？', '؟', '.', '!']);
        let one = !body.contains(char::is_whitespace);
        let code = body.contains(['/', '\\', '_', '`', '=', '{', '}', ':']) || one && body.contains('-');
        let marked = query.trim_start().starts_with('¿') || query.trim_end().ends_with(['?', '？', '؟']);
        let intent = match words {
            // Paths and identifiers are looked up, not judged.
            _ if words == 0 || code && one => Intent::Browse,
            1 => Intent::Label,
            _ if marked => Intent::Question,
            _ => match read(query) {
                Some(Intent::Label) if code => Intent::Browse,
                Some(intent) => intent,
                None if !code && body.contains(['?', '？', '؟']) => Intent::Question,
                None if words <= LABEL_WORDS && !code => Intent::Label,
                None => Intent::Browse,
            },
        };
        Self {
            query,
            intent,
            open: marked && intent == Intent::Question,
            unread: None,
        }
    }

    pub(in crate::read::recall) fn question(self) -> bool {
        matches!(self.intent, Intent::Question | Intent::Comparison)
    }

    pub(super) fn factual(self) -> bool {
        self.intent != Intent::Browse
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn intent(query: &str, read: Option<Intent>) -> Intent {
        Plan::compile(query, |_| read).intent
    }

    #[test]
    fn the_model_decides_and_code_is_looked_up() {
        for read in [Intent::Browse, Intent::Label, Intent::Question, Intent::Comparison] {
            assert_eq!(intent("dónde vive Marcos", Some(read)), read);
            // The mark is enough to go on; the verifier settles the rest with the candidates.
            assert_eq!(intent("¿Dónde vive Marcos?", Some(read)), Intent::Question);
            assert_eq!(intent("kingfisher", Some(read)), Intent::Label);
            for code in ["src/lib.rs", "build-cache", "retry_limit", "std::env", ""] {
                assert_eq!(intent(code, Some(read)), Intent::Browse, "{code}");
            }
        }
        assert_eq!(intent("where is src/lib.rs", Some(Intent::Question)), Intent::Question);
        assert_eq!(intent("port = 8080", Some(Intent::Label)), Intent::Browse);
        // Without spaces a question is one token, and still a question.
        assert_eq!(intent("車庫の鍵はどこ", Some(Intent::Question)), Intent::Question);
        assert_eq!(intent("กุญแจอยู่ที่ไหน", Some(Intent::Question)), Intent::Question);
        assert!(Plan::compile("Dove abita Marco?", |_| None).open);
        assert!(!Plan::compile("dove abita Marco", |_| Some(Intent::Question)).open);
    }

    #[test]
    fn without_a_model_only_marks_and_length_count() {
        for (query, want) in [
            ("pine box", Intent::Label),
            ("caja?", Intent::Label),
            ("Where is the pine box?", Intent::Question),
            ("¿Dónde está la caja?", Intent::Question),
            ("Где коробка?", Intent::Question),
            ("箱はどこですか？", Intent::Question),
            ("松の箱", Intent::Label),
            ("Where is the pine box? I need it today.", Intent::Question),
            ("Refactor the login page, add tests and then open a pull request", Intent::Browse),
        ] {
            assert_eq!(intent(query, None), want, "{query}");
        }
    }
}
