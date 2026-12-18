//! Bounded chronological evidence for factual event questions. The caller has
//! already selected the authorized subject, snapshot and shortlist.

use std::collections::BTreeSet;

mod align;
mod occurrence;
mod pair;
mod request;
mod requested;
mod roles;
mod source;

use source::{source_clauses, Assertion};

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
    Retrieve,
    Unsupported,
    Events(Vec<MemRid>),
    Pair([MemRid; 2]),
    Observations([MemRid; 2]),
}

/// Count crossed UTC calendar boundaries, including dates before the epoch.
pub(super) fn elapsed_days(a: i64, b: i64) -> u64 {
    a.div_euclid(DAY).abs_diff(b.div_euclid(DAY))
}

#[cfg(test)]
pub(super) fn select(query: &str, now: i64, rows: &[&Memory]) -> Option<Selection> {
    select_with(query, now, rows, &super::decision::semantic::SpanAligner::disabled())
}

pub(super) fn select_with(
    query: &str,
    now: i64,
    rows: &[&Memory],
    aligner: &super::decision::semantic::SpanAligner<'_>,
) -> Option<Selection> {
    let tokens = fts::unicode61(query);
    let words: Vec<_> = tokens.iter().map(|t| t.text.as_str()).collect();
    let words = words.strip_prefix(&["please"]).unwrap_or(&words);
    if is_planning(words) {
        return None;
    }
    let events_vec: Vec<&Memory> = rows
        .iter()
        .copied()
        .filter(move |m| m.kind() == Kind::Event && m.valid_from <= now)
        .collect();
    let events = || events_vec.iter().copied();
    let tokens = &tokens[tokens.len() - words.len()..];
    if let Some(pair) = pair::select(query, tokens, words, now, events(), aligner) {
        return Some(pair);
    }
    // When the date is the unknown, a mention of a month can qualify
    // the event described inside a later observation. Treat that date as
    // retrieval context, not a hard window on the observation timestamp.
    let asks_date = matches!(
        words,
        ["what" | "which", "date" | "day", ..]
            | ["what" | "which", "is" | "was", "the", "date" | "day", ..]
            | ["on", "what" | "which", "date" | "day", ..]
    );
    // An aggregate can require multiple observations. Only raw event
    // histories take this route. Explicit comparisons took precedence,
    // and ordinary individual facts must still prove a requested count.
    // A copular duration ("how many weeks was it closed?") asks
    // about a state. Summing observations would change the question.
    let state_duration = words.windows(4).any(|p| {
        matches!(p,
            ["how", "many", unit, "was" | "were" | "is" | "are" | "has" | "have" | "had"] if temporal::unit_of(unit).is_some()
        )
    });
    if state_duration {
        if let Some(ids) = align::state_duration_pair(words, &events_vec) {
            return Some(Selection::Observations(ids));
        }
    }
    let aggregate = !state_duration && words.windows(2).any(|p| p == ["how", "many"])
        || words
            .iter()
            .any(|w| matches!(*w, "total" | "sum" | "combined" | "altogether" | "average"));
    if (asks_date || aggregate) && !rows.is_empty() && rows.iter().all(|m| m.kind() == Kind::Event) {
        return Some(Selection::Retrieve);
    }
    let (subject, focused) = window_request(words)?;
    let windows = date_windows(query, tokens, now)?;
    let question_noun = subject
        .iter()
        .position(|&w| w == "did")
        .filter(|_| matches!(subject.first(), Some(&("which" | "what"))));
    let completed = question_noun.and_then(|i| subject[i + 1..].windows(2).position(|p| p == ["get", "done"]).map(|j| i + 1 + j));
    let milestone = question_noun.is_some_and(|end| {
        subject[..end].contains(&"milestone")
            || subject[end + 1..]
                .iter()
                .any(|w| matches!(*w, "finish" | "complete" | "accomplish"))
    });
    let topic = terms(subject.iter().enumerate().filter_map(|(i, &w)| {
        let generic_category = question_noun
            .is_some_and(|end| i < end && matches!(w, "activity" | "event" | "milestone" | "work" | "change" | "part" | "step" | "task"));
        let generic_change = question_noun.is_some_and(|end| i > end && w == "make" && subject[..end].contains(&"change"));
        let occurrence = milestone && matches!(w, "finish" | "complete" | "accomplish" | "reach");
        let wrapper = focused && matches!(w, "dated" | "held" | "only" | "entry" | "record")
            || completed.is_some_and(|j| i == j || i == j + 1)
            || question_noun.is_some_and(|end| i > end && w == "handle")
            || matches!(w, "regarding" | "off" | "up");
        (!calendar_word(subject, i) && !generic_category && !generic_change && !occurrence && !wrapper).then_some(w)
    }));
    if focused && topic.is_empty() {
        return Some(Selection::Unsupported);
    }
    let names_occurrence =
        focused && words.first() == Some(&"did") && subject.windows(2).any(|p| matches!(p, ["have", "its" | "the" | "a"]));
    let action = |subject: &[&str]| {
        let subject: Vec<_> = subject
            .iter()
            .enumerate()
            .filter_map(|(i, &w)| (!calendar_word(subject, i)).then_some(w))
            .collect();
        source::requested_action(&subject)
    };
    let action = if focused && words.first() == Some(&"did") && !names_occurrence {
        action(subject)
    } else if !milestone && completed.is_none() && words.starts_with(&["what", "did"]) && !words.contains(&"do") {
        // The unknown can be the patient of a named action. Preserve the
        // actor when the query says “What did Kim sign off on yesterday?”
        action(&words[1..]).filter(|action| !action.actor.is_empty())
    } else {
        None
    };
    let actor = question_noun.and_then(|start| {
        let rest = &subject[start + 1..];
        let end = completed.map(|i| i - start - 1).or_else(|| {
            rest.iter()
                .position(|w| matches!(*w, "do" | "complete" | "finish" | "accomplish" | "make" | "reach" | "handle"))
        });
        if let Some(end) = end {
            return Some(terms(
                rest[..end]
                    .iter()
                    .copied()
                    .enumerate()
                    .filter_map(|(i, w)| (!calendar_word(rest, i)).then_some(w)),
            ));
        }
        // Embedded indirect question: "what <Actor> did to/with <Obj> yesterday?"
        if start > 1 && subject[0] == "what" && subject[start] == "did" {
            let embedded = terms(
                subject[1..start]
                    .iter()
                    .copied()
                    .enumerate()
                    .filter_map(|(i, w)| (!calendar_word(&subject[1..start], i)).then_some(w)),
            );
            if !embedded.is_empty() {
                return Some(embedded);
            }
        }
        None
    });
    let target = question_noun.and_then(|i| {
        let rest = &subject[i + 1..];
        let i = rest.windows(2).position(|w| matches!(w, ["do", "to" | "with"]))?;
        let with = rest[i + 1] == "with";
        let rest = &rest[i + 2..];
        // "do to protect his raspberries" / "do to wrap up X" is an infinitive purpose clause,
        // NOT "do to <object>". Require a determiner or proper noun after "do to".
        if !with
            && !rest
                .first()
                .is_some_and(|w| matches!(*w, "the" | "a" | "an" | "his" | "her" | "their" | "its" | "this" | "that"))
        {
            return None;
        }
        let target: Vec<_> = rest
            .iter()
            .enumerate()
            .take_while(|(i, w)| !calendar_word(rest, *i) && !matches!(**w, "for" | "at" | "in"))
            .map(|(_, &w)| w)
            .collect();
        let object = source::shared_object(&target);
        object.1.is_some().then_some((object, with))
    });
    let matches_action = |observed: &source::Action, local: &BTreeSet<String>| {
        action.as_ref().is_some_and(|action| {
            let approval_doc = observed.object.iter().any(|w| {
                matches!(
                    w.as_str(),
                    "certif" | "approv" | "accept" | "releas" | "permit" | "readi" | "clearance"
                )
            });
            let pred_ok = action.matches(observed)
                || (action.actor == observed.actor
                    && ((action.wording.contains("sign") && observed.predicate == "sign" && approval_doc)
                        || (subject.windows(2).any(|w| w == ["put", "up"])
                            && matches!(observed.predicate.as_str(), "post" | "hang" | "mount" | "instal"))));
            pred_ok && topic.iter().all(|term| local.contains(term) || action.wording.contains(term))
        })
    };
    let mut denials = BTreeSet::new();
    let mut matched: Vec<_> = events()
        .filter(|m| windows.iter().any(|&(start, end)| start <= m.valid_from && m.valid_from < end))
        .filter(|m| {
            let clauses = source_clauses(m);
            if clauses.iter().any(|clause| {
                clause.assertion == Assertion::Denial && clause.actions.iter().any(|(observed, local)| matches_action(observed, local))
            }) {
                denials.insert(m.valid_from.div_euclid(DAY));
            }
            clauses.iter().any(|clause| {
                clause.assertion == Assertion::Event
                    && clause
                        .actions
                        .iter()
                        .any(|(action, _)| action.date != occurrence::DayProof::Unverified)
                    && action.as_ref().map_or_else(
                        || {
                            let literal_ok = topic.is_subset(&clause.literal)
                                && (!names_occurrence
                                    // A passive completion can be rewritten as a
                                    // verb in the action index. Keep the original
                                    // activity label available for named lookups.
                                    || clause.date != occurrence::DayProof::Unverified
                                        && !clause.completed.is_empty()
                                        && clause.completed.iter().all(|w| topic.contains(w))
                                    || clause.actions.iter().any(|(a, _)| {
                                        a.date != occurrence::DayProof::Unverified && topic.iter().any(|w| a.asserts_label(w))
                                    }))
                                && actor.as_ref().is_none_or(|actor| {
                                    actor.is_empty()
                                        || clause.actions.iter().any(|(action, local)| {
                                            action.date != occurrence::DayProof::Unverified
                                                && &action.actor == actor
                                                && topic.is_subset(local)
                                                && target.as_ref().is_none_or(|((anchors, head), with)| {
                                                    let companion_subject = *with
                                                        && m.text.contains(". ")
                                                        && m.text.split_once(". ").is_some_and(|(s0, _)| {
                                                            let s0_terms = terms(fts::unicode61(s0).iter().map(|t| t.text.as_str()));
                                                            anchors.is_subset(&s0_terms)
                                                        });
                                                    (head == &action.head && anchors.is_subset(&action.object))
                                                        || companion_subject
                                                        || action.arguments.iter().any(|arg| {
                                                            (arg.target()
                                                                || *with && arg.instrument()
                                                                || arg.alternative_object(&action.predicate))
                                                                && arg.matches_head(head.as_deref(), anchors)
                                                        })
                                                })
                                        })
                                });
                            literal_ok
                                || !focused
                                    && !names_occurrence
                                    && target.is_none()
                                    && align::window_topic_matches(subject, &topic, actor.as_ref(), clause, m, &events_vec, aligner)
                        },
                        |_| {
                            clause.actions.iter().any(|(observed, local)| {
                                observed.date != occurrence::DayProof::Unverified && matches_action(observed, local)
                            })
                        },
                    )
                    && (!milestone || align::is_completed_event(clause, &m.text))
            })
        })
        .collect();
    matched.retain(|m| !denials.contains(&m.valid_from.div_euclid(DAY)));
    matched.sort_unstable_by_key(|m| (m.valid_from, m.rid));
    matched.dedup_by_key(|m| m.rid);
    let ids = matched.into_iter().map(|m| m.rid).collect::<Vec<_>>();
    Some(if ids.is_empty() {
        Selection::Unsupported
    } else {
        Selection::Events(ids)
    })
}

