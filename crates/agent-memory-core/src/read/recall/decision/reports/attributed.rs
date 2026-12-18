//! An event can be named in the attribution of one report and the
//! assertion of another. Only compare single-claim sources on an
//! already resolved subject. Preserve the actual witnesses.
use super::{attribution, document, fts, opposite, quantity, Clause, FtsToken, Words};
use crate::read::recall::temporal;

pub(super) fn primary_claim<'a>(full: &str, clauses: &'a [Clause<'a>]) -> Option<(&'a Clause<'a>, bool)> {
    let trimmed = full.trim().trim_end_matches(['.', '!']);
    match clauses {
        [x] if x.text == trimmed => Some((x, false)),
        [x, meta]
            if meta.tokens.len() <= 14
                && meta.claims[0].is_none()
                && meta.interval.is_none()
                && meta.tokens.iter().any(|t| {
                    matches!(
                        t.text.as_str(),
                        "signed" | "countersigned" | "sent" | "copied" | "forwarded" | "submitted" | "handed"
                    )
                }) =>
        {
            Some((x, true))
        }
        _ => None,
    }
}

fn speculative(clause: &Clause<'_>) -> bool {
    clause.tokens[clause.claim.clone()].iter().any(|t| {
        let s = fts::stem(&t.text);
        matches!(
            s.as_str(),
            "neither"
                | "possibl"
                | "possibli"
                | "probabl"
                | "suppos"
                | "supposedli"
                | "plan"
                | "intend"
                | "might"
                | "could"
                | "would"
                | "should"
                | "if"
                | "whether"
                | "will"
        ) || (t.text == "may" && !clause.text[t.start..t.end].starts_with(char::is_uppercase))
    })
}

