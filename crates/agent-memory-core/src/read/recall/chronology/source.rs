//! Local occurrence assertions within one authorized event observation.

use super::{event_term, fts, terms, BTreeSet, Memory};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Assertion {
    Event,
    Reference,
    Denial,
}

pub(super) struct Clause {
    pub literal: BTreeSet<String>,
    pub actions: Vec<(Action, BTreeSet<String>)>,
    pub assertion: Assertion,
}

pub(super) struct Action {
    pub predicate: &'static str,
    pub object: BTreeSet<String>,
}

pub(super) fn source_clauses(event: &Memory) -> Vec<Clause> {
    let mut clauses = Vec::new();
    for text in event.text.split_inclusive(['.', ';', '!', '?']) {
        if text.ends_with('?') {
            continue;
        }
        let tokens = fts::unicode61(text);
        let words: Vec<_> = tokens.iter().map(|t| t.text.as_str()).collect();
        let (main, prior) = if matches!(words.first(), Some(&("after" | "before"))) {
            let Some(i) = tokens.windows(2).position(|w| text[w[0].end..w[1].start].contains(',')) else {
                continue;
            };
            (&words[i + 1..], (words[0] == "after").then_some(&words[1..i + 1]))
        } else {
            let boundary = words.iter().enumerate().skip(2).find(|(_, w)| matches!(**w, "after" | "before"));
            match boundary {
                Some((i, &"after")) => (&words[..i], Some(&words[i + 1..])),
                Some((i, _)) => (&words[..i], None),
                None => (&words[..], None),
            }
        };
        let Some(main_assertion) = assertion(main) else {
            continue;
        };
        clauses.push(source_clause(main, main_assertion));
        if let Some(prior) = prior.filter(|prior| main_assertion == Assertion::Event && past_occurrence(main) && affirmed_reference(prior))
        {
            // “After repairing the radio, ...” can attest to the repair,
            // but the later observation's date cannot anchor that repair.
            clauses.push(source_clause(prior, Assertion::Reference));
        }
    }
    clauses
}

pub(super) fn denied(words: &[&str]) -> bool {
    words.iter().enumerate().any(|(i, &w)| match w {
        "no" | "not" if words.get(i + 2) == Some(&"than") => !matches!(words[i + 1], "later" | "earlier" | "more" | "less" | "fewer"),
        "no" | "not" | "never" | "neither" | "without" | "cannot" => true,
        _ => false,
    }) || words.windows(2).any(|w| {
        matches!(
            w,
            [
                "didn" | "wasn" | "weren" | "won" | "hadn" | "hasn" | "haven" | "couldn" | "wouldn" | "can",
                "t"
            ] | ["failed" | "refused" | "declined", "to"]
        )
    })
}

fn assertion(words: &[&str]) -> Option<Assertion> {
    if words.is_empty()
        || words.iter().enumerate().any(|(i, w)| {
            matches!(*w, "planned" | "postponed" | "cancelled" | "canceled" | "scheduled" | "rescheduled")
                && !(i > 0 && matches!(words[i - 1], "as" | "a" | "an" | "the") && past_occurrence(&words[..i]))
        })
        || words.windows(2).any(|w| {
            matches!(
                w,
                [
                    "plan"
                        | "plans"
                        | "intend"
                        | "intends"
                        | "intended"
                        | "expected"
                        | "wanted"
                        | "hoped"
                        | "going"
                        | "needs"
                        | "trying"
                        | "tried"
                        | "attempted",
                    "to"
                ] | [
                    "discussed" | "discussing" | "considered" | "considering" | "proposed" | "proposing" | "suggested",
                    _
                ] | ["would" | "could" | "might" | "should", _]
            )
        })
        || words.iter().skip(1).any(|w| *w == "will")
        || words.first() == Some(&"if")
    {
        return None;
    }
    Some(if denied(words) { Assertion::Denial } else { Assertion::Event })
}

fn affirmed_reference(words: &[&str]) -> bool {
    assertion(words) == Some(Assertion::Event) && (words.first().is_some_and(|w| w.ends_with("ing")) || past_occurrence(words))
}

fn past_occurrence(words: &[&str]) -> bool {
    // A participle inside a noun phrase ("file the signed form") does
    // not establish that the main action, or its prerequisite, occurred.
    (1..words.len()).any(|i| past_form(words[i]) && premise_form(words, i, Assertion::Event))
}

