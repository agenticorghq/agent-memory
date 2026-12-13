//! Conservative support checks on the prompt-visible source. These checks locate a candidate
//! supporting span and detect common conflicts without trying to infer arbitrary entailment.

use std::collections::HashSet;
use std::ops::Range;

use crate::model::episode::EpisodeMessage;
// Keep plural normalization consistent with the search index.
use crate::text::fts::stem;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub seq: u32,
    pub bytes: Range<usize>,
    pub text: String,
}

fn tokens(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
}

fn salient(word: &str) -> bool {
    (word.chars().count() > 2 || word.bytes().any(|b| b.is_ascii_digit()))
        && !word.chars().all(char::is_numeric)
        && !attribution_word(word)
        && !matches!(
            word,
            "the"
                | "are"
                | "and"
                | "for"
                | "with"
                | "into"
                | "that"
                | "this"
                | "those"
                | "these"
                | "than"
                | "then"
                | "there"
                | "their"
                | "they"
                | "them"
                | "from"
                | "you"
                | "your"
                | "our"
                | "its"
                | "his"
                | "her"
                | "have"
                | "has"
                | "had"
                | "did"
                | "does"
                | "been"
                | "was"
                | "were"
                | "about"
                | "when"
                | "where"
                | "what"
                | "which"
                | "who"
                | "how"
                | "user"
                | "assistant"
                | "agent"
                | "person"
                | "yesterday"
                | "today"
                | "tomorrow"
                | "ago"
                | "not"
                | "never"
                | "might"
                | "plan"
                | "plans"
                | "planning"
                | "would"
                | "will"
                | "could"
                | "should"
        )
}

fn addresses_listener(text: &str) -> bool {
    tokens(text)
        .find(|w| matches!(w.as_str(), "you" | "your" | "yours" | "i" | "my" | "mine" | "we" | "our" | "ours"))
        .is_some_and(|w| matches!(w.as_str(), "you" | "your" | "yours"))
}

fn negated(text: &str) -> bool {
    tokens(&text.replace('’', "'")).any(|w| {
        matches!(
            w.as_str(),
            "not" | "never" | "no" | "isn" | "wasn" | "weren" | "don" | "doesn" | "didn" | "haven" | "hasn" | "hadn" | "won" | "cannot"
        )
    })
}

pub(super) fn tentative(text: &str) -> bool {
    let words: Vec<_> = tokens(text).collect();
    words.first().is_some_and(|w| matches!(w.as_str(), "if" | "unless" | "supposing"))
        || words.iter().any(|w| {
            matches!(
                w.as_str(),
                "might"
                    | "maybe"
                    | "perhaps"
                    | "tentative"
                    | "tentatively"
                    | "possibly"
                    | "considering"
                    | "hoping"
                    | "plan"
                    | "plans"
                    | "planning"
                    | "scheduled"
                    | "will"
            )
        })
        || words.windows(2).any(|w| {
            matches!(
                (w[0].as_str(), w[1].as_str()),
                ("i" | "we", "hope" | "wish") | ("hope", "to") | ("going", "to")
            )
        })
}

pub(super) fn asserted(text: &str) -> bool {
    !negated(text) && !tentative(text)
}

pub(super) fn correction(text: &str) -> bool {
    tokens(text).any(|word| {
        matches!(
            word.as_str(),
            "correction" | "incorrect" | "instead" | "replaced" | "changed" | "actually"
        )
    })
}

pub(super) fn supports_name(name: &str, spans: &[Span]) -> bool {
    let labels: Vec<_> = tokens(name)
        .filter(|word| !matches!(word.as_str(), "runtime" | "service" | "tool" | "system"))
        .collect();
    if labels.is_empty() || matches!(name.to_lowercase().as_str(), "user" | "assistant") {
        return true;
    }
    spans.iter().any(|span| {
        let source: HashSet<_> = tokens(&span.text).collect();
        labels.iter().all(|label| source.contains(label))
    })
}

fn attribution(text: &str) -> bool {
    tokens(text).any(|w| attribution_word(&w))
}

fn attribution_word(word: &str) -> bool {
    matches!(word, "said" | "says" | "claimed" | "reported" | "quoted" | "told" | "asked")
}