fn is_planning(words: &[&str]) -> bool {
    if words.starts_with(&["in", "what", "order"]) {
        return false;
    }
    matches!(words.first(), Some(&("remind" | "schedule" | "plan")))
        || words.windows(2).any(|w| {
            matches!(
                w,
                ["remember" | "need" | "want" | "plan", "to"] | ["should" | "will", "i" | "we"] | ["is" | "was", "due"] | ["to", "do"]
            )
        })
}

fn window_request<'a, 'q>(words: &'a [&'q str]) -> Option<(&'a [&'q str], bool)> {
    // A fronted date is still read by date_windows. The following clause
    // determines whether this is a lookup and what evidence it needs.
    let words = match words {
        ["do", "you", "remember" | "know" | "recall", rest @ ..] => rest,
        ["can" | "could", "you", "tell", "me", rest @ ..] => rest,
        _ => words,
    };
    let fronted = matches!(
        words,
        [
            "on" | "in" | "during" | "within" | "over" | "since" | "last" | "this" | "yesterday" | "today" | "looking",
            ..
        ]
    ) || matches!(words, [count, unit, "ago" | "before" | "after", ..] if
            (temporal::number(count).is_some() || *count == "the") && temporal::unit_of(unit).is_some());
    if fronted {
        if let Some(i) = words
            .iter()
            .position(|w| matches!(*w, "what" | "which" | "did" | "was" | "were" | "do"))
        {
            return window_request(&words[i..]);
        }
    }
    match words {
        ["what", "happened" | "occurred", rest @ ..] | ["what", "took", "place", rest @ ..] => Some((rest, false)),
        ["was" | "were", "there", rest @ ..] => Some((rest, true)),
        ["was" | "were", rest @ ..] if rest.iter().any(|w| matches!(*w, "held" | "performed" | "conducted")) => Some((rest, true)),
        ["can" | "could" | "would", "you", "find" | "retrieve" | "show", rest @ ..] => Some((rest, true)),
        ["find" | "retrieve", rest @ ..] => Some((rest, true)),
        ["what", "is" | "was", "the", "record", "of", rest @ ..]
        | ["do" | "does" | "did", "we" | "you", "have", "a" | "the", "record", "of", rest @ ..] => Some((rest, true)),
        ["did", rest @ ..] if !state_question(rest) => Some((rest, true)),
        ["i", "d" | "would", "like", rest @ ..] => {
            let end = rest.iter().position(|w| *w == "dated")?;
            let entry = rest[..end].iter().position(|w| matches!(*w, "event" | "entry" | "record"))?;
            // These are retrieval nouns in a request for a dated record.
            (entry > 0).then_some((rest, true))
        }
        ["what" | "which" | "who" | "where" | "when", rest @ ..] if rest.contains(&"did") && !state_question(rest) => Some((words, false)),
        ["what" | "which" | "list" | "show" | "give" | "recap" | "describe" | "summarize", rest @ ..]
            if rest.iter().any(|w| matches!(*w, "event" | "events" | "timeline" | "happened")) =>
        {
            Some((rest, false))
        }
        _ => None,
    }
}

