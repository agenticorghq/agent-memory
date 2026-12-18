//! An event can be named in the attribution of one report and the
//! assertion of another. Only compare single-claim sources on an
//! already resolved subject. Preserve the actual witnesses.
use super::{attribution, document, fts, opposite, proposition, quantity, Clause, FtsToken, Words};
use crate::read::recall::temporal;

type Record<'a> = (&'a Clause<'a>, &'a Words, bool);

fn report(clause: &Clause<'_>, named: bool) -> bool {
    let tokens = &clause.tokens;
    !clause.claim.is_empty()
        && (named || tokens.iter().any(|t| t.text == "same"))
        && tokens
            .iter()
            .any(|t| document(&t.text) || attribution(&t.text) || matches!(t.text.as_str(), "signed" | "told" | "submitted"))
        && proposition(&clause.words).is_some()
}

fn context(a: &Clause<'_>, b: &Clause<'_>) -> bool {
    let window = |clause: &Clause<'_>| {
        clause
            .tokens
            .iter()
            .filter(|t| {
                let w = t.text.as_str();
                temporal::month_of(w).is_some()
                    || temporal::weekday_of(w).is_some()
                    || temporal::year_number(w).is_some()
                    || matches!(w, "spring" | "summer" | "autumn" | "winter" | "morning" | "evening" | "afternoon" | "night")
                    // Report numbering is not an event ordinal. Retain
                    // ordinals in the assertion or its stated scope.
                    || matches!(w, "first" | "second" | "third" | "last")
                        && clause.words.iter().chain(&clause.scope).any(|s| s == w)
            })
            .map(|t| t.text.clone())
            .collect::<Words>()
    };
    window(a) == window(b)
}

fn negated_action(tokens: &[FtsToken]) -> Option<String> {
    tokens
        .windows(2)
        .find(|p| matches!(p[0].text.as_str(), "not" | "never"))
        .map(|p| fts::stem(&p[1].text))
}

// Different numbered sites, date qualifiers or recipient categories
// make two readings compatible. Compare local modifiers of a common
// phrase, ignoring articles and source attributions.
fn separate(a: &[FtsToken], b: &[FtsToken], options: Option<(&str, &str)>) -> bool {
    let qualifiers = |tokens: &[FtsToken]| {
        let mut keys = Vec::new();
        for (i, t) in tokens.iter().enumerate() {
            if matches!(t.text.as_str(), "for" | "at" | "on" | "in" | "during" | "from") {
                let mut part = tokens[i + 1..]
                    .iter()
                    .skip_while(|t| matches!(t.text.as_str(), "a" | "an" | "the" | "that" | "same"));
                if let (Some(x), Some(y)) = (part.next(), part.next()) {
                    if y.text.len() > 2 && !options.is_some_and(|(l, r)| x.text == l || x.text == r) {
                        keys.push((t.text.clone(), y.text.clone(), x.text.clone()));
                    }
                }
            }
            if i > 0 && t.text.bytes().all(|c| c.is_ascii_digit()) {
                let word = &tokens[i - 1].text;
                if word.len() > 2 && !matches!(word.as_str(), "was" | "were" | "had" | "exactly" | "total" | "count" | "recorded") {
                    keys.push((String::new(), word.clone(), t.text.clone()));
                }
            }
        }
        keys
    };
    let (a, b) = (qualifiers(a), qualifiers(b));
    a.iter()
        .any(|(p, head, x)| b.iter().any(|(q, other, y)| p == q && head == other && x != y))
}

// A clock report can refer back to a named location with “there”.
// Keep the full label and trailing event scope. The location must be
// named by the question and the other source, never guessed from rank.
fn same_place(reference: &Clause<'_>, explicit: &Clause<'_>, query: &[FtsToken], topic: &Words) -> bool {
    let label = |c: &Clause<'_>| c.words.iter().position(|w| w == "as").map(|i| i + 1);
    let (Some(i), Some(j)) = (label(reference), label(explicit)) else {
        return false;
    };
    let (left, right) = (&reference.words[i..], &explicit.words[j..]);
    let Some(at) = left.iter().position(|w| w == "there") else {
        return false;
    };
    let (prefix, suffix) = (&left[..at], &left[at + 1..]);
    if prefix.len() < 3 || !prefix.iter().any(|w| w == "time") || !topic.contains("time") {
        return false;
    }
    let location = right.strip_prefix(prefix).and_then(|r| r.strip_suffix(suffix));
    let Some([prep, place @ .., head]) = location else { return false };
    if !matches!(prep.as_str(), "at" | "in" | "on")
        || !topic.contains(head)
        || place.len() > 4
        || place.iter().any(|w| super::records::contextual(w))
    {
        return false;
    }
    // “To the south gate” cannot be reduced to the head noun “gate”.
    let Some(end) = query.iter().position(|t| fts::stem(&t.text) == *head) else {
        return false;
    };
    let Some(start) = query[..end]
        .iter()
        .rposition(|t| matches!(t.text.as_str(), "to" | "at" | "in" | "on"))
    else {
        return false;
    };
    let requested: Vec<_> = query[start + 1..end]
        .iter()
        .filter(|t| t.text != "the")
        .map(|t| fts::stem(&t.text))
        .collect();
    place.ends_with(&requested)
}

