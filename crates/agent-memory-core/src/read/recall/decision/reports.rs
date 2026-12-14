//! Compare claims only after the caller has resolved the subject and snapshot.
//! A disagreement changes the evidence status. It never writes a new belief.

use super::{fts, negated, terms, Decision, HashSet, Kind, Memory};
use crate::text::fts::FtsToken;

type Words = HashSet<String>;

pub(super) fn cardinal(word: &str) -> Option<u64> {
    const SMALL: [&str; 20] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 8] = ["twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
    SMALL
        .iter()
        .position(|&s| s == word)
        .map(|i| i as u64)
        .or_else(|| TENS.iter().position(|&s| s == word).map(|i| 10 * (i as u64 + 2)))
}

/// A single contiguous number or clock value, plus a local unit. Do not
/// arbitrarily choose between multiple quantities in a report.
fn value(text: &str, tokens: &[FtsToken]) -> Option<(String, String)> {
    let mut found = None;
    let mut clock = None;
    let mut many = false;
    let mut i = 0;
    while i < tokens.len() {
        let first = &tokens[i];
        let word = first.text.as_str();
        i += 1;
        let number = if let Ok(mut n) = word.parse::<u64>() {
            let mut end = first.end;
            while let Some(t) = tokens.get(i) {
                if &text[end..t.start] != "," || t.text.len() != 3 || !t.text.bytes().all(|b| b.is_ascii_digit()) {
                    break;
                }
                n = n.checked_mul(1000)?.checked_add(t.text.parse::<u64>().ok()?)?;
                end = t.end;
                i += 1;
            }
            if let Some(t) = tokens.get(i).filter(|t| t.text.bytes().all(|b| b.is_ascii_digit())) {
                match &text[end..t.start] {
                    ":" if n < 24 && t.text.len() == 2 && t.text.parse::<u64>().ok()? < 60 => {
                        if clock.is_some() {
                            return None;
                        }
                        let suffix = tokens
                            .get(i + 1)
                            .map(|w| w.text.as_str())
                            .filter(|w| matches!(*w, "am" | "pm"))
                            .unwrap_or("");
                        clock = Some((format!("{n}:{}{}", t.text, suffix), ":".to_owned()));
                        i += 1;
                        continue;
                    }
                    "." => {
                        i += 1;
                        let fraction = t.text.trim_end_matches('0');
                        if !fraction.is_empty() {
                            let unit = tokens.get(i).map(|t| fts::stem(&t.text)).unwrap_or_default();
                            many |= found.replace((format!("{n}.{fraction}"), unit)).is_some();
                            continue;
                        }
                    }
                    _ => {}
                }
            }
            n
        } else if let Some(mut n) = cardinal(word) {
            // A numbered name ("Bay Four") and an attribution ("one
            // witness's report") are not quantities being asserted.
            if (i > 1
                && [&tokens[i - 2], first]
                    .iter()
                    .all(|t| text[t.start..t.end].starts_with(char::is_uppercase)))
                || (i == 1
                    && n == 1
                    && tokens
                        .get(2)
                        .is_some_and(|t| t.text == "s" && text[tokens[1].end..t.start].contains(['\'', '’'])))
            {
                continue;
            }
            if n >= 20 {
                if let Some(unit) = tokens.get(i).and_then(|t| cardinal(&t.text)).filter(|n| *n < 10) {
                    n += unit;
                    i += 1;
                }
            }
            if tokens.get(i).is_some_and(|t| t.text == "hundred") {
                n *= 100;
                i += 1;
            }
            n
        } else {
            continue;
        };
        let unit = tokens.get(i).map(|t| fts::stem(&t.text)).unwrap_or_default();
        many |= found.replace((number.to_string(), unit)).is_some();
    }
    // Do not mistake unrelated times in a report about another quantity
    // for the value under review.
    if many {
        return None;
    }
    match (clock, found) {
        (Some(_), Some(_)) => None,
        (a, b) => a.or(b),
    }
}

fn calendar(words: &Words) -> impl Iterator<Item = &str> {
    words.iter().map(String::as_str).filter(|s| {
        matches!(
            *s,
            "mondai"
                | "tuesdai"
                | "wednesdai"
                | "thursdai"
                | "fridai"
                | "saturdai"
                | "sundai"
                | "spring"
                | "summer"
                | "autumn"
                | "winter"
                | "morning"
                | "morn"
                | "even"
                | "afternoon"
                | "night"
        )
    })
}

