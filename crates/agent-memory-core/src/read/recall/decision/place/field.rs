//! A directed residence can support a request for a field in a record.
//! Require the actor and value on the selected version. In particular a
//! person's hometown cannot be inferred just from a current address.

use super::{article, coordination, doubt, equal, name_spelling, possessive, words, Decision, Memory, Word, GIST_MAX, MAX_TOKENS};
use crate::{model::predicates, text::fts};

fn contains(text: &[Word<'_>], part: &[Word<'_>]) -> bool {
    !part.is_empty() && text.windows(part.len()).any(|span| equal(span, part))
}

fn settlement(word: &Word<'_>) -> bool {
    matches!(word.lower.as_str(), "city" | "town" | "village" | "municipality")
}

// Return the actor and any additional words the record itself must
// attest. The purpose of a lookup can name a document or its scope.
fn request<'a>(query: &'a [Word<'a>]) -> Option<(&'a [Word<'a>], &'a [Word<'a>])> {
    match query {
        [what, is, tail @ ..] if what.is("what") && is.is("is") => {
            let (actor, field) = possessive(tail)?;
            match field {
                [home, class] if home.is("home") && settlement(class) => Some((actor, field)),
                [one] if one.is("hometown") => Some((actor, field)),
                _ => None,
            }
        }
        [aux, you, verb, the, class, rest @ ..]
            if aux.is("can")
                && you.is("you")
                && matches!(verb.lower.as_str(), "check" | "confirm" | "verify" | "recall")
                && the.is("the")
                && settlement(class) =>
        {
            let i = rest
                .windows(2)
                .position(|w| matches!(w[0].lower.as_str(), "lives" | "resides") && w[1].is("in"))?;
            let scope = match &rest[i + 2..] {
                [] => &[][..],
                [prep, purpose @ .., form]
                    if prep.is("for") && matches!(form.lower.as_str(), "application" | "form" | "paperwork" | "register" | "records") =>
                {
                    let scope = &purpose[usize::from(purpose.first().is_some_and(article))..];
                    if scope.is_empty() || scope.len() > 4 {
                        return None;
                    }
                    scope
                }
                _ => return None,
            };
            Some((&rest[..i], scope))
        }
        _ => None,
    }
}

pub(super) fn select(query: &[Word<'_>], names: &[String], rows: &[&Memory]) -> Option<Decision> {
    let (actor, field) = request(query)?;
    if query.len() > MAX_TOKENS || query.iter().any(coordination) || !names.iter().any(|name| name_spelling(actor, &fts::unicode61(name))) {
        return None;
    }
    let mut found = None;
    for row in rows.iter().take(24) {
        let Some(t) = &row.triple else { continue };
        if predicates::canonical(&t.predicate) != "LIVES_IN" || !name_spelling(actor, &fts::unicode61(&t.subject)) {
            continue;
        }
        if row.stale || row.status != super::Status::Active || row.text.len() > GIST_MAX || doubt(&row.text) {
            return Some(Decision::Abstain);
        }
        let source = words(&row.text);
        let value = words(&t.object);
        // A form can be named in the document heading. A hometown
        // label must describe the value in the same statement.
        let label = field.first().is_some_and(|w| w.is("home") || w.is("hometown"));
        let bound = if label {
            row.text.split(['.', ';', '!', '?', '\n']).any(|clause| {
                let part = words(clause);
                contains(&part, field) && contains(&part, &value) && !part.iter().any(coordination)
            })
        } else {
            contains(&source, &value) && (field.is_empty() || contains(&source, field))
        };
        if !bound || found.is_some_and(|(_, prev)| prev != t.object) {
            return Some(Decision::Abstain);
        }
        found = Some((row.rid, t.object.as_str()));
    }
    found.map(|(rid, _)| Decision::selected(vec![rid], vec![]))
}
