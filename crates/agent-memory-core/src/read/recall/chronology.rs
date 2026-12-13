//! Bounded chronological evidence for factual event questions. The caller has
//! already selected the authorized subject, snapshot and shortlist.

use std::collections::BTreeSet;

use crate::model::{
    enums::Kind,
    feedback::STOP,
    memory::{MemRid, Memory},
};
use crate::text::fts::{self, FtsToken};

use super::{
    dates::{self, NumericDateOrder},
    temporal::{self, DAY},
};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Selection {
    Unsupported,
    Events(Vec<MemRid>),
    Pair([MemRid; 2]),
}

/// Count crossed UTC calendar boundaries, including dates before the epoch.
pub(super) fn elapsed_days(a: i64, b: i64) -> u64 {
    a.div_euclid(DAY).abs_diff(b.div_euclid(DAY))
}

pub(super) fn select(query: &str, now: i64, rows: &[&Memory]) -> Option<Selection> {
    let tokens = fts::unicode61(query);
    let words: Vec<_> = tokens.iter().map(|t| t.text.as_str()).collect();
    let words = words.strip_prefix(&["please"]).unwrap_or(&words);
    if is_planning(words) {
        return None;
    }
    let events = || rows.iter().copied().filter(move |m| m.kind() == Kind::Event && m.valid_from <= now);
    if let Some(pair) = pair_request(words) {
        let Some((left, right)) = pair else {
            return Some(Selection::Unsupported);
        };
        let (left_terms, right_terms) = endpoint_terms(left, right);
        if left_terms.is_empty() || right_terms.is_empty() {
            return Some(Selection::Unsupported);
        }
        let mut left_matches = Vec::new();
        let mut right_matches = Vec::new();
        for event in events() {
            let source = source_clauses(event);
            if source.iter().any(|clause| endpoint_matches(&left_terms, &right_terms, clause))
                && !left_matches.iter().any(|m: &&Memory| m.rid == event.rid)
            {
                left_matches.push(event);
            }
            if source.iter().any(|clause| endpoint_matches(&right_terms, &left_terms, clause))
                && !right_matches.iter().any(|m: &&Memory| m.rid == event.rid)
            {
                right_matches.push(event);
            }
        }
        let ([a], [b]) = (left_matches.as_slice(), right_matches.as_slice()) else {
            return Some(Selection::Unsupported);
        };
        if a.rid == b.rid {
            return Some(Selection::Unsupported);
        }
        let mut pair = [*a, *b];
        pair.sort_unstable_by_key(|m| (m.valid_from, m.rid));
        return Some(Selection::Pair(pair.map(|m| m.rid)));
    }
    if !event_question(words) {
        return None;
    }
    let windows = date_windows(query, &tokens, now)?;
    let subject = words.strip_prefix(&["what", "took", "place"]).unwrap_or(words);
    let subject = if matches!(subject.first(), Some(&("give" | "describe"))) {
        &subject[1..]
    } else {
        subject
    };
    let question_noun = subject
        .iter()
        .position(|&w| w == "did")
        .filter(|_| matches!(subject.first(), Some(&("which" | "what"))));
    let milestone = question_noun.is_some_and(|end| subject[..end].contains(&"milestone"));
    let topic = terms(subject.iter().enumerate().filter_map(|(i, &w)| {
        let generic_category = question_noun.is_some_and(|end| i < end && matches!(w, "activity" | "event" | "milestone"));
        let occurrence = milestone && matches!(w, "finish" | "complete");
        (!calendar_word(subject, i) && !generic_category && !occurrence).then_some(w)
    }));
    let mut matched: Vec<_> = events()
        .filter(|m| windows.iter().any(|&(start, end)| start <= m.valid_from && m.valid_from < end))
        .filter(|m| {
            source_clauses(m).iter().any(|clause| {
                topic.is_subset(clause)
                    && (!milestone
                        || clause.iter().any(|w| {
                            matches!(
                                w.as_str(),
                                "finish"
                                    | "open"
                                    | "reopen"
                                    | "launch"
                                    | "deliver"
                                    | "return"
                                    | "install"
                                    | "restor"
                                    | "approv"
                                    | "submit"
                                    | "accept"
                                    | "award"
                                    | "ship"
                            )
                        }))
            })
        })
        .collect();
    matched.sort_unstable_by_key(|m| (m.valid_from, m.rid));
    matched.dedup_by_key(|m| m.rid);
    let ids = matched.into_iter().map(|m| m.rid).collect::<Vec<_>>();
    Some(if ids.is_empty() {
        Selection::Unsupported
    } else {
        Selection::Events(ids)
    })
}