fn different_context(left: &Words, right: &Words) -> bool {
    calendar(left).any(|s| !right.contains(s)) && calendar(right).any(|s| !left.contains(s))
}

// Reports scoped to different recipients may both be true. Compare the
// modifiers of a common noun in an explicit "for ... " qualifier.
fn different_recipients(left: &[FtsToken], right: &[FtsToken]) -> bool {
    let pairs = |tokens: &[FtsToken]| {
        tokens
            .iter()
            .enumerate()
            .filter(|(_, t)| t.text == "for")
            .filter_map(|(i, _)| {
                let tail = &tokens[i + 1..];
                let offset = usize::from(tail.first().is_some_and(|w| matches!(w.text.as_str(), "the" | "a" | "an")));
                let (a, b) = (tail.get(offset)?, tail.get(offset + 1)?);
                (b.text.len() > 2 && cardinal(&a.text).is_none() && !a.text.starts_with(char::is_numeric))
                    .then(|| (fts::stem(&a.text), fts::stem(&b.text)))
            })
            .collect::<Vec<_>>()
    };
    let a = pairs(left);
    if a.is_empty() {
        return false;
    }
    let b = pairs(right);
    a.iter().any(|(x, n)| b.iter().any(|(y, m)| n == m && x != y))
}

fn opposite(a: &Words, b: &Words) -> bool {
    [
        ("open", "clos"),
        ("open", "lock"),
        ("attend", "miss"),
        ("open", "skip"),
        ("approv", "reject"),
        ("accept", "declin"),
        ("allow", "forbid"),
        ("pass", "fail"),
        ("present", "absent"),
    ]
    .iter()
    .any(|&(p, n)| a.contains(p) && !a.contains(n) && b.contains(n) && !b.contains(p))
}

pub(super) fn contradictory(a: &str, b: &str, left: &Words, right: &Words) -> bool {
    let shared = left.intersection(right).count();
    let shortest = left.len().min(right.len());
    if shared < 4 || 2 * shared < shortest || different_context(left, right) {
        return false;
    }
    let (at, bt) = (fts::unicode61(a), fts::unicode61(b));
    if different_recipients(&at, &bt) {
        return false;
    }
    if negated(&at) != negated(&bt) || opposite(left, right) || opposite(right, left) {
        return true;
    }
    if left.contains("befor") && right.contains("after") || left.contains("after") && right.contains("befor") {
        return false;
    }
    let (Some((x, u)), Some((y, v))) = (value(a, &at), value(b, &bt)) else {
        return false;
    };
    if u == ":" && v == ":" {
        let start = |terms: &Words| {
            ["begin", "began", "start", "arriv", "depart", "end", "finish", "close"]
                .into_iter()
                .filter(|w| terms.contains(*w))
                .collect::<HashSet<_>>()
        };
        let (a, b) = (start(left), start(right));
        if !a.is_empty() && !b.is_empty() && a.is_disjoint(&b) {
            return false;
        }
    }
    x != y && u == v
}

fn choice(query: &[FtsToken], a: &Words, b: &Words) -> bool {
    query.windows(3).any(|p| {
        let (x, y) = (fts::stem(&p[0].text), fts::stem(&p[2].text));
        p[1].text == "or"
            && x != y
            && ((a.contains(&x) && b.contains(&y)) || (a.contains(&y) && b.contains(&x)))
            && !(a.contains(&x) && a.contains(&y) || b.contains(&x) && b.contains(&y))
    })
}

/// Separate the interrogative head and source attribution from the
/// qualifiers. Keep modifiers ("standard", "winter", ...) binding.
pub(super) fn qualifiers(query: &str, topic: &Words) -> Words {
    let tokens = fts::unicode61(query);
    let mut anchors = topic.clone();
    if tokens.first().is_some_and(|t| matches!(t.text.as_str(), "what" | "which")) {
        if let Some(i) = tokens.iter().position(|t| matches!(t.text.as_str(), "do" | "does" | "did")) {
            if (2..=5).contains(&i) {
                anchors.remove(&fts::stem(&tokens[i - 1].text));
            }
        }
    }
    if tokens
        .iter()
        .any(|t| matches!(t.text.as_str(), "agree" | "disagree" | "conflict" | "contradict"))
    {
        for (i, t) in tokens.iter().enumerate() {
            if matches!(t.text.as_str(), "reports" | "accounts" | "sources" | "statements") {
                anchors.remove(&fts::stem(&t.text));
                if i > 0 && tokens[i - 1].text.ends_with("ing") {
                    anchors.remove(&fts::stem(&tokens[i - 1].text));
                }
            }
        }
    }
    anchors
}

