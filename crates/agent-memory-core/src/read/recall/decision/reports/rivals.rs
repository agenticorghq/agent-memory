//! An interruption inside the same occurrence can refute a claim that a
//! state held throughout it. A transition outside the interval cannot.

use super::{leading_scope, normalized, opposite, predicate_stem, proposition, Clause, FtsToken};

#[derive(PartialEq, Eq)]
enum Coverage {
    Entire,
    Interior,
}

pub(super) struct Reading {
    subject: Vec<String>,
    outer: Vec<String>,
    window: Vec<String>,
    value: String,
    negative: bool,
    coverage: Coverage,
}

impl Reading {
    fn contradicts(&self, other: &Self) -> bool {
        self.subject == other.subject
            && self.outer == other.outer
            && self.window == other.window
            && (self.coverage == Coverage::Entire || other.coverage == Coverage::Entire)
            && (self.value == other.value && self.negative != other.negative
                || !self.negative && !other.negative && opposite_state(&self.value, &other.value))
    }

    fn addresses(&self, question: &Self) -> bool {
        if self.subject != question.subject || self.window != question.window {
            return false;
        }
        if self.outer == question.outer {
            return true;
        }
        // A report *for* an occurrence describes what happened *in*
        // that occurrence. Keep the ordinal and full name, and still
        // require the two independent source scopes to agree exactly.
        matches!((&self.outer[..], &question.outer[..]),
            ([source, ordinal, event @ ..], [query, requested, target @ ..])
            if source == "for" && (query == "in" || query == &predicate_stem("during"))
                && matches!(ordinal.as_str(), "first" | "second" | "third" | "fourth" | "fifth" | "sixth" | "seventh" | "eighth" | "ninth" | "tenth" | "last")
                && ordinal == requested && !event.is_empty() && event == target)
    }

    fn confirms(&self, question: &Self) -> bool {
        self.coverage == Coverage::Entire && self.value == question.value && self.negative == question.negative
    }
}

fn opposite_state(a: &str, b: &str) -> bool {
    opposite(a, b) || matches!((a, b), ("on", "off") | ("off", "on"))
}

fn word(t: &FtsToken) -> &str {
    &t.text
}

fn subject(text: &str, tokens: &[FtsToken]) -> Option<Vec<String>> {
    let mut anchors = normalized(text, tokens);
    if anchors.is_empty() || tokens.iter().any(|t| matches!(word(t), "and" | "or" | "but")) {
        return None;
    }
    // Preserve the boundary between the possessor and the object it owns.
    if let Some(i) = tokens
        .windows(2)
        .position(|pair| word(&pair[1]) == "s" && text[pair[0].end..pair[1].start].contains(['\'', '’']))
    {
        let boundary = normalized(text, &tokens[..=i]).len();
        anchors.insert(boundary, "'s".into());
    }
    Some(anchors)
}

fn extent(tokens: &[FtsToken]) -> Option<&[FtsToken]> {
    match tokens {
        [first, rest @ ..] if word(first) == "throughout" => Some(rest),
        [all, through, rest @ ..] if word(all) == "all" && word(through) == "through" => Some(rest),
        [for_, the, full, rest @ ..] if word(for_) == "for" && word(the) == "the" => match word(full) {
            "whole" | "entire" | "full" => Some(rest),
            "duration" if rest.first().is_some_and(|t| word(t) == "of") => Some(&rest[1..]),
            _ => None,
        },
        _ => None,
    }
}

fn interior(tokens: &[FtsToken]) -> Option<&[FtsToken]> {
    match tokens {
        [during, rest @ ..] if word(during) == "during" => Some(rest),
        [point, through, rest @ ..] if matches!(word(point), "partway" | "halfway" | "midway") && word(through) == "through" => Some(rest),
        _ => None,
    }
}

fn state_verb(word: &str) -> bool {
    matches!(word, "is" | "are" | "was" | "were" | "stay" | "stayed" | "remain" | "remained")
}

fn transition_verb(word: &str) -> bool {
    matches!(word, "went" | "became" | "turned" | "switched")
}

