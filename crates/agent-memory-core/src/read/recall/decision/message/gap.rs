//! Match one payload between the independently bound arguments of a clause.

use super::{
    article, bare, between, definite_action, fills, first, first_link, noun, past, pending, phrase, predicate, raw, report, simple_text,
    tense, value, Speaker, Words,
};

pub(super) fn supports(query: Words<'_>, source: Words<'_>, query_text: &str, text: &str, speaker: Speaker<'_>) -> bool {
    if !simple_text(query_text, query) {
        return false;
    }
    let scoped =
        simple_text(text, source) && (reported(query, source, text, speaker) || directive(query, source, query_text, text, speaker));
    scoped || !has_relative_boundary(query, source) && field(query, source, text, speaker)
}

pub(super) fn has_relative_boundary(query: Words<'_>, observed: Words<'_>) -> bool {
    query.iter().chain(observed).any(|w| matches!(raw(w), "before" | "after"))
}

// A scoped adjunct belongs at the same end of the assertion as in the
// request. Keep its relation and its noun phrase together.
fn scope_start(words: Words<'_>) -> Option<usize> {
    let at = first_link(words);
    let scope = words.get(at..)?;
    (matches!(first(scope), "to" | "for" | "during" | "before" | "after")
        && value(&scope[1..])
        && first_link(&scope[1..]) == scope.len() - 1)
        .then_some(at)
}

fn aligned<'a>(prefix: Words<'_>, scope: Words<'_>, observed: Words<'a>, speaker: Speaker<'_>, authored: bool) -> Option<Words<'a>> {
    let observed = if prefix.is_empty() {
        observed
    } else {
        let observed = bare(observed);
        let (left, rest) = observed.split_at_checked(bare(prefix).len())?;
        if !phrase(prefix, left, speaker, authored) {
            return None;
        }
        rest
    };
    let mut candidates = observed
        .iter()
        .enumerate()
        .filter(|(i, w)| raw(w) == first(scope) && phrase(&scope[1..], &observed[i + 1..], speaker, authored));
    let (end, _) = candidates.next()?;
    (end > 0 && candidates.next().is_none()).then_some(&observed[..end])
}

pub(super) fn scoped_action(ask: &str, asked: Words<'_>, observed: Words<'_>, text: &str, speaker: Speaker<'_>, authored: bool) -> bool {
    let Some(at) = scope_start(asked) else { return false };
    let (object, scope) = asked.split_at(at);
    aligned(object, scope, observed, speaker, authored).is_some_and(|answer| match ask {
        "what" => object.is_empty() && concrete(answer),
        "where" | "how" | "when" | "why" => fills(ask, answer, text),
        _ => false,
    })
}

fn directive(query: Words<'_>, source: Words<'_>, query_text: &str, text: &str, speaker: Speaker<'_>) -> bool {
    let [ask, aux, asked @ ..] = query else { return false };
    if raw(aux) != "should" || !matches!(raw(ask), "where" | "what" | "how") {
        return false;
    }
    let source = if first(source) == "please" { &source[1..] } else { source };
    let Some((observed, tail)) = source.split_first() else {
        return false;
    };
    if !definite_action(raw(observed)) || past(raw(observed)) && !matches!(raw(observed), "put" | "set") {
        return false;
    }
    // An unaddressed imperative can answer a generic audience's question.
    // A named or first-person addressee must be stated in the evidence.
    asked
        .iter()
        .enumerate()
        .skip(1)
        .take_while(|(i, _)| *i < first_link(asked))
        .any(|(i, verb)| {
            !article(&asked[0])
                && (raw(&asked[i - 1]).ends_with('s') || matches!(raw(&asked[i - 1]), "people" | "children"))
                && asked[..i]
                    .iter()
                    .all(|w| raw(w) != "s" && query_text[w.start..w.end].chars().all(char::is_lowercase))
                && predicate(raw(verb)) == predicate(raw(observed))
                && scoped_action(raw(ask), &asked[i + 1..], tail, text, speaker, false)
        })
}