// Distinguishing a season, a named product variant or a destination
// matters more than which reporting verb a particular source uses.
pub(super) fn same_qualifiers(topic: &Words, a: &Words, b: &Words) -> bool {
    topic.iter().all(|w| {
        a.contains(w) == b.contains(w)
            || matches!(
                w.as_str(),
                "put"
                    | "use"
                    | "set"
                    | "give"
                    | "show"
                    | "finish"
                    | "place"
                    | "start"
                    | "specifi"
                    | "record"
                    | "reserv"
                    | "book"
                    | "befor"
                    | "after"
            )
    })
}

/// Compare direct facts on one proposition. Exclude typed state and
/// multi-part requests. Specific property questions have a separate guard.
pub(super) fn competing(query: &str, topic: &Words, qualifiers: &Words, rows: &[&Memory]) -> Option<Decision> {
    let mut facts = rows.iter().filter(|m| m.kind() == Kind::Fact && m.triple.is_none());
    let first = facts.next()?;
    let second = facts.next()?;
    let tokens = fts::unicode61(query);
    let wh = tokens.first()?.text.as_str();
    if tokens
        .iter()
        .filter(|t| matches!(t.text.as_str(), "which" | "what" | "where" | "when" | "who" | "how"))
        .count()
        > 1
    {
        return None;
    }
    let mut rows: Vec<_> = [first, second]
        .into_iter()
        .chain(facts)
        .filter_map(|m| {
            let words = terms(&m.text);
            let aligned = topic.intersection(&words).count();
            (aligned > 0).then_some((m.rid, words, aligned, m.text.as_str()))
        })
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.2));
    let [(rid, a, n, ta), (other, b, m, tb), ..] = rows.as_slice() else {
        return None;
    };
    if *m < 2 || n - m > 1 || rows.get(2).is_some_and(|r| r.2 >= *m) || a.is_subset(b) || b.is_subset(a) {
        return None;
    }
    let shared = topic.iter().filter(|x| a.contains(*x) && b.contains(*x)).count();
    if shared < 2 || shared + 1 < *n {
        return None;
    }
    if !same_qualifiers(qualifiers, a, b) && !choice(&tokens, a, b) {
        return None;
    }
    if contradictory(ta, tb, a, b) || (a.intersection(b).count() >= 4 && choice(&tokens, a, b)) {
        return Some(Decision::Supported {
            memories: vec![*rid, *other],
            snippets: vec![],
            conflict: true,
        });
    }
    if !matches!(wh, "what" | "which" | "when" | "where") || shared < 2 {
        return None;
    }
    if shared * 2 < topic.len() || a.difference(b).count() < 2 || b.difference(a).count() < 2 {
        return None;
    }
    Some(Decision::Alternatives([*rid, *other]))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn conflict(a: &str, b: &str) -> bool {
        contradictory(a, b, &terms(a), &terms(b))
    }
    #[test]
    fn numbered_names_and_recipient_qualifiers_are_not_values() {
        assert!(conflict(
            "One clerk’s receipt shows the arrival of Train Seven at 09:14.",
            "The signed receipt shows the arrival of Train Seven at 09:45."
        ));
        assert!(!conflict(
            "The pharmacy dispenses six tablets for the adult patients.",
            "The pharmacy dispenses two tablets for the younger patients."
        ));
    }

    #[test]
    fn one_qualifier_separates_two_offers() {
        let a = terms("Jo's standard weekend suite costs twenty dollars");
        let b = terms("Jo's deluxe weekend suite costs thirty dollars");
        assert!(!same_qualifiers(&terms("What is the standard weekend suite cost?"), &a, &b));
        assert!(same_qualifiers(&terms("What is the weekend suite cost?"), &a, &b));
    }

    #[test]
    fn amounts_and_clocks_require_compatible_contexts() {
        let a = "The night shift recorded eight defective valves at the test station.";
        assert!(conflict(a, "The night shift recorded two defective valves at the test station."));
        assert!(!conflict(a, "The night shift recorded 8 defective valves at the test station."));
        assert!(!conflict(a, "The night shift recorded two functioning valves at the test station."));
        assert!(!conflict(
            "Our Wednesday tour reached the gates at 12:20.",
            "Our Saturday tour reached the gates at 13:15."
        ));
        assert!(conflict(
            "Our Saturday tour reached the gates at 12:20.",
            "Our Saturday tour reached the gates at 13:15."
        ));
    }
}