fn endpoint_terms(left: &[&str], right: &[&str]) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut lhs = terms(left.iter().copied());
    let mut rhs = terms(right.iter().copied());
    // Coordinated gerunds can share an object. A possessive pronoun can
    // carry an object into the other endpoint (“planting the hedge and its removal”).
    if let (Some(a), Some(b)) = (left.first(), right.first()) {
        if lhs.len() == 1 && a.ends_with("ing") && b.ends_with("ing") {
            let action = event_term(b);
            lhs.extend(rhs.iter().filter(|term| **term != action).cloned());
        }
        if a.ends_with("ing") && rhs.len() == 1 && right.contains(&"its") {
            let action = event_term(a);
            rhs.extend(lhs.iter().filter(|term| **term != action).cloned());
        }
    }
    if rhs.len() == 1 && right.contains(&"it") {
        if let Some(head) = left.iter().rev().map(|w| event_term(w)).find(|w| lhs.contains(w)) {
            if lhs.len() > 1 {
                rhs.insert(head);
            }
        }
    }
    (lhs, rhs)
}

fn endpoint_matches(expected: &BTreeSet<String>, other: &BTreeSet<String>, source: &BTreeSet<String>) -> bool {
    if expected.is_subset(source) {
        return true;
    }
    // A report naming a concrete activity can establish the milestone even
    // if the record uses “logged” where the question uses a performance verb.
    // Shared project terms alone cannot distinguish the two endpoints.
    let mut missing = expected.difference(source);
    missing
        .next()
        .is_some_and(|w| matches!(w.as_str(), "appli" | "finish" | "complet" | "perform" | "conduct"))
        && missing.next().is_none()
        && source
            .iter()
            .any(|w| matches!(w.as_str(), "record" | "log" | "document" | "report"))
        && expected.difference(other).filter(|w| source.contains(*w)).take(2).count() == 2
}

fn is_planning(words: &[&str]) -> bool {
    matches!(words.first(), Some(&("remind" | "schedule" | "plan")))
        || words.windows(2).any(|w| {
            matches!(
                w,
                ["remember" | "need" | "want" | "plan", "to"] | ["should" | "will", "i" | "we"] | ["is" | "was", "due"] | ["to", "do"]
            )
        })
}

fn event_question(words: &[&str]) -> bool {
    match words {
        ["what", "happened" | "occurred", ..] | ["what", "took", "place", ..] => true,
        ["what" | "which" | "who" | "where" | "when", rest @ ..] if rest.contains(&"did") => !rest.iter().any(|w| {
            matches!(
                *w,
                "think"
                    | "know"
                    | "prefer"
                    | "want"
                    | "need"
                    | "believe"
                    | "like"
                    | "own"
                    | "live"
                    | "belong"
                    | "mean"
                    | "say"
                    | "cost"
                    | "favorite"
                    | "usual"
            )
        }),
        ["what" | "which" | "list" | "show" | "give" | "recap" | "describe" | "summarize", rest @ ..] => {
            rest.iter().any(|w| matches!(*w, "event" | "events" | "timeline" | "happened"))
        }
        _ => false,
    }
}

/// Recognize a two-event request. The inner `None` represents an incomplete
/// comparison or a request for units that UTC calendar days cannot represent.
type Endpoints<'a, 'q> = (&'a [&'q str], &'a [&'q str]);

fn pair_request<'a, 'q>(words: &'a [&'q str]) -> Option<Option<Endpoints<'a, 'q>>> {
    let has = |w: &str| words.contains(&w);
    let at = |w: &str| words.iter().position(|&x| x == w);
    let between = at("between");
    let from = at("from");
    let choice = at("or").or_else(|| at("versus")).or_else(|| at("vs"));
    let relative = words
        .iter()
        .position(|&w| matches!(w, "before" | "after" | "precede" | "preceded" | "follow" | "followed"))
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
    let counted_time = (words.starts_with(&["how", "many"]) || words.starts_with(&["number", "of"]))
        && words
            .iter()
            .take(5)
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
    if interval {
        let pair = if let Some(i) = between {
            split(i + 1, &["and", "to"])
        } else if let Some(i) = from {
            split(i + 1, &["to", "until", "through"])
        } else if let Some(i) = relative {
            // Endpoints can flank “after”, or follow it on either side of
            // the auxiliary in “How many days after A did B happen?”
            let right = &words[i + 1..];
            if let Some(j) = right.iter().position(|w| matches!(*w, "did" | "was" | "were")) {
                Some((&right[..j], &right[j + 1..]))
            } else {
                Some((&words[..i], right))
            }
        } else if let Some(i) = at("separated").or_else(|| at("separating")) {
            split(i + 1, &["and", "from"])
        } else if has("apart") {
            split(0, &["and", "or"])
        } else {
            return None;
        };
        let unit_prefix = between.or(from).or(relative).map_or(words, |i| &words[..i]);
        return Some(pair.filter(|_| {
            !unit_prefix.iter().any(|w| {
                matches!(
                    *w,
                    "business" | "working" | "hours" | "minutes" | "seconds" | "weeks" | "months" | "years" | "weekdays" | "nights"
                )
            })
        }));
    }
    if chronological || first_event || in_order {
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
                return Some(Some((&words[..i], &words[i + 1..])));
            }
        }
    }
    None
}

