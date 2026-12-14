//! Conservative support checks on eligible evidence for a single resolved subject.
//! Never join an attribute on one object with the name of another object in a second row.

use super::{fts, terms, HashSet};

type Words = HashSet<String>;

pub(super) enum Evidence {
    Fact,
    Single,
    Other,
}

/// Among competing facts, a qualifier present in one alternative is evidence
/// for selecting it. Matching only an interrogative's class noun ("which
/// building ...") does not distinguish it from a named location.
pub(super) fn alternatives<'a>(query: &str, topic: &Words, rows: impl Iterator<Item = (&'a Words, Evidence)>) -> bool {
    let tokens = fts::unicode61(query);
    let mut anchors = topic.clone();
    if tokens.first().is_some_and(|t| t.text == "which" || t.text == "what") {
        if let Some(aux) = tokens.iter().skip(1).find(|t| {
            matches!(
                t.text.as_str(),
                "is" | "was"
                    | "are"
                    | "were"
                    | "did"
                    | "does"
                    | "do"
                    | "has"
                    | "have"
                    | "had"
                    | "should"
                    | "would"
                    | "can"
                    | "could"
                    | "will"
            )
        }) {
            for word in terms(&query[..aux.start]) {
                anchors.remove(&word);
            }
        }
    } else if !tokens.iter().any(|t| matches!(t.text.as_str(), "where" | "when")) {
        return false;
    }
    // Break lexical ties in favor of a current, single-valued claim.
    // Background documents can change retrieval order even when the
    // competing evidence and all its qualifiers remain the same.
    let mut best = (0, false);
    let mut leader = None;
    let mut ambiguous = false;
    for (row, evidence) in rows {
        let strength = (row.intersection(&anchors).count(), matches!(evidence, Evidence::Single));
        if strength > best {
            best = strength;
            leader = matches!(evidence, Evidence::Fact).then_some(row);
            ambiguous = false;
        } else if strength == best && matches!(evidence, Evidence::Fact) {
            if let Some(first) = leader {
                // Require the same anchors and independent details. Copies and
                // simple extensions of a report do not supply a second choice.
                ambiguous |=
                    !first.is_subset(row) && !row.is_subset(first) && anchors.iter().all(|word| first.contains(word) == row.contains(word));
            }
        }
    }
    ambiguous
}

#[cfg(test)]
mod tests {
    use super::*;
    use Evidence::{Fact, Single};

    fn missing(q: &str, sources: &[&str]) -> bool {
        super::super::attribute::supported(q, &terms(q), sources.iter().copied()).is_some_and(|ids| ids.is_empty())
    }

    fn ambiguous(q: &str, sources: &[&str]) -> bool {
        let words: Vec<_> = sources.iter().map(|s| terms(s)).collect();
        alternatives(q, &terms(q), words.iter().map(|words| (words, Fact)))
    }

    #[test]
    fn unrelated_records_cannot_supply_each_others_attribute() {
        let router = "The serial number of the router is 8833";
        assert!(missing("What is the price of the router?", &[router]));
        assert!(!missing("What is the serial number of the router?", &[router]));
        for link in ["of", "on", "for"] {
            let q = format!("What is the warranty {link} the router?");
            assert!(missing(&q, &[router, "The laptop warranty lasts a year"]));
            assert!(!missing(&q, &[router, "The router warranty lasts a year"]));
        }
        assert!(!missing("Which station did we visit on Monday?", &["The excursion ended in Bath"]));
    }

    #[test]
    fn unrelated_tied_facts_do_not_override_the_leading_claim() {
        let query = "Where should the club send my mail?";
        let address = terms("Send my mail to the post office");
        let morning = terms("The club meets on Mondays");
        let evening = terms("The club meets on Thursdays");
        assert!(!alternatives(
            query,
            &terms(query),
            [(&address, Single), (&morning, Fact), (&evening, Fact)].into_iter()
        ));
        let equal = terms("My mail goes to the post office");
        assert!(!alternatives(
            query,
            &terms(query),
            [(&equal, Single), (&morning, Fact), (&evening, Fact)].into_iter()
        ));
        assert!(!alternatives(
            query,
            &terms(query),
            [(&morning, Fact), (&evening, Fact), (&equal, Single)].into_iter()
        ));
    }

    #[test]
    fn more_specific_facts_still_compete_despite_a_weak_single_valued_claim() {
        let query = "Where does the club meet for chess?";
        let address = terms("The club is based in Leeds");
        let morning = terms("Morning chess club at the library");
        let evening = terms("Evening chess club at the cafe");
        assert!(alternatives(
            query,
            &terms(query),
            [(&morning, Fact), (&evening, Fact), (&address, Single)].into_iter()
        ));
    }

    #[test]
    fn qualifying_the_event_resolves_location_ambiguity() {
        let alternatives = [
            "The winter lecture on conservation was held at the academy.",
            "The summer lecture on conservation took place in the library.",
        ];
        assert!(ambiguous("Where was the lecture on conservation that we attended?", &alternatives));
        assert!(ambiguous("Which building did we use for the conservation lecture?", &alternatives));
        assert!(!ambiguous("Where was the summer lecture on conservation?", &alternatives));
        assert!(!ambiguous("Where was the lecture?", &[alternatives[0], alternatives[0]]));
        assert!(!ambiguous("Where was the lecture?", &["Lecture at the academy", alternatives[0]]));
        assert!(!ambiguous(
            "Where was the lecture after lunch?",
            &["Afternoon lecture outdoors", "Lunch at the bakery"]
        ));
    }
}
