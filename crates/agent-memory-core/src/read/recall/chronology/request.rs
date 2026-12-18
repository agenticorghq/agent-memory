//! Syntax of explicit two-event comparisons.

use super::{is_calendar_start, FtsToken};

/// Recognize a two-event request. The inner `None` represents an incomplete
/// comparison or a request for units that UTC calendar days cannot represent.
type Endpoints<'a, 'q> = (&'a [&'q str], &'a [&'q str]);

pub(super) struct Pair<'a, 'q> {
    pub scope: &'a [&'q str],
    pub actor: &'a [&'q str],
    pub object: &'a [&'q str],
    pub predicate: Option<&'q str>,
    pub shared_topic: bool,
    pub endpoints: Endpoints<'a, 'q>,
}

pub(super) fn parse<'a, 'q>(query: &str, tokens: &[FtsToken], words: &'a [&'q str]) -> Option<Option<Pair<'a, 'q>>> {
    let gap = |i: usize| &query[tokens[i - 1].end..tokens[i].start];
    if matches!(
        words.first(),
        Some(&("for" | "at" | "on" | "in" | "during" | "over" | "within" | "since" | "last" | "this" | "yesterday"))
    ) {
        if let Some(i) = (1..words.len()).find(|&i| gap(i).contains(',')) {
            if let Some(j) = (i + 1..words.len()).find(|&j| gap(j).contains([':', ','])) {
                let person = match &words[i..j] {
                    ["what" | "which", "came" | "happened" | "occurred" | "was", "first" | "earlier" | "later", "for", actor @ ..]
                        if !actor.is_empty()
                            && tokens[i + 4..j]
                                .iter()
                                .all(|t| query[t.start..t.end].starts_with(char::is_uppercase)) =>
                    {
                        Some(actor)
                    }
                    _ => None,
                };
                if let Some(actor) = person {
                    return Some(split_conjoined(&words[j..]).map(|endpoints| Pair {
                        scope: &words[..i],
                        actor,
                        object: &[],
                        predicate: None,
                        shared_topic: false,
                        endpoints,
                    }));
                }
            }
            if let Some(j) = (i + 1..words.len()).find(|&j| gap(j).contains([':', ','])) {
                if let Some((sub_scope, sub_actor, sub_obj)) = comparison_frame(query, &tokens[i..j], &words[i..j]) {
                    let combined_scope = if sub_scope.is_empty() { &words[..i] } else { sub_scope };
                    return Some(split_conjoined(&words[j..]).map(|endpoints| Pair {
                        scope: combined_scope,
                        actor: sub_actor,
                        object: sub_obj,
                        predicate: None,
                        shared_topic: false,
                        endpoints,
                    }));
                }
            }
            if let Some(endpoints) = pair_request(&words[i..]) {
                return Some(endpoints.map(|endpoints| Pair {
                    scope: &words[..i],
                    actor: &[],
                    object: &[],
                    predicate: None,
                    shared_topic: false,
                    endpoints,
                }));
            }
        }
    }
    if let Some(i) = (1..words.len()).find(|&i| gap(i).contains([':', ','])) {
        let (frame, endpoints) = words.split_at(i);
        // A fronted comparison names both events before the question.
        // A place or time following the measure qualifies both of them.
        if let Some(events) = frame.strip_prefix(&["between"]) {
            if matches!(endpoints.first(), Some(&("how" | "what" | "which")))
                && endpoints
                    .iter()
                    .any(|w| matches!(*w, "days" | "earlier" | "later" | "first" | "elapsed" | "interval"))
            {
                if unsupported_units(endpoints) {
                    return Some(None);
                }
                let start = endpoints.iter().position(|w| matches!(*w, "at" | "on" | "in" | "during" | "for"));
                return Some(split_conjoined(events).map(|endpoints_pair| Pair {
                    scope: start.map_or(&[][..], |index| &endpoints[index..]),
                    actor: &[],
                    object: &[],
                    predicate: None,
                    shared_topic: false,
                    endpoints: endpoints_pair,
                }));
            }
        }
        if let Some(first) = frame.strip_prefix(&["when"]) {
            if let Some(second) = endpoints.strip_prefix(&["had"]).filter(|w| w.contains(&"already")) {
                return Some(Some(Pair {
                    scope: &[],
                    actor: &[],
                    object: &[],
                    predicate: None,
                    shared_topic: false,
                    endpoints: (first, second),
                }));
            }
        }
        if let Some((scope, actor, object)) = comparison_frame(query, tokens, frame) {
            return Some(split_conjoined(endpoints).map(|endpoints| Pair {
                scope,
                actor,
                object,
                predicate: None,
                shared_topic: false,
                endpoints,
            }));
        }
    }
    if matches!(words, ["how", "should" | "must" | "can", ..]) {
        if let Some(end) = words.windows(2).position(|w| w == ["be", "ordered"]).filter(|&i| i > 3) {
            let scope = words[end + 2..]
                .first()
                .is_some_and(|w| matches!(*w, "in" | "for" | "on" | "at" | "during"))
                .then_some(&words[end + 2..])
                .unwrap_or(&[]);
            return Some(split_conjoined(&words[2..end]).map(|endpoints| Pair {
                scope,
                actor: &[],
                object: &[],
                predicate: None,
                shared_topic: false,
                endpoints,
            }));
        }
    }
    if let Some((start, predicate)) = order_noun_prefix(words) {
        let tail = words[start..].strip_suffix(&["in", "order"]).unwrap_or(&words[start..]);
        return Some(split_conjoined(tail).map(|(left, right)| {
            let right_start = words.len() - right.len() - usize::from(tail.len() != words.len() - start) * 2;
            let (right, scope, actor) = shared_context(query, &tokens[right_start..right_start + right.len()], right);
            Pair {
                scope,
                actor,
                object: &[],
                predicate,
                shared_topic: !scope.is_empty(),
                endpoints: (left, right),
            }
        }));
    }
    contextual_pair(query, tokens, words).or_else(|| pair_request(words)).map(|pair| {
        pair.map(|(left, right)| {
            // Trailing possessive scope on an order command ("Give the order of A and B for X's Y"):
            let (right, scope) =
                if !left.contains(&"s") && matches!(words.first(), Some(&("give" | "show" | "list" | "sequence" | "put" | "place"))) {
                    if let Some(pos) = right.iter().position(|w| *w == "for") {
                        if pos >= 2 && right[pos + 1..].contains(&"s") {
                            (&right[..pos], &right[pos..])
                        } else {
                            (right, &[][..])
                        }
                    } else {
                        (right, &[][..])
                    }
                } else {
                    (right, &[][..])
                };
            Pair {
                scope,
                actor: &[],
                object: &[],
                predicate: None,
                shared_topic: false,
                endpoints: (left, right),
            }
        })
    })
}