pub(super) fn disagree(
    query: &[FtsToken],
    topic: &Words,
    options: Option<(&str, &str)>,
    (a, aw, an): Record<'_>,
    (b, bw, bn): Record<'_>,
) -> bool {
    let shared = aw.intersection(bw).count();
    let common = topic.iter().filter(|w| aw.contains(*w) && bw.contains(*w)).count();
    let counting = query.iter().any(|t| matches!(t.text.as_str(), "count" | "total" | "many"));
    // Keep an explicit disagreement in roles or scope from being
    // overridden by shared vocabulary in the attribution.
    if a.claims[0].is_some() && b.claims[0].is_some() && !(same_place(a, b, query, topic) || same_place(b, a, query, topic))
        || [a, b].iter().all(|c| c.claims.iter().flatten().any(|claim| claim.has_roles()))
        || !an && !bn
        || shared < 5
        || 2 * shared < aw.len().min(bw.len())
        || common < 3 && !(counting && common == 2 && shared >= 8)
        || !context(a, b)
        || !report(a, an)
        || !report(b, bn)
    {
        return false;
    }
    let (ac, bc) = (&a.tokens[a.claim.clone()], &b.tokens[b.claim.clone()]);
    if separate(ac, bc, options) {
        return false;
    }
    let (left, right) = (&a.words, &b.words);
    let yes_no = query.first().is_some_and(|t| {
        matches!(
            t.text.as_str(),
            "is" | "was" | "were" | "did" | "does" | "could" | "can" | "do" | "has" | "have"
        )
    });
    let (na, nb) = (negated_action(ac), negated_action(bc));
    if let Some((x, y)) = options {
        // The two alternatives must each be asserted in the same local
        // construction. A quoted or rejected alternative is insufficient.
        let local = |words: &[String], target: &str| {
            words
                .iter()
                .position(|s| s == target)
                .filter(|&i| i > 0)
                .map(|i| words[i - 1].clone())
        };
        let matches = |x, y| local(left, x).zip(local(right, y)).is_some_and(|(l, r)| l == r) && !aw.contains(y) && !bw.contains(x);
        return na.is_none() && nb.is_none() && (matches(x, y) || matches(y, x));
    }
    if na.is_some() || nb.is_some() {
        let agreement = query.iter().any(|t| matches!(t.text.as_str(), "agree" | "disagree" | "contradict"));
        let denial = |negative: &[String], positive: &[String]| {
            let Some(i) = negative.iter().position(|w| w == "never") else {
                return false;
            };
            // In an agreement question a report can reject the other
            // source's stated location and supply a different one.
            if agreement && negative[i + 1..].iter().any(|w| w == "and") {
                let target = &negative[i + 1..];
                let end = target.iter().position(|w| w == "and").unwrap_or(0);
                return end >= 3 && positive.windows(2).any(|p| p == &target[end - 2..end]);
            }
            false
        };
        return yes_no
            && match (na, nb) {
                (Some(p), None) => right.contains(&p) || denial(left, right),
                (None, Some(p)) => left.contains(&p) || denial(right, left),
                _ => false,
            };
    }
    if yes_no
        && left.iter().any(|x| {
            right.iter().any(|y| {
                let pair = (x.as_str(), y.as_str());
                (opposite(x, y) || matches!(pair, ("open", "lock" | "skip") | ("lock" | "skip", "open")))
                    && !left.contains(y)
                    && !right.contains(x)
            })
        })
    {
        return true;
    }
    let asks_quantity = query
        .iter()
        .any(|t| matches!(t.text.as_str(), "many" | "much" | "count" | "total" | "time"))
        || query.first().is_some_and(|t| t.text == "what")
            && query.get(1).is_some_and(|t| {
                let w = fts::stem(&t.text);
                aw.contains(&w) && bw.contains(&w)
            });
    asks_quantity && quantity::single_reading(a.text, ac, b.text, bc, topic)
}