fn event_term(w: &str) -> String {
    fts::stem(match w {
        "began" | "begun" | "begin" | "beginning" => "start",
        "completed" | "complete" | "completing" => "finish",
        "bought" | "buying" | "purchased" | "purchase" | "purchasing" => "buy",
        "built" => "build",
        "brought" => "bring",
        "delivery" | "delivering" => "deliver",
        "dried" | "drying" => "dry",
        "found" => "find",
        "gave" | "given" => "give",
        "held" => "hold",
        "left" => "leave",
        "made" => "make",
        "met" => "meet",
        "offline" => "shutdown",
        "paid" => "pay",
        "ran" | "running" => "run",
        "release" | "releasing" | "released" | "returned" | "returning" => "return",
        "saw" | "seen" => "see",
        "sent" => "send",
        "sold" => "sell",
        "spoke" | "spoken" => "speak",
        "taken" | "took" => "take",
        "told" => "tell",
        "went" | "gone" | "going" => "go",
        "wrote" | "written" => "write",
        _ => w,
    })
}

fn terms<'a>(words: impl Iterator<Item = &'a str>) -> BTreeSet<String> {
    words
        .filter(|w| {
            !matches!(
                *w,
                "ago"
                    | "also"
                    | "apart"
                    | "before"
                    | "after"
                    | "calendar"
                    | "came"
                    | "chronological"
                    | "come"
                    | "day"
                    | "days"
                    | "earlier"
                    | "elapsed"
                    | "event"
                    | "events"
                    | "first"
                    | "follow"
                    | "followed"
                    | "gap"
                    | "happen"
                    | "happened"
                    | "happening"
                    | "interval"
                    | "later"
                    | "list"
                    | "long"
                    | "many"
                    | "much"
                    | "next"
                    | "occur"
                    | "occurred"
                    | "occurring"
                    | "order"
                    | "passed"
                    | "precede"
                    | "preceded"
                    | "put"
                    | "recent"
                    | "recap"
                    | "respectively"
                    | "second"
                    | "show"
                    | "span"
                    | "summarize"
                    | "timeline"
                    | "through"
                    | "until"
                    | "versus"
                    | "vs"
                    | "last"
                    | "past"
                    | "previous"
                    | "during"
                    | "over"
                    | "within"
                    | "since"
                    | "between"
                    | "them"
                    | "s"
                    | "both"
            )
        })
        .map(event_term)
        .filter(|stem| !STOP.contains(&stem.as_str()))
        .collect()
}

fn source_clauses(event: &Memory) -> Vec<BTreeSet<String>> {
    event
        .text
        .split_terminator(['.', ';', '!', '?'])
        .filter_map(source_clause)
        .collect()
}

fn source_clause(text: &str) -> Option<BTreeSet<String>> {
    let tokens = fts::unicode61(text);
    let words: Vec<_> = tokens.iter().map(|t| t.text.as_str()).collect();
    if words.is_empty()
        || words.contains(&"never")
        || words.windows(2).any(|w| {
            matches!(
                w,
                ["did" | "was" | "were", "not"]
                    | ["plan" | "planned" | "intend" | "intended", "to"]
                    | ["will", "be"]
                    | ["was" | "is" | "were", "scheduled"]
                    | ["didn" | "wasn" | "weren" | "won", "t"]
            )
        })
    {
        return None;
    }
    let end = words
        .iter()
        .enumerate()
        .skip(2)
        .find(|(_, w)| matches!(**w, "after" | "before"))
        .map_or(words.len(), |(i, _)| i);
    let words = &words[..end];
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
    Some(out)
}

fn is_calendar_start(w: &str) -> bool {
    temporal::month_of(w).is_some()
        || temporal::weekday_of(w).is_some()
        || w.as_bytes().first().is_some_and(u8::is_ascii_digit)
        || matches!(
            w,
            "last" | "this" | "next" | "yesterday" | "today" | "tomorrow" | "tonight" | "noon" | "midnight"
        )
}