fn order_noun_prefix<'q>(words: &[&'q str]) -> Option<(usize, Option<&'q str>)> {
    match words {
        ["what", "is" | "was", "the", "order" | "sequence", "of" | "between", ..] => Some((5, None)),
        ["what", "is" | "was", "the", modifier, "order" | "sequence", "of" | "between", ..] => {
            let pred = (!matches!(
                *modifier,
                "chronological" | "date" | "time" | "exact" | "correct" | "right" | "actual"
            ))
            .then_some(*modifier);
            Some((6, pred))
        }
        ["in", "what", "order", "were" | "did", ..] => Some((4, None)),
        ["in", "what", "order", "should" | "can" | "could" | "do" | "would", "i" | "we", "log" | "record" | "list" | "put" | "place" | "enter" | "order", ..] => {
            Some((6, None))
        }
        ["what", "were" | "are", "the", "two", "dates", "for", ..] if words.ends_with(&["in", "order"]) => Some((6, None)),
        ["what", "dates", "did", ..] => Some((3, None)),
        _ => None,
    }
}

/// A restrictive clause can identify the object common to both episodes.
/// With an implicit relative pronoun, require a written proper name before the
/// finite clause. An ordinary adjunct remains attached to its own endpoint.
fn shared_context<'a, 'q>(query: &str, tokens: &[FtsToken], words: &'a [&'q str]) -> (&'a [&'q str], &'a [&'q str], &'a [&'q str]) {
    let unchanged = (words, &words[0..0], &words[0..0]);
    let Some(copula) = words
        .windows(2)
        .rposition(|w| matches!(w[0], "is" | "was" | "are" | "were") && w[1].len() > 4 && w[1].ends_with("ing"))
    else {
        return unchanged;
    };
    let subject = words[..copula]
        .iter()
        .rposition(|w| matches!(*w, "that" | "which"))
        .map(|i| (i, i + 1))
        .or_else(|| {
            let name = tokens[..copula]
                .iter()
                .rposition(|t| !query[t.start..t.end].chars().next().is_some_and(char::is_uppercase))?
                + 1;
            (name < copula).then_some((name, name))
        });
    let Some((end, actor)) = subject.filter(|&(end, actor)| end > 2 && actor < copula) else {
        return unchanged;
    };
    let Some(i) = words[1..end]
        .iter()
        .rposition(|w| matches!(*w, "on" | "in" | "at" | "for" | "with"))
    else {
        return unchanged;
    };
    (&words[..i + 1], &words[i + 2..end], &words[actor..copula])
}