fn reported(query: Words<'_>, source: Words<'_>, text: &str, speaker: Speaker<'_>) -> bool {
    if !matches!(first(query), "what" | "which") {
        return false;
    }
    let Some(aux) = query.iter().position(|w| matches!(raw(w), "did" | "do" | "does")) else {
        return false;
    };
    let label = &query[1..aux];
    let rest = &query[aux + 1..];
    if let Some((verb, owner)) = rest.split_last() {
        if raw(verb) == "have" && raw(&query[aux]) != "did" && concrete(label) && !owner.is_empty() {
            return attributed_field(label, owner, source, text, speaker);
        }
    }
    let Some(scope) = scope_start(rest) else { return false };
    let Some((verb, actor)) = rest[..scope].split_last() else {
        return false;
    };
    if !reporting_value(raw(verb)) || !concrete(label) || actor.is_empty() {
        return false;
    }
    source.iter().enumerate().skip(1).any(|(i, found)| {
        let found = raw(found);
        // Present textual contents can witness a past request about the
        // same record. An action or an explicit past circumstance cannot.
        let textual = raw(&query[aux]) == "did" && matches!(found, "lists" | "states" | "specifies") && first(&rest[scope..]) == "for";
        reporting_value(found)
            && (tense(raw(&query[aux]), found) || textual)
            && speaker.matches(actor, &source[..i])
            && aligned(label, &rest[scope..], &source[i + 1..], speaker, false).is_some_and(|answer| typed(label, answer, text))
    })
}

fn reporting_value(verb: &str) -> bool {
    matches!(
        predicate(verb).as_str(),
        "give" | "list" | "record" | "state" | "specifi" | "report" | "document" | "show" | "indic" | "return"
    )
}

// An explicit field in a lookup result may precede the object it
// describes. Require the exact owner and field on either side of the
// value, and never infer a person or property from the value itself.
fn attributed_field(label: Words<'_>, owner: Words<'_>, source: Words<'_>, text: &str, speaker: Speaker<'_>) -> bool {
    let Some(at) = source.iter().position(|w| reporting_value(raw(w))) else {
        return false;
    };
    let reporter = bare(&source[..at]);
    if !concrete(reporter) || reporter.iter().any(|w| pending(raw(w))) {
        return false;
    }
    let body = &source[at + 1..];
    let end = first_link(body);
    let (observed, scope) = body.split_at(end);
    if first(scope) != "for" || !phrase(owner, &scope[1..], speaker, false) {
        return false;
    }
    let Some((field, answer)) = bare(observed).split_at_checked(bare(label).len()) else {
        return false;
    };
    noun(bare(label), field) && typed(label, answer, text)
}

fn concrete(answer: Words<'_>) -> bool {
    value(answer)
        && first_link(answer) == answer.len()
        && !matches!(bare(answer), [w] if matches!(raw(w), "listed" | "specified" | "attached" | "available" | "given" | "shown" | "usual" | "whatever"))
        && !answer
            .iter()
            .any(|w| pending(raw(w)) || report(raw(w)) || matches!(raw(w), "i" | "my"))
}

fn typed(label: Words<'_>, answer: Words<'_>, text: &str) -> bool {
    concrete(answer)
        && !noun(bare(label), bare(answer))
        && label.last().is_some_and(|head| {
            !matches!(raw(head), "number" | "count" | "code" | "identifier")
                || answer.iter().any(|w| raw(w).chars().any(|c| c.is_ascii_digit()))
                    && bare(answer)
                        .windows(2)
                        .all(|p| matches!(between(text, &p[0], &p[1]), "-" | "_" | "."))
        })
}

// A record with an explicit field and a separated value. This does not
// extrapolate a value from the mere presence of topic or property words.
fn field(query: Words<'_>, source: Words<'_>, text: &str, speaker: Speaker<'_>) -> bool {
    let [ask, aux, asked @ ..] = query else { return false };
    if !matches!(raw(ask), "what" | "which") || !matches!(raw(aux), "is" | "are" | "was" | "were") {
        return false;
    }
    source.windows(2).enumerate().any(|(i, pair)| {
        let gap = between(text, &pair[0], &pair[1]).trim();
        let separates = matches!(gap, ":" | "=") && matches!(raw(aux), "is" | "are");
        let same_tense = raw(&pair[0]) == raw(aux) || matches!((raw(aux), raw(&pair[0])), ("is", "are") | ("was", "were"));
        let (name, answer) = if separates {
            source.split_at(i + 1)
        } else if same_tense {
            (&source[..i], &source[i + 1..])
        } else {
            return false;
        };
        phrase(asked, name, speaker, false)
            && typed(name, answer, text)
            && bare(answer).iter().any(|w| !name.iter().any(|label| raw(w) == raw(label)))
            && simple_text(text, name)
            && simple_text(text, answer)
    })
}