fn state_question(words: &[&str]) -> bool {
    words.iter().any(|w| {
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
    })
}

fn event_term(w: &str) -> String {
    fts::stem(match w {
        "began" | "begun" | "begin" | "beginning" => "start",
        "completed" | "complete" | "completing" => "finish",
        "bought" | "buying" | "purchased" | "purchase" | "purchasing" => "buy",
        "built" => "build",
        "brought" => "bring",
        "delivery" | "delivering" => "deliver",
        "drew" | "drawn" => "draw",
        "dried" | "drying" => "dry",
        "drove" | "driven" => "drive",
        "dug" => "dig",
        "flew" | "flown" => "fly",
        "found" => "find",
        "gave" | "given" => "give",
        "held" => "hold",
        "hung" => "hang",
        "kept" => "keep",
        "laid" | "laying" => "lay",
        "left" => "leave",
        "lent" => "lend",
        "lit" => "light",
        "made" => "make",
        "met" => "meet",
        "offline" => "shutdown",
        "paid" => "pay",
        "publication" => "publish",
        "ran" | "running" => "run",
        "release" | "releasing" | "released" | "returned" | "returning" => "return",
        "saw" | "seen" => "see",
        "sent" => "send",
        "sold" => "sell",
        "spent" => "spend",
        "spoke" | "spoken" => "speak",
        "swept" => "sweep",
        "taken" | "took" => "take",
        "told" => "tell",
        "went" | "gone" | "going" => "go",
        "wove" | "woven" => "weave",
        "wrote" | "written" => "write",
        _ => w,
    })
}