type Frame<'a, 'q> = (&'a [&'q str], &'a [&'q str], &'a [&'q str]);

fn comparison_frame<'a, 'q>(query: &str, tokens: &[FtsToken], words: &'a [&'q str]) -> Option<Frame<'a, 'q>> {
    match words {
        ["what" | "which", "came" | "happened" | "occurred" | "was", "first" | "earlier" | "later", scope @ ..] => {
            if let Some(rest) = scope.strip_prefix(&["for"]) {
                if let Some(split) = rest.iter().position(|w| matches!(*w, "on" | "in" | "at" | "during")) {
                    let base = words.len() - rest.len();
                    if split > 0
                        && tokens[base..base + split]
                            .iter()
                            .all(|t| query[t.start..t.end].starts_with(char::is_uppercase))
                    {
                        return Some((&rest[split..], &rest[..split], &[]));
                    }
                }
            }
            Some((scope, &[], &[]))
        }
        ["what" | "which", "did", rest @ ..] => {
            let i = rest.windows(2).position(|w| w == ["do", "first"])?;
            let scope = &rest[i + 2..];
            let object = scope.strip_prefix(&["with"]).unwrap_or(&[]);
            Some((scope, &rest[..i], object))
        }
        ["put" | "place" | "list" | "arrange", scope @ .., "in", "order"] => Some((scope, &[], &[])),
        _ => None,
    }
}

fn contextual_pair<'a, 'q>(query: &str, tokens: &[FtsToken], words: &'a [&'q str]) -> Option<Option<Endpoints<'a, 'q>>> {
    let breaks: Vec<_> = tokens
        .windows(2)
        .enumerate()
        .filter_map(|(i, pair)| {
            let gap = &query[pair[0].end..pair[1].start];
            (gap.ends_with(char::is_whitespace) && gap.contains(['.', '!', '?', ';'])).then_some(i + 1)
        })
        .collect();
    let &last = breaks.last()?;
    let (context, question) = words.split_at(last);
    let (units, refers_to_dates) = match question {
        ["in", "what", "order", "did" | "were", "they", ..] | ["which", "came" | "happened", "first", ..] => (&[][..], true),
        ["how", "many", tail @ ..] if tail.contains(&"between") || tail.contains(&"separated") => {
            let marker = tail.iter().position(|w| matches!(*w, "between" | "separated"))?;
            if !tail[..marker].contains(&"days") && !unsupported_units(&tail[..marker]) {
                return None;
            }
            (
                &tail[..marker],
                matches!(
                    &tail[marker + 1..],
                    ["them"]
                        | ["the" | "those" | "these", "dates" | "events" | "two"]
                        | ["the" | "those" | "these", "two", "events" | "dates"]
                ),
            )
        }
        ["how", "long", "between", "them"] => (&[][..], true),
        _ => return None,
    };
    if !refers_to_dates {
        return None;
    }
    if unsupported_units(units) {
        return Some(None);
    }
    let prior = breaks.iter().rev().nth(1).copied().unwrap_or(0);
    let mentioned = &context[prior..];
    let mut separators = mentioned.iter().enumerate().filter(|(_, w)| matches!(**w, "and" | "versus" | "vs"));
    let pair = match (separators.next(), separators.next()) {
        (Some((i, _)), None) => Some((&mentioned[..i], &mentioned[i + 1..])),
        (None, None) if prior > 0 => {
            let earlier = breaks.iter().rev().nth(2).copied().unwrap_or(0);
            Some((&context[earlier..prior], mentioned))
        }
        _ => None,
    };
    Some(pair)
}

fn unsupported_units(words: &[&str]) -> bool {
    words.iter().any(|w| {
        matches!(
            *w,
            "business" | "working" | "hours" | "minutes" | "seconds" | "weeks" | "months" | "years" | "weekdays" | "nights"
        )
    })
}