// A role prefix names whose assertion a memory describes. The word
// "agent" can also name a component, so allow explicit third-person
// references to that component in the source sentence.
fn attributed_role(text: &str) -> Option<&'static str> {
    let mut words = text.split_whitespace();
    let first = words.next()?;
    let subject = if first.eq_ignore_ascii_case("the") { words.next()? } else { first };
    match subject.trim_end_matches([',', ':']).to_ascii_lowercase().as_str() {
        "user" => Some("user"),
        "assistant" => Some("assistant"),
        "agent" => Some("agent"),
        _ => None,
    }
}

fn contains_quote(text: &str) -> bool {
    text.contains(['"', '“', '”', '‘', '’']) || text.contains(" '") || text.trim_start().starts_with('\'')
}

fn spans(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut start = 0;
    text.char_indices()
        .filter_map(move |(i, c)| {
            // Periods in numeric values, versions and timestamps stay inside the span.
            let boundary = matches!(c, '\n' | '!' | '?') || c == '.' && text[i + 1..].chars().next().is_none_or(char::is_whitespace);
            if boundary {
                let range = start..i + c.len_utf8();
                start = range.end;
                Some(range)
            } else {
                None
            }
        })
        .chain(std::iter::once_with(|| text.len()..text.len()))
        .scan(0, move |end, range| {
            let r = if range.is_empty() { *end..text.len() } else { range };
            *end = r.end;
            Some(r)
        })
        .filter(|r| !r.is_empty())
}

// A relative date in the conversation can become a calendar date in the
// extracted text. Neither the added calendar words nor the preposition
// provide lexical support for the assertion. V10 checks event dates
// separately. Keep names such as "June" outside calendar expressions.
fn claim_terms(text: &str) -> HashSet<String> {
    use crate::read::recall::temporal::month_of;
    let words: Vec<_> = tokens(text).collect();
    let number = |i| words.get(i).is_some_and(|w: &String| w.bytes().all(|b| b.is_ascii_digit()));
    let prep = |w: &str| matches!(w, "in" | "on" | "since" | "during" | "until" | "before" | "after" | "from" | "by");
    let mut terms = HashSet::new();
    for (i, word) in words.iter().enumerate() {
        if !salient(word) {
            continue;
        }
        let previous = i.checked_sub(1);
        let date = month_of(word).is_some() && (number(i + 1) || previous.is_some_and(|j| number(j) || prep(&words[j])));
        let prefix = prep(word) && (number(i + 1) || words.get(i + 1).and_then(|w| month_of(w)).is_some());
        if !date && !prefix {
            terms.insert(stem(word));
        }
    }
    terms
}

