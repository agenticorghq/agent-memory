//! A query describes what we need to prove. A rank or an empty result from a
//! particular generator must never change that requirement.

use crate::text::fts;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::read::recall) enum Intent {
    Browse,
    Label,
    Question,
    Comparison,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::read::recall) struct Plan<'a> {
    pub query: &'a str,
    pub intent: Intent,
}

impl<'a> Plan<'a> {
    pub(in crate::read::recall) fn compile(query: &'a str) -> Self {
        let tokens = fts::unicode61(query);
        let mut words = tokens.iter().map(|t| t.text.as_str());
        let first = words.next().unwrap_or_default();
        let initial = if first == "please" {
            words.next().unwrap_or_default()
        } else {
            first
        };
        let mut time = false;
        let mut wh = false;
        let mut comparison = false;
        for token in &tokens {
            let word = token.text.as_str();
            wh |= matches!(word, "who" | "what" | "which" | "where" | "when" | "how" | "whose" | "why" | "whom");
            comparison |= matches!(
                word,
                "between" | "interval" | "elapsed" | "chronological" | "earlier" | "later" | "sequence"
            );
            time |= matches!(
                word,
                "days" | "order" | "first" | "yesterday" | "today" | "tomorrow" | "when" | "date"
            );
        }
        comparison |= tokens
            .windows(2)
            .any(|w| (w[0].text == "came" && w[1].text == "first") || (w[0].text == "happened" && w[1].text == "first"))
            || tokens.windows(3).any(|w| {
                matches!(
                    (w[0].text.as_str(), w[1].text.as_str(), w[2].text.as_str()),
                    ("before", "or", "after") | ("after", "or", "before")
                )
            });
        let auxiliary = matches!(
            initial,
            "can"
                | "could"
                | "would"
                | "will"
                | "should"
                | "may"
                | "has"
                | "have"
                | "had"
                | "did"
                | "does"
                | "do"
                | "am"
                | "is"
                | "are"
                | "was"
                | "were"
        );
        // Bare labels keep the same obligations with or without a terminal
        // mark. A full inverted question can omit the mark entirely.
        let body = query.trim().trim_end_matches(['?', '？', '.', '!']).trim_end();
        let literal = body.contains(['/', '\\', '_', '`', '=', '{', '}', ':']) || body.contains('-') && !body.contains(char::is_whitespace);
        let task = matches!(
            initial,
            "search" | "list" | "show" | "browse" | "summarize" | "review" | "explore" | "find"
        );
        let question = tokens.len() > 1 && (wh || auxiliary || !task && tokens.len() > 8 && query.trim_end().ends_with(['?', '？']));
        // A request for instructions asks for relevant procedures. A
        // memory about a previous attempt or a person's preference is
        // still a factual question, even with the same opening word.
        let procedural = initial == "how"
            && match words.next() {
                Some("to") => true,
                Some("do" | "can" | "should") => matches!(words.next(), Some("we" | "i")),
                _ => false,
            }
            && !tokens
                .iter()
                .any(|t| matches!(t.text.as_str(), "prefer" | "like" | "feel" | "usually" | "normally" | "always"));
        let order_cmd = matches!(
            initial,
            "put" | "place" | "order" | "arrange" | "sort" | "sequence" | "list" | "show" | "give"
        ) && (comparison
            || tokens.windows(2).any(|w| w[0].text == "in" && w[1].text == "order")
            || tokens
                .windows(3)
                .any(|w| w[0].text == "in" && matches!(w[1].text.as_str(), "chronological" | "date" | "time") && w[2].text == "order")
            || tokens
                .windows(2)
                .any(|w| w[0].text == "by" && matches!(w[1].text.as_str(), "date" | "time"))
            || tokens.windows(2).any(|w| w[0].text == "order" && w[1].text == "of"));
        let intent = if (question && comparison) || order_cmd {
            Intent::Comparison
        } else if procedural && !time {
            Intent::Browse
        } else if question {
            Intent::Question
        } else if (1..=8).contains(&tokens.len()) && !literal && !task {
            Intent::Label
        } else {
            Intent::Browse
        };
        Self { query, intent }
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

    #[test]
    fn intent_is_independent_of_terminal_punctuation() {
        for end in ["", "?", ".", "？", "  "] {
            for (question, intent) in [
                ("pine box", Intent::Label),
                ("Where is the pine box", Intent::Question),
                ("was our cupboard moved", Intent::Question),
                ("During the visit, who arrived earlier", Intent::Comparison),
                ("show all our recent letters", Intent::Browse),
                ("how to adjust a cabinet door", Intent::Browse),
                ("how do we rotate a certificate", Intent::Browse),
                ("how did we rotate the certificate", Intent::Question),
                ("how do I prefer to travel", Intent::Question),
                ("build-cache", Intent::Browse),
                ("src/lib.rs", Intent::Browse),
            ] {
                assert_eq!(Plan::compile(&format!("{question}{end}")).intent, intent);
            }
        }
    }
}