fn state_value(tokens: &[FtsToken]) -> Option<(&FtsToken, bool)> {
    match tokens {
        [value] if !matches!(word(value), "no" | "none" | "unknown") => Some((value, false)),
        [not, value] if word(not) == "not" => Some((value, true)),
        _ => None,
    }
}

fn event_scope(text: &str, tokens: &[FtsToken]) -> Option<Vec<String>> {
    let anchors = subject(text, tokens)?;
    // A qualified subinterval, condition, or later assertion cannot be
    // elided when comparing the reports' windows.
    (!tokens
        .iter()
        .any(|t| matches!(word(t), "if" | "unless" | "until" | "except" | "whether")))
    .then_some(anchors)
}

pub(super) fn reading(clause: &Clause<'_>) -> Option<Reading> {
    proposition(&clause.words)?;
    let tokens = &clause.tokens[clause.claim.clone()];
    let i = tokens.iter().position(|t| state_verb(word(t)) || transition_verb(word(t)))?;
    let transition = transition_verb(word(&tokens[i]));
    let scope = if transition { interior } else { extent };
    let tail = &tokens[i + 1..];
    let (value, negative, window) = (1..=2).find_map(|i| {
        let (value, negative) = state_value(tail.get(..i)?)?;
        let window = scope(tail.get(i..)?)?;
        Some((value, negative, window))
    })?;
    if transition && negative {
        return None;
    }
    // A subsequent statement that the resulting state continued does
    // not remove the earlier transition. Keep other conjunctions bound.
    let boundary = window.iter().position(|t| word(t) == "and").unwrap_or(window.len());
    let window = if transition
        && matches!(window.get(boundary + 1..), Some([stay, state, until, ..])
            if state_verb(word(stay)) && word(state) == word(value) && word(until) == "until")
    {
        &window[..boundary]
    } else {
        window
    };
    Some(Reading {
        subject: subject(clause.text, &tokens[..i])?,
        outer: clause.scope.clone(),
        window: event_scope(clause.text, window)?,
        value: predicate_stem(word(value)),
        negative,
        coverage: if transition { Coverage::Interior } else { Coverage::Entire },
    })
}

pub(super) fn question(text: &str, tokens: &[FtsToken]) -> Option<Reading> {
    let (prefix, tokens) = leading_scope(text, tokens);
    let (aux, tokens) = tokens.split_first()?;
    let start = tokens
        .iter()
        .position(|t| matches!(word(t), "throughout" | "for" | "all"))
        .unwrap_or(tokens.len());
    let (body, frames) = tokens.split_at(start);
    let (window, outer) = if let Some(window) = extent(prefix) {
        (window, frames)
    } else {
        let window = extent(frames)?;
        let end = window
            .iter()
            .position(|t| super::records::contextual(word(t)))
            .unwrap_or(window.len());
        // A location or occurrence following the interval remains
        // binding and can be compared with the source introduction.
        (&window[..end], &window[end..])
    };
    let (object, value) = match word(aux) {
        "did" | "does" => {
            let i = body.iter().position(|t| matches!(word(t), "stay" | "remain"))?;
            (&body[..i], &body[i + 1..])
        }
        aux if state_verb(aux) => body.split_at(body.len().checked_sub(1)?),
        _ => return None,
    };
    let (value, negative) = state_value(value)?;
    let mut scope = if extent(prefix).is_some() {
        Vec::new()
    } else {
        normalized(text, prefix)
    };
    scope.extend(normalized(text, outer));
    Some(Reading {
        subject: subject(text, object)?,
        outer: scope,
        window: event_scope(text, window)?,
        value: predicate_stem(word(value)),
        negative,
        coverage: Coverage::Entire,
    })
}

pub(super) fn disagree(question: &Reading, a: &Reading, b: &Reading) -> bool {
    if !a.addresses(question) || !a.contradicts(b) {
        return false;
    }
    if a.coverage == Coverage::Entire && b.coverage == Coverage::Entire {
        return a.value == question.value || b.value == question.value;
    }
    a.confirms(question) || b.confirms(question)
}