/// Whether a directional interval places the first written endpoint first in time.
pub(super) fn interval_order(words: &[&str], (left, right): Endpoints<'_, '_>) -> Option<bool> {
    if !words.iter().any(|w| matches!(*w, "days" | "interval" | "elapsed" | "duration"))
        && !words.starts_with(&["how", "long"])
        && !words.starts_with(&["how", "much", "time"])
    {
        return None;
    }
    let starts = |part: &[&str]| {
        let first = part.first()?;
        words.iter().position(|w| std::ptr::eq(w, first))
    };
    let start = starts(left)?;
    let end = starts(right)?;
    let between = words.get(start + left.len()..end)?;
    match (start.checked_sub(1).map(|i| words[i]), between) {
        (Some("after" | "from"), _) => Some(true),
        (Some("before"), _) => Some(false),
        (_, ["before" | "until", ..]) => Some(true),
        (_, ["after", ..]) => Some(false),
        _ => None,
    }
}

fn pair_request<'a, 'q>(words: &'a [&'q str]) -> Option<Option<Endpoints<'a, 'q>>> {
    let has = |w: &str| words.contains(&w);
    let at = |w: &str| words.iter().position(|&x| x == w);
    let between = at("between");
    let from = at("from");
    let choice = at("or").or_else(|| at("versus")).or_else(|| at("vs"));
    let relative = words
        .windows(2)
        .position(|pair| {
            matches!(pair[0], "before" | "after" | "precede" | "preceded" | "follow" | "followed") && !is_calendar_start(pair[1])
        })
        .or_else(|| {
            words
                .windows(2)
                .position(|w| matches!(w, ["earlier" | "later", "than"]))
                .map(|i| i + 1)
        });
    let chronological = has("earlier") || has("later") || has("chronological");
    let first_event = matches!(words, ["what" | "which", "was" | "came" | "happened" | "occurred", "first", ..])
        || has("first")
            && words.iter().any(|&w| {
                matches!(
                    w,
                    "came" | "come" | "occur" | "occurred" | "happen" | "happened" | "event" | "events"
                )
            });
    let in_order = words.starts_with(&["in", "what", "order"]) || words.starts_with(&["what", "order"]);
    let counted_time =
        (words.starts_with(&["how", "many"]) || words.starts_with(&["for", "how", "many"]) || words.starts_with(&["number", "of"]))
            && words
                .iter()
                .take(6)
                .any(|&w| matches!(w, "days" | "hours" | "minutes" | "seconds" | "weeks" | "months" | "years"));
    let temporal_gap = (has("gap") || has("span")) && (has("time") || has("days") || has("calendar"));
    let interval = temporal_gap
        || words
            .iter()
            .any(|&w| matches!(w, "interval" | "duration" | "elapsed" | "apart" | "separated" | "separating"))
        || words.starts_with(&["how", "long"])
        || words.starts_with(&["how", "much", "time"])
        || words.starts_with(&["days", "between"])
        || (counted_time && !has("ago"));
    let split = |start: usize, separators: &[&str]| {
        let cut = words[start..].iter().position(|w| separators.contains(w))? + start;
        Some((&words[start..cut], &words[cut + 1..]))
    };
    if let Some(after) = words.strip_prefix(&["was"]).or_else(|| words.strip_prefix(&["were"])) {
        if let Some(i) = after.windows(2).position(|w| w == ["already", "when"]) {
            if i >= 2 && after.len() > i + 3 {
                return Some(Some((&words[..i + 1], &after[i + 2..])));
            }
        }
    }
    if let Some(after) = words.strip_prefix(&["by", "the", "time"]) {
        if let Some(i) = after.iter().position(|w| *w == "had") {
            let earlier = &after[i + 1..];
            if earlier.contains(&"already") {
                return Some(Some((&after[..i], earlier)));
            }
        }
    }
    let explicit_order = match words {
        ["give" | "show" | "list", "the", "order", "of", rest @ ..] | ["sequence", rest @ ..] => Some(rest),
        ["can" | "could" | "would", "you", "give" | "show" | "list", "the", "order", "of", rest @ ..] => Some(rest),
        _ => None,
    }
    .map(|rest| {
        rest.strip_suffix(&["for", "me"])
            .or_else(|| rest.strip_suffix(&["please"]))
            .unwrap_or(rest)
    });
    if let Some(endpoints) = explicit_order {
        if let Some((left, right)) = split_conjoined(endpoints) {
            return Some(Some((left, right)));
        }
    }
    if matches!(words, ["which", "date", "was", ..]) {
        if let Some((left, right)) = split_conjoined(&words[3..]) {
            let right = right.strip_prefix(&["which", "was"]).unwrap_or(right);
            return Some(Some((left, right)));
        }
    }
    let order_command = match words {
        ["put" | "place" | "order" | "arrange" | "sort" | "list" | "show", ..] => Some(1),
        ["can" | "could" | "would", "you", "put" | "place" | "order" | "arrange" | "sort" | "list" | "show", ..] => Some(3),
        _ => None,
    };
    if let Some(start) = order_command {
        let end = words
            .windows(4)
            .position(|w| matches!(w, ["from", "earliest", "to", "latest"] | ["from", "latest", "to", "earliest"]))
            .or_else(|| {
                words
                    .windows(3)
                    .position(|w| matches!(w, ["in", "chronological" | "date" | "time", "order"]))
            })
            .or_else(|| {
                words
                    .windows(2)
                    .position(|w| matches!(w, ["in", "order"] | ["by", "date" | "time"]))
            });
        if let Some(end) = end.filter(|end| *end > start) {
            return Some(split_conjoined(&words[start..end]));
        }
    }
    if interval {
        let separator = at("separated").or_else(|| at("separating"));
        let pair = if let Some(i) = between {
            split(i + 1, &["and"]).or_else(|| split(i + 1, &["to"]))
        } else if let Some(i) = separator.filter(|i| from.is_none_or(|f| *i < f)) {
            split(i + 1, &["and", "from"])
        } else if let Some(i) = from {
            split(i + 1, &["to", "until", "through"])
        } else if let Some(i) = relative {
            // Endpoints can flank “after”, or follow it on either side of
            // the auxiliary in “How many days after A did B happen?”
            let right = &words[i + 1..];
            if let Some(j) = right.iter().position(|w| matches!(*w, "before" | "after" | "until")) {
                Some((&right[..j], &right[j + 1..]))
            } else if let Some(j) = right
                .iter()
                .position(|w| *w == "did")
                .or_else(|| right.iter().rposition(|w| matches!(*w, "was" | "were")))
                .filter(|&j| j >= 2 && right.len() - j >= 3)
            {
                Some((&right[..j], &right[j..]))
            } else {
                let left = match &words[..i] {
                    ["for", "how", "many", "days", "was" | "were" | "did", rest @ ..]
                    | ["how", "many", "days", "was" | "were" | "did", rest @ ..] => rest,
                    other => other,
                };
                Some((left, right))
            }
        } else if has("apart") {
            split(0, &["and", "or"])
        } else {
            return None;
        };
        let unit_end = [between, from, relative, separator].into_iter().flatten().min();
        let unit_prefix = unit_end.map_or(words, |i| &words[..i]);
        return Some(pair.filter(|_| !unsupported_units(unit_prefix)));
    }
    if chronological || first_event || in_order {
        if let Some(start) = between.map(|i| i + 1) {
            if let Some(end) = words[start..].iter().position(|w| matches!(*w, "which" | "what")) {
                return Some(split_conjoined(&words[start..start + end]));
            }
        }
        if let Some(i) = choice {
            return Some(Some((&words[..i], &words[i + 1..])));
        }
        if in_order || first_event || has("chronological") {
            // A first occurrence may be a one-event window, as in “What
            // happened first yesterday?” Leave it to the window path.
            if choice.is_none() && !has("and") && !in_order && !has("chronological") {
                return None;
            }
            return Some(split(0, &["and"]));
        }
    }
    if matches!(words.first(), Some(&("did" | "was" | "were"))) {
        if let Some(i) = relative {
            if words.get(i + 1).is_some_and(|w| !is_calendar_start(w)) {
                let right = &words[i + 1..];
                let right = match right {
                    ["or", "before" | "after", rest @ ..] => rest,
                    _ => right,
                };
                return Some(Some((&words[..i], right)));
            }
        }
    }
    None
}

fn split_conjoined<'a, 'q>(words: &'a [&'q str]) -> Option<Endpoints<'a, 'q>> {
    let mut separators = words
        .iter()
        .enumerate()
        .filter(|(_, w)| matches!(**w, "and" | "or" | "versus" | "vs"));
    let (i, _) = separators.next()?;
    separators.next().is_none().then_some((&words[..i], &words[i + 1..]))
}