fn report(clause: &Clause<'_>, named: bool, signed_meta: bool) -> bool {
    let tokens = &clause.tokens;
    !clause.claim.is_empty()
        && (named || tokens.iter().any(|t| t.text == "same"))
        && (signed_meta
            || tokens.iter().any(|t| {
                document(&t.text)
                    || attribution(&t.text)
                    || super::super::lexicon::semantic::is_document(&t.text)
                    || matches!(t.text.as_str(), "signed" | "countersigned" | "told" | "submitted" | "according")
            }))
        && !speculative(clause)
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

fn negated_action(tokens: &[FtsToken], topic: &Words) -> Option<String> {
    if let Some(p) = tokens.windows(2).find(|p| matches!(p[0].text.as_str(), "not" | "never")) {
        return Some(fts::stem(&p[1].text));
    }
    for (i, t) in tokens.iter().enumerate() {
        if matches!(t.text.as_str(), "no" | "without") {
            let next = tokens[i + 1..]
                .iter()
                .find(|w| !matches!(w.text.as_str(), "a" | "an" | "the" | "any"));
            if let Some(stem) = next.map(|w| fts::stem(&w.text)).filter(|s| topic.contains(s)) {
                return Some(stem);
            }
        }
    }
    None
}

// Different numbered sites, date qualifiers or recipient categories
// make two readings compatible. Compare local modifiers of a common
// phrase, ignoring articles and source attributions.
fn separate(a: &[FtsToken], b: &[FtsToken], options: Option<(&str, &str)>) -> bool {
    let qualifiers = |tokens: &[FtsToken]| {
        let mut keys = Vec::new();
        if matches!(tokens.first().map(|t| t.text.as_str()), Some("the" | "a" | "an" | "that" | "this")) {
            let mut part = tokens
                .iter()
                .skip_while(|t| matches!(t.text.as_str(), "a" | "an" | "the" | "that" | "this" | "same"));
            if let (Some(x), Some(y)) = (part.next(), part.next()) {
                if y.text.len() > 2
                    && !document(&y.text)
                    && !matches!(x.text.as_str(), "no" | "not" | "only" | "other" | "same")
                    && !x.text.bytes().all(|c| c.is_ascii_digit())
                    && super::cardinal(&x.text).is_none()
                    && !options.is_some_and(|(l, r)| x.text == l || x.text == r)
                {
                    keys.push((String::from("^"), y.text.clone(), x.text.clone()));
                }
            }
        }
        for (i, t) in tokens.iter().enumerate() {
            if matches!(t.text.as_str(), "for" | "at" | "on" | "in" | "during" | "from") {
                let mut part = tokens[i + 1..]
                    .iter()
                    .skip_while(|t| matches!(t.text.as_str(), "a" | "an" | "the" | "that" | "same"));
                if let (Some(x), Some(y)) = (part.next(), part.next()) {
                    if y.text.len() > 2 && !document(&y.text) && !options.is_some_and(|(l, r)| x.text == l || x.text == r) {
                        keys.push((t.text.clone(), y.text.clone(), x.text.clone()));
                    }
                }
            }
            if i > 0 && t.text.bytes().all(|c| c.is_ascii_digit()) {
                let word = &tokens[i - 1].text;
                if word.len() > 2
                    && !document(word)
                    && !matches!(word.as_str(), "was" | "were" | "had" | "exactly" | "total" | "count" | "recorded")
                {
                    keys.push((String::new(), word.clone(), t.text.clone()));
                }
            }
        }
        keys
    };
    let directional = |w: &str| {
        matches!(
            w,
            "north"
                | "south"
                | "east"
                | "west"
                | "left"
                | "right"
                | "upper"
                | "lower"
                | "inner"
                | "outer"
                | "front"
                | "back"
                | "top"
                | "bottom"
                | "first"
                | "second"
                | "third"
                | "last"
        )
    };
    let same_prep = |p: &str, q: &str| p == q || matches!((p, q), ("on" | "in" | "at", "from") | ("from", "on" | "in" | "at"));
    let (a, b) = (qualifiers(a), qualifiers(b));
    a.iter().any(|(p, head, x)| {
        b.iter().any(|(q, other, y)| {
            same_prep(p, q) && head == other && x != y && (directional(x) || directional(y) || !opposite(&fts::stem(x), &fts::stem(y)))
        })
    })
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

fn has_pair(tokens: &[FtsToken], modifier: &str, head: &str) -> bool {
    tokens.windows(2).any(|w| w[0].text == modifier && w[1].text == head)
}

fn separate_frame(
    a_frame: &[FtsToken],
    b_frame: &[FtsToken],
    a_all: &[FtsToken],
    b_all: &[FtsToken],
    options: Option<(&str, &str)>,
) -> bool {
    let qualifiers = |tokens: &[FtsToken]| {
        let mut keys = Vec::new();
        for (i, t) in tokens.iter().enumerate() {
            if matches!(t.text.as_str(), "for" | "at" | "on" | "in" | "during" | "from") {
                let mut part = tokens[i + 1..]
                    .iter()
                    .skip_while(|t| matches!(t.text.as_str(), "a" | "an" | "the" | "that" | "same"));
                if let (Some(x), Some(y)) = (part.next(), part.next()) {
                    if y.text.len() > 2 && !document(&y.text) && !options.is_some_and(|(l, r)| x.text == l || x.text == r) {
                        keys.push((t.text.clone(), y.text.clone(), x.text.clone()));
                    }
                }
            }
        }
        keys
    };
    let same_prep = |p: &str, q: &str| p == q || matches!((p, q), ("on" | "in" | "at", "from") | ("from", "on" | "in" | "at"));
    let (a, b) = (qualifiers(a_frame), qualifiers(b_frame));
    a.iter().any(|(p, head, x)| {
        b.iter()
            .any(|(q, other, y)| same_prep(p, q) && head == other && x != y && !has_pair(b_all, x, head) && !has_pair(a_all, y, other))
    })
}

pub(super) fn disagree(
    query_text: &str,
    query: &[FtsToken],
    topic: &Words,
    options: Option<(&str, &str)>,
    (a, aw, an, ameta): (&Clause<'_>, &Words, bool, bool),
    (b, bw, bn, bmeta): (&Clause<'_>, &Words, bool, bool),
) -> bool {
    let shared = aw.intersection(bw).count();
    let common = topic.iter().filter(|w| aw.contains(*w) && bw.contains(*w)).count();
    let counting = query
        .iter()
        .any(|t| matches!(t.text.as_str(), "count" | "total" | "many" | "time" | "ratio" | "temperature"));
    let signed_both = (ameta || a.tokens.iter().any(|t| matches!(t.text.as_str(), "signed" | "countersigned")))
        && (bmeta || b.tokens.iter().any(|t| matches!(t.text.as_str(), "signed" | "countersigned")));
    let result_categories = a.claims[0]
        .as_ref()
        .zip(b.claims[0].as_ref())
        .is_some_and(|(x, y)| x.compatible_result_categories(y));
    let both_roles = [a, b].iter().all(|c| c.claims.iter().flatten().any(|claim| claim.has_roles()));
    let has_polarity_neg = a.tokens[a.claim.clone()]
        .iter()
        .chain(&b.tokens[b.claim.clone()])
        .any(|t| matches!(t.text.as_str(), "not" | "never"));
    let roles_block = both_roles
        && !(counting && signed_both)
        && !(has_polarity_neg
            && a.claims
                .iter()
                .flatten()
                .any(|ca| b.claims.iter().flatten().any(|cb| ca.same_actor_compatible_scope(cb))));
    // Keep an explicit disagreement in roles or scope from being
    // overridden by shared vocabulary in the attribution.
    if a.claims[0].is_some()
        && b.claims[0].is_some()
        && !result_categories
        && !a.claims[0].as_ref().zip(b.claims[0].as_ref()).is_some_and(|(x, y)| x.same_value(y))
        && !(same_place(a, b, query, topic) || same_place(b, a, query, topic))
        || roles_block
        || !an && !bn
        || shared < 5
        || 2 * shared < aw.len().min(bw.len())
        || common < 3 && !(counting && common == 2 && shared >= 6)
        || !context(a, b)
        || !report(a, an, ameta)
        || !report(b, bn, bmeta)
    {
        return false;
    }
    let (ac, bc) = (&a.tokens[a.claim.clone()], &b.tokens[b.claim.clone()]);
    if separate(ac, bc, options)
        || separate_frame(
            &a.tokens[..a.claim.start],
            &b.tokens[..b.claim.start],
            &a.tokens,
            &b.tokens,
            options,
        )
    {
        return false;
    }
    let (left, right) = (&a.words, &b.words);
    let is_yes_no_aux = |w: &str| {
        matches!(
            w,
            "is" | "was" | "were" | "did" | "does" | "could" | "can" | "do" | "has" | "have" | "had"
        )
    };
    let yes_no = query.first().is_some_and(|t| is_yes_no_aux(&t.text))
        || query
            .windows(2)
            .find(|p| query_text[p[0].end..p[1].start].contains(','))
            .is_some_and(|p| is_yes_no_aux(&p[1].text));
    let (na, nb) = (negated_action(ac, topic), negated_action(bc, topic));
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
        if na.is_none() && nb.is_none() && (matches(x, y) || matches(y, x)) {
            return true;
        }
        return super::semantic::disagree(query, topic, options, yes_no, a, b);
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
        if yes_no
            && match (na, nb) {
                (Some(p), None) => right.contains(&p) || denial(left, right),
                (None, Some(p)) => left.contains(&p) || denial(right, left),
                _ => false,
            }
        {
            return true;
        }
        return super::semantic::disagree(query, topic, options, yes_no, a, b);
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
    if super::semantic::disagree(query, topic, options, yes_no, a, b) {
        return true;
    }
    let asks_quantity = query.iter().any(|t| {
        matches!(
            t.text.as_str(),
            "many" | "much" | "count" | "total" | "time" | "temperature" | "ratio" | "dilution"
        )
    }) || query.iter().any(|t| t.text == "what")
        && query.iter().any(|t| {
            let w = fts::stem(&t.text);
            quantity::scalar_noun(&w) && aw.contains(&w) && bw.contains(&w)
        })
        || query.first().is_some_and(|t| t.text == "what")
            && query.get(1).is_some_and(|t| {
                let w = fts::stem(&t.text);
                aw.contains(&w) && bw.contains(&w)
            });
    asks_quantity && quantity::single_reading(a.text, ac, b.text, bc, topic)
}