fn terms<'a>(words: impl Iterator<Item = &'a str>) -> BTreeSet<String> {
    words
        .filter(|w| !STOP.contains(w))
        .filter(|w| {
            !matches!(
                *w,
                "ago"
                    | "already"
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
                    | "his"
            )
        })
        .map(event_term)
        .filter(|stem| !STOP.contains(&stem.as_str()))
        .collect()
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
    let start = tokens.first()?.start;
    let end = tokens.last()?.end;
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
        if !matches!(t.text.as_str(), "since" | "before" | "after")
            || i.checked_sub(1).is_some_and(|j| matches!(tokens[j].text.as_str(), "day" | "days"))
        {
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
    one_window(&query[start..end], now)
}

fn one_window(query: &str, now: i64) -> Option<Vec<(i64, i64)>> {
    // The existing calendar helpers work in milliseconds. Stay clear of
    // arithmetic overflow for clocks outside even timestamp's civil range.
    if now.unsigned_abs() > (i64::MAX - 400_000 * DAY) as u64 {
        return None;
    }
    let tokens = temporal::words(query);
    if let Some(window) = relative_day(&tokens, now) {
        return Some(window.into_iter().collect());
    }
    if tokens
        .windows(3)
        .any(|w| temporal::number(&w[0]).is_some() && temporal::unit_of(&w[1]).is_some() && w[2] == "ago")
        && dates::event_date_with_order(query, now, NumericDateOrder::Unspecified).is_none()
    {
        return Some(Vec::new());
    }
    if let Some(start) = dates::event_date_with_order(query, now, NumericDateOrder::Unspecified) {
        return Some(vec![(start, start + DAY)]);
    }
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
    if windows.len() > 1 && tokens.iter().any(|token| token == "or") {
        return Some(Vec::new());
    }
    if windows.is_empty() {
        let weekday = tokens
            .windows(2)
            .find_map(|w| (w[0] == "on").then(|| temporal::weekday_of(&w[1])).flatten());
        let weekday = weekday.or_else(|| {
            let [one] = tokens.as_slice() else {
                return None;
            };
            temporal::weekday_of(one)
        });
        if let Some(weekday) = weekday {
            let start = temporal::day_start(now) - (temporal::weekday(now) - weekday).rem_euclid(7) * DAY;
            windows.push((start, start + DAY));
        }
    }
    (!windows.is_empty()).then_some(windows)
}

fn relative_day(words: &[String], now: i64) -> Option<Option<(i64, i64)>> {
    let mut offsets = words.windows(3).enumerate().filter_map(|(i, phrase)| {
        let [unit, direction, anchor] = phrase else {
            return None;
        };
        if !matches!(unit.as_str(), "day" | "days") {
            return None;
        }
        let base = match anchor.as_str() {
            "today" => 0,
            "yesterday" => 1,
            _ => return None,
        };
        let sign = match direction.as_str() {
            "before" => 1,
            "after" => -1,
            _ => return None,
        };
        let preceding = i.checked_sub(1).map(|j| words[j].as_str());
        let count = match preceding {
            None | Some("the") if unit == "day" => Some(1),
            Some("couple" | "few") => None,
            Some(word) => temporal::number(word),
            None => None,
        };
        Some((i, count.map(|n| base + sign * n)))
    });
    let (i, offset) = offsets.next()?;
    let tokens: Vec<_> = words.iter().map(String::as_str).collect();
    if offsets.next().is_some()
        || i.checked_sub(2).is_some_and(|j| {
            matches!(
                words[j].as_str(),
                "about" | "around" | "roughly" | "approximately" | "nearly" | "almost" | "least" | "than"
            )
        })
        || (0..i.saturating_sub(1))
            .chain(i + 3..words.len())
            .any(|j| calendar_word(&tokens, j) || tokens[j] == "ago")
    {
        return Some(None);
    }
    Some(offset.filter(|offset| *offset >= 0).and_then(|offset| {
        let start = now.div_euclid(DAY).checked_sub(offset)?.checked_mul(DAY)?;
        Some((start, start.checked_add(DAY)?))
    }))
}

#[cfg(test)]
mod tests;