fn calendar_word(words: &[&str], i: usize) -> bool {
    let w = words[i];
    let before = i.checked_sub(1).map(|p| words[p]);
    let after = words.get(i + 1).copied();
    temporal::unit_of(w).is_some()
        || temporal::weekday_of(w).is_some()
        || matches!(w, "today" | "tonight" | "yesterday" | "tomorrow" | "weekend")
        || (temporal::month_of(w).is_some()
            && (matches!(
                before,
                Some(
                    "in" | "on"
                        | "of"
                        | "during"
                        | "since"
                        | "after"
                        | "before"
                        | "between"
                        | "last"
                        | "this"
                        | "next"
                        | "from"
                        | "to"
                        | "and"
                        | "through"
                        | "until"
                )
            ) || after.is_some_and(|x| temporal::day_number(x).is_some() || temporal::year_number(x).is_some())))
        || (temporal::number(w).is_some() && after.and_then(temporal::unit_of).is_some())
        || (w.as_bytes().first().is_some_and(u8::is_ascii_digit)
            && (before.is_some_and(|x| is_calendar_start(x) || matches!(x, "on" | "in" | "since" | "between" | "from" | "to"))
                || after.is_some_and(|x| is_calendar_start(x) || x == "of")))
}

fn date_windows(query: &str, tokens: &[FtsToken], now: i64) -> Option<Vec<(i64, i64)>> {
    let part = |start: usize, end: usize| &query[tokens[start].start..tokens[end - 1].end];
    for (i, t) in tokens
        .iter()
        .enumerate()
        .filter(|(_, t)| matches!(t.text.as_str(), "between" | "from"))
    {
        let other = if t.text == "between" {
            &["and"][..]
        } else {
            &["to", "through", "until"][..]
        };
        if let Some(j) = (i + 2..tokens.len().saturating_sub(1)).find(|&j| other.contains(&tokens[j].text.as_str())) {
            let first = one_window(part(i + 1, j), now);
            let second = one_window(part(j + 1, tokens.len()), now);
            if let (Some(first), Some(second)) = (first, second) {
                return Some(match (&first[..], &second[..]) {
                    ([(start, _)], [(_, end)]) if start < end => vec![(*start, *end)],
                    _ => Vec::new(),
                });
            }
        }
    }
    for (i, t) in tokens.iter().enumerate().take(tokens.len().saturating_sub(1)) {
        if !matches!(t.text.as_str(), "since" | "before" | "after") || i.checked_sub(1).is_some_and(|j| tokens[j].text == "day") {
            continue;
        }
        if let Some(bound) = one_window(part(i + 1, tokens.len()), now) {
            return Some(match bound[..] {
                [(start, end)] => {
                    let tomorrow = temporal::day_start(now).saturating_add(DAY);
                    vec![match t.text.as_str() {
                        "before" => (i64::MIN, start),
                        "after" => (end, tomorrow),
                        _ => (start, tomorrow),
                    }]
                }
                _ => Vec::new(),
            });
        }
    }
    one_window(query, now)
}

fn one_window(query: &str, now: i64) -> Option<Vec<(i64, i64)>> {
    // The existing calendar helpers work in milliseconds. Stay clear of
    // arithmetic overflow for clocks outside even timestamp's civil range.
    if now.unsigned_abs() > (i64::MAX - 400_000 * DAY) as u64 {
        return None;
    }
    if let Some(start) = dates::event_date_with_order(query, now, NumericDateOrder::Unspecified) {
        return Some(vec![(start, start + DAY)]);
    }
    let tokens = temporal::words(query);
    let looks_exact = query.split(|c: char| !c.is_ascii_digit() && !matches!(c, '-' | '/')).any(|part| {
        let mut parts = part.split(['-', '/']);
        matches!((parts.next(), parts.next(), parts.next(), parts.next()), (Some(a), Some(b), Some(c), None)
            if !a.is_empty() && !b.is_empty() && !c.is_empty() && (a.len() == 4 || c.len() == 4))
    }) || tokens
        .windows(2)
        .any(|w| temporal::month_of(&w[0]).is_some() && temporal::day_number(&w[1]).is_some())
        || tokens
            .windows(3)
            .any(|w| temporal::day_number(&w[0]).is_some() && w[1] == "of" && temporal::month_of(&w[2]).is_some());
    if looks_exact {
        // An impossible, ambiguous, or future exact date cannot turn into a
        // wider month window. Multiple exact dates need an explicit range.
        return Some(Vec::new());
    }
    let mut windows = temporal::spot(query, now).windows;
    if windows.is_empty() {
        let weekday = tokens
            .windows(2)
            .find_map(|w| (w[0] == "on").then(|| temporal::weekday_of(&w[1])).flatten());
        let weekday = weekday.or_else(|| {
            let [one] = tokens.as_slice() else { return None };
            temporal::weekday_of(one)
        });
        if let Some(weekday) = weekday {
            let start = temporal::day_start(now) - (temporal::weekday(now) - weekday).rem_euclid(7) * DAY;
            windows.push((start, start + DAY));
        }
    }
    (!windows.is_empty()).then_some(windows)
}

#[cfg(test)]
mod tests;