/// A small vocabulary of equivalent event predicates, used only for
/// uncertified pair support. All non-action anchors remain independently required.
pub(super) fn action(stem: &str) -> Option<&'static str> {
    Some(match stem {
        "dispatch" | "send" => "send",
        "examin" | "inspect" => "inspect",
        "mend" | "repair" => "repair",
        "submiss" | "submit" => "submit",
        _ => return None,
    })
}

fn past_form(word: &str) -> bool {
    word.ends_with("ed") || matches!(word, "sent" | "held" | "made" | "took" | "went" | "built" | "was" | "were")
}

fn premise_form(words: &[&str], i: usize, assertion: Assertion) -> bool {
    let word = words[i];
    let preceding = &words[..i];
    let determiner = preceding.iter().rev().find(|w| !w.ends_with("ly"));
    !matches!(
        determiner,
        Some(&("a" | "an" | "the" | "this" | "that" | "their" | "his" | "her" | "my" | "our" | "your"))
    ) && (past_form(word) || assertion == Assertion::Denial || assertion == Assertion::Reference && word.ends_with("ing"))
}

pub(super) fn object(words: &[&str], i: usize) -> BTreeSet<String> {
    let boundary = |w: &&str| {
        matches!(
            *w,
            "and" | "or" | "but" | "about" | "at" | "by" | "for" | "from" | "in" | "on" | "per" | "to" | "with"
        )
    };
    if matches!(words[..i].last(), Some(&("was" | "were" | "been"))) {
        terms(words[..i - 1].iter().rev().take_while(|w| !boundary(w)).copied())
    } else {
        let trailing = &words[i + 1..];
        let trailing = trailing.strip_prefix(&["of"]).unwrap_or(trailing);
        terms(trailing.iter().take_while(|w| !boundary(w)).copied())
    }
}

// A nominal event can be the object of a completion verb or its passive
// subject. A mention such as "read the inspection report" is insufficient.
fn nominal_object(words: &[&str], i: usize) -> Option<BTreeSet<String>> {
    if !words[i].ends_with("ion") && !matches!(words[i], "repair" | "dispatch") {
        return None;
    }
    let completion = |w: &&str| matches!(*w, "completed" | "finished" | "performed" | "conducted");
    let active = words[..i].iter().rposition(completion);
    if active.is_some()
        && words.get(i + 1).is_some_and(|w| {
            !matches!(
                *w,
                "on" | "at" | "of" | "with" | "for" | "and" | "during" | "in" | "by" | "before" | "after"
            )
        })
    {
        return None;
    }
    let passive = matches!(&words[i+1..], ["was" | "were", verb, ..] if completion(verb));
    if !passive && active.is_none() {
        return None;
    }
    let noun_phrase = &words[active.map_or(0, |p| p + 1)..i];
    if noun_phrase
        .iter()
        .any(|w| matches!(*w, "and" | "or" | "but" | "before" | "after" | "about" | "for" | "without"))
    {
        return None;
    }
    if words.get(i + 1) == Some(&"of") {
        return Some(object(words, i));
    }
    Some(terms(noun_phrase.iter().copied()))
}

fn source_clause(words: &[&str], assertion: Assertion) -> Clause {
    let mut out = terms(words.iter().copied());
    if words
        .iter()
        .position(|w| matches!(*w, "get" | "got"))
        .is_some_and(|i| words[i + 1..].contains(&"back"))
    {
        out.insert("return".into());
    }
    if words.windows(2).any(|w| {
        matches!(
            w,
            ["sign" | "signed", "off"] | ["wrap" | "wrapped", "up"] | ["close" | "closed", "out"]
        )
    }) {
        out.insert("finish".into());
    }
    let actions = words
        .iter()
        .enumerate()
        .filter_map(|(i, w)| {
            let action = Action {
                predicate: action(&event_term(w))?,
                object: if premise_form(words, i, assertion) {
                    object(words, i)
                } else {
                    nominal_object(words, i)?
                },
            };
            let boundary = |w: &&str| matches!(*w, "and" | "or" | "but" | "while" | "then");
            let start = words[..i].iter().rposition(boundary).map_or(0, |p| p + 1);
            let end = words[i + 1..].iter().position(boundary).map_or(words.len(), |p| i + 1 + p);
            Some((action, terms(words[start..end].iter().copied())))
        })
        .collect();
    Clause {
        literal: out,
        actions,
        assertion,
    }
}
