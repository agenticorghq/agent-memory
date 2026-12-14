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
    Retrieve,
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
    let tokens = &tokens[tokens.len() - words.len()..];
    if let Some(pair) = contextual_pair(query, tokens, words).or_else(|| pair_request(words)) {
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
    let milestone = question_noun.is_some_and(|end| {
        subject[..end].contains(&"milestone")
            || subject[end + 1..]
                .iter()
                .any(|w| matches!(*w, "finish" | "complete" | "accomplish"))
    });
    let topic = terms(subject.iter().enumerate().filter_map(|(i, &w)| {
        let generic_category = question_noun
            .is_some_and(|end| i < end && (matches!(w, "activity" | "event" | "milestone") || milestone && matches!(w, "part" | "work")));
        let occurrence = milestone && matches!(w, "finish" | "complete" | "accomplish" | "reach");
        let wrapper = focused && matches!(w, "dated" | "held" | "only" | "entry" | "record");
        (!calendar_word(subject, i) && !generic_category && !occurrence && !wrapper).then_some(w)
    }));
    if focused && topic.is_empty() {
        return Some(Selection::Unsupported);
    }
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
                                    | "sign"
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
    let left = left.strip_suffix(&["only"]).unwrap_or(left);
    let mut lhs = terms(left.iter().copied());
    let note = right.windows(3).position(|w| matches!(w, ["in", "my" | "our" | "the", "notes"]));
    let mut rhs = terms(
        right
            .iter()
            .enumerate()
            .filter_map(|(i, &w)| (Some(i) != note.map(|n| n + 2)).then_some(w)),
    );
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
    if right
        .windows(3)
        .any(|w| matches!(w, ["take" | "taking" | "took", "it" | "them", "down"]))
    {
        rhs.remove("take");
        rhs.remove("down");
        rhs.insert("remov".into());
    }
    if rhs.len() == 1 && right.iter().any(|w| matches!(*w, "it" | "them")) {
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

fn window_request<'a, 'q>(words: &'a [&'q str]) -> Option<(&'a [&'q str], bool)> {
    // A fronted date is still read by date_windows. The following clause
    // determines whether this is a lookup and what evidence it needs.
    if let ["on" | "in" | "yesterday" | "today" | "looking", ..] = words {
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

/// Recognize a two-event request. The inner `None` represents an incomplete
/// comparison or a request for units that UTC calendar days cannot represent.
type Endpoints<'a, 'q> = (&'a [&'q str], &'a [&'q str]);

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
    if let Some(after) = words.strip_prefix(&["by", "the", "time"]) {
        if let Some(i) = after.iter().position(|w| *w == "had") {
            let earlier = &after[i + 1..];
            if earlier.contains(&"already") {
                return Some(Some((&after[..i], earlier)));
            }
        }
    }
    let order_command = match words {
        ["put" | "order" | "arrange" | "sort" | "list" | "show", ..] => Some(1),
        ["can" | "could" | "would", "you", "put" | "order" | "arrange" | "sort" | "list" | "show", ..] => Some(3),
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
            .or_else(|| words.windows(2).position(|w| matches!(w, ["by", "date" | "time"])));
        if let Some(end) = end.filter(|end| *end > start) {
            return Some(split_conjoined(&words[start..end]));
        }
    }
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
                return Some(Some((&words[..i], &words[i + 1..])));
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
    if let Some(phrase) = tokens
        .windows(3)
        .find(|w| w[0].text == "day" && w[1].text == "before" && w[2].text == "today")
    {
        // The source parser resolves “yesterday” to exactly one UTC day.
        // Preserve the rest of the query so additional dates remain visible.
        let corrected = format!("{}yesterday{}", &query[..phrase[0].start], &query[phrase[2].end..]);
        return one_window(&corrected, now);
    }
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