/// Find source sentences with content overlap and consistent speaker, quotation and polarity.
pub(super) fn support(text: &str, cited: &[&EpisodeMessage]) -> Vec<Span> {
    let claim = claim_terms(text);
    // A single anchor can identify a terse claim. Longer claims need corroborating
    // content in the same sentence, with repeated words counted once.
    let minimum_anchors = claim.len().div_ceil(2).max(1);
    let role = attributed_role(text);
    let (negative, uncertain, attributed) = (negated(text), tentative(text), attribution(text));
    let mut found = Vec::new();
    for message in cited {
        let direct = match role {
            Some("agent") => message.role.eq_ignore_ascii_case("assistant"),
            Some(role) => message.role.eq_ignore_ascii_case(role),
            None => true,
        };
        for bytes in spans(&message.text) {
            let source = &message.text[bytes.clone()];
            if !direct && !(role == Some("agent") && tokens(source).any(|w| w == "agent")) {
                continue;
            }
            if source.ends_with('?')
                || (role.is_some() && !attributed && addresses_listener(source))
                || (!negative && negated(source))
                || (!uncertain && tentative(source))
                || (!attributed && attribution(source) && contains_quote(source))
            {
                continue;
            }
            let mut matching = HashSet::new();
            let supported = tokens(source).filter(|w| salient(w)).any(|w| {
                if let Some(anchor) = claim.get(&stem(&w)) {
                    matching.insert(anchor);
                }
                matching.len() >= minimum_anchors
            });
            if supported {
                found.push(Span {
                    seq: message.seq,
                    bytes,
                    text: source.to_string(),
                });
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::enums::Trust;

    fn message(seq: u32, role: &str, text: &str) -> EpisodeMessage {
        EpisodeMessage {
            seq,
            role: role.into(),
            source: Trust::Person,
            name: None,
            text: text.into(),
            memories: vec![],
            injected: false,
        }
    }

    #[test]
    fn unrelated_questions_quoted_claims_negation_and_tentative_sources() {
        let find = |text: &str, source: &str| support(text, &[&message(2, "user", source)]);
        let text = "The user completed the migration.";
        for source in [
            "The meeting happened yesterday.",
            "Did you complete the migration?",
            "I didn't complete the migration.",
            "I might complete the migration.",
            r#"Alex said "I completed the migration.""#,
            "Alex said, 'I completed the migration.'",
        ] {
            assert!(find(text, source).is_empty(), "{source}");
        }
        let source = "São Paulo. I completed the migration.";
        let spans = find(text, source);
        let [span] = spans.as_slice() else { panic!("{spans:?}") };
        assert_eq!(span.seq, 2);
        assert_eq!(&source[span.bytes.clone()], " I completed the migration.");
        assert!(!find("The user might complete the migration.", "I might complete the migration.").is_empty());
        assert!(!find("The user didn't complete the migration.", "I didn't complete the migration.").is_empty());
    }

    #[test]
    fn longer_claims_require_distinct_content_in_one_sentence() {
        let source = message(3, "user", "The budget, budget, budget came yesterday. The library opens soon.");
        assert!(support("The user reported that the library budget funds renovations yesterday.", &[&source]).is_empty());

        let source = message(4, "user", "I kept the library budget for repairs.");
        assert_eq!(support("The user reserved the library budget for repairs.", &[&source]).len(), 1);

        let source = message(5, "user", "I opened Alder on 2025-03-10.");
        assert_eq!(support("The user launched Alder on 2025-03-10.", &[&source]).len(), 1);

        let source = message(6, "user", "I picked R2.");
        assert_eq!(support("The user chose R2.", &[&source]).len(), 1);
    }

    #[test]
    fn normalized_dates_neither_pad_nor_dilute_the_claim() {
        let source = message(5, "user", "I relocated to Bern last month.");
        let claim = "The user lives in Bern since March 2025.";
        assert_eq!(support(claim, &[&source]).len(), 1);
        let only_date = message(6, "user", "I played music since March 2025.");
        assert!(support(claim, &[&only_date]).is_empty());
        assert_eq!(claim_terms("June runs a club."), claim_terms("June runs a club after 2025-03-01."));
        assert!(claim_terms("June runs a club.").contains(&stem("june")));
    }

    #[test]
    fn second_person_and_hypothetical_sentences_do_not_establish_personal_facts() {
        let claim = "The user repaired the bridge.";
        for text in [
            "You repaired the bridge.",
            "If I repaired the bridge, the route would reopen.",
            "I hope you repaired the bridge.",
        ] {
            assert!(support(claim, &[&message(1, "user", text)]).is_empty(), "{text}");
        }
        let source = message(2, "user", "I repaired two bridges for you.");
        assert_eq!(support(claim, &[&source]).len(), 1);
        assert_eq!(
            support("The user maintains bridges.", &[&message(3, "user", "My job is bridge upkeep.")]).len(),
            1
        );
    }

    #[test]
    fn explicit_role_claims_require_evidence_from_that_role() {
        let assistant = message(1, "assistant", "I prefer concise reports. The dashboard uses SQLite.");
        let user = message(2, "user", "I prefer concise reports. The agent runtime uses Rust.");
        let claim = "The user prefers concise reports.";
        assert!(support(claim, &[&assistant]).is_empty());
        let found = support(claim, &[&assistant, &user]);
        assert_eq!(found.iter().map(|span| span.seq).collect::<Vec<_>>(), vec![2]);

        assert!(support("User: I prefer concise reports.", &[&assistant]).is_empty());
        assert!(support(
            "The agent runs a neighborhood book club.",
            &[&message(3, "user", "I run a neighborhood book club.")]
        )
        .is_empty());
        let claim = "The agent prefers concise reports.";
        assert!(support(claim, &[&user]).is_empty());
        assert_eq!(support(claim, &[&assistant]).len(), 1);
        assert_eq!(support("The dashboard uses SQLite.", &[&assistant]).len(), 1);
        assert_eq!(support("The agent runtime uses Rust.", &[&user]).len(), 1);
    }
}
