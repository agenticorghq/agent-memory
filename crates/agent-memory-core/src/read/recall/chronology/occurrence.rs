//! Validate the day attached to a local occurrence assertion.

use super::{calendar_word, dates, elapsed_days, relative_day, temporal, FtsToken, Memory, NumericDateOrder, DAY};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Assertion {
    Event,
    Reference,
    Denial,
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

pub(super) fn assertion(words: &[&str]) -> Option<Assertion> {
    if words.is_empty()
        || words.iter().enumerate().any(|(i, w)| {
            matches!(
                *w,
                "planned" | "proposed" | "postponed" | "cancelled" | "canceled" | "scheduled" | "rescheduled"
            ) && !(i > 0 && matches!(words[i - 1], "as" | "a" | "an" | "the") && past_occurrence(&words[..i]))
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
                    "discussed" | "discussing" | "considered" | "considering" | "proposing" | "suggested",
                    _
                ] | ["would" | "could" | "might" | "should" | "maybe" | "perhaps" | "apparently", _]
                    | ["may", "have" | "be" | "not"]
            )
        })
        || words.iter().skip(1).any(|w| *w == "will")
        || words.iter().any(|w| matches!(*w, "if" | "whether" | "tomorrow"))
    {
        return None;
    }
    Some(if denied(words) { Assertion::Denial } else { Assertion::Event })
}

pub(super) fn affirmed_reference(words: &[&str]) -> bool {
    assertion(words) == Some(Assertion::Event) && (words.first().is_some_and(|w| w.ends_with("ing")) || past_occurrence(words))
}

pub(super) fn past_occurrence(words: &[&str]) -> bool {
    (1..words.len()).any(|i| {
        past_form(words[i])
            && !matches!(
                words[..i].iter().rev().find(|w| !w.ends_with("ly")),
                Some(&("a" | "an" | "the" | "this" | "that" | "their" | "his" | "her" | "my" | "our" | "your"))
            )
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DayProof {
    /// Simple assertions may use the event row's effective time.
    Stored,
    /// An exact date in the assertion agrees with the projected UTC day.
    Explicit,
    /// The available date is approximate, unattached, or disagrees.
    Unverified,
}

pub(super) fn date_frame(words: &[&str]) -> bool {
    let words = words.strip_prefix(&["as", "of"]).unwrap_or(words);
    !words.is_empty()
        && words.iter().enumerate().all(|(i, w)| {
            calendar_word(words, i)
                || matches!(
                    *w,
                    "on" | "at" | "in" | "during" | "the" | "of" | "last" | "this" | "ago" | "before"
                )
        })
}

/// A date heading or an inverted date clause can introduce a complete
/// assertion: “2024-06-08 — ...”, “Closing note, May 14, 2024: ...”, or “2024-06-08 was the day ...”.
/// Returns `(date_start, date_end, body_start)` where `words[..date_start]` is optional heading scope.
pub(super) fn heading(text: &str, tokens: &[FtsToken], words: &[&str]) -> Option<(usize, usize, usize)> {
    let (end, body, colon) = (1..words.len()).find_map(|i| {
        let gap = &text[tokens[i - 1].end..tokens[i].start];
        if gap.contains(['—', '–']) {
            Some((i, i, false))
        } else if gap.contains(':') && gap.ends_with(char::is_whitespace) {
            Some((i, i, true))
        } else if matches!(&words[i..], ["was" | "is", "the", "day", _, ..]) {
            Some((i, i + 3 + usize::from(words[i + 3] == "that"), false))
        } else {
            None
        }
    })?;
    if body >= words.len() {
        return None;
    }
    if date_frame(&words[..end]) {
        return Some((0, end, body));
    }
    if colon {
        let split = (1..end).find(|&j| text[tokens[j - 1].end..tokens[j].start].contains(',') && date_frame(&words[j..end]))?;
        return Some((split, end, body));
    }
    None
}

pub(super) fn indirect(words: &[&str]) -> bool {
    words
        .iter()
        .any(|w| matches!(*w, "after" | "before" | "since" | "until" | "while" | "because" | "that"))
}

/// A comma-delimited result or relative clause may have its own object
/// and date. Keep its words out of the primary action and its arguments.
pub(super) fn main_assertion<'a, 'q>(text: &str, tokens: &[FtsToken], words: &[&str], body: &'a [&'q str]) -> &'a [&'q str] {
    let Some(offset) = body.first().and_then(|first| words.iter().position(|w| std::ptr::eq(w, first))) else {
        return body;
    };
    let boundary = (1..body.len()).find(|&i| {
        let next = body[i];
        (matches!(next, "which" | "who") || next.len() > 4 && next.ends_with("ing"))
            && text[tokens[offset + i - 1].end..tokens[offset + i].start].contains(',')
    });
    boundary.map_or(body, |i| &body[..i])
}

pub(super) fn day_proof(event: &Memory, text: &str, tokens: &[FtsToken]) -> DayProof {
    let mut cues = tokens
        .iter()
        .enumerate()
        .filter_map(|(i, _)| date_cue(text, tokens, i).map(|start| (i, start)));
    let Some((i, start)) = cues.next() else {
        return DayProof::Stored;
    };
    let word = |i: usize| tokens.get(i).map(|t| t.text.as_str());
    let qualifier = start.checked_sub(1).and_then(word);
    if matches!(
        qualifier,
        Some("by" | "before" | "after" | "between" | "from" | "until" | "since" | "around" | "about" | "approximately" | "roughly" | "for")
    ) || cues.any(|(_, next)| next != start)
        || word(i + 1) == Some("s")
        // A bare date after an article can name an object, as in “the May 3 hearing”.
        || matches!(qualifier, Some("a" | "an" | "the" | "its")) && start == i && word(i) != Some("day")
    {
        return DayProof::Unverified;
    }

    let clock = event.recorded_at.max(event.valid_from);
    if clock.unsigned_abs() >= (i64::MAX - 400_000 * DAY) as u64 {
        return DayProof::Unverified;
    }
    let local = &text[tokens[0].start..tokens[tokens.len() - 1].end];
    if let Some(window) = relative_day(&temporal::words(local), event.recorded_at) {
        return if window.is_some_and(|(start, end)| start <= event.valid_from && event.valid_from < end) {
            DayProof::Explicit
        } else {
            DayProof::Unverified
        };
    }
    if dates::source_event_date(local, clock, NumericDateOrder::Unspecified)
        .is_some_and(|date| elapsed_days(date.instant(), event.valid_from) == 0)
    {
        DayProof::Explicit
    } else {
        DayProof::Unverified
    }
}

/// Returns the first token of the temporal phrase containing this cue.
/// A broad or malformed date remains a cue even when exact parsing fails.
fn date_cue(text: &str, tokens: &[FtsToken], i: usize) -> Option<usize> {
    let word = |i: usize| tokens.get(i).map(|t| t.text.as_str());
    let prev = i.checked_sub(1).and_then(word);
    let w = word(i)?;
    let next = word(i + 1);
    if matches!(w, "today" | "yesterday" | "tonight" | "tomorrow") {
        return Some(
            if i >= 2 && matches!(prev, Some("before" | "after")) && matches!(word(i - 2), Some("day" | "days")) {
                if i >= 3 && word(i - 3).and_then(temporal::number).is_some() {
                    i - 3
                } else {
                    i - 2
                }
            } else {
                i
            },
        );
    }
    if temporal::month_of(w).is_some()
        && (next.is_some_and(|next| next.as_bytes().first().is_some_and(u8::is_ascii_digit))
            || matches!(
                prev,
                Some("on" | "in" | "since" | "from" | "during" | "of" | "by" | "until" | "before" | "after")
            )
            || prev.and_then(temporal::day_number).is_some())
    {
        return Some(match prev {
            Some("of") if i >= 2 && word(i - 2).and_then(temporal::day_number).is_some() => i - 2,
            Some(prev) if temporal::day_number(prev).is_some() => i - 1,
            _ => i,
        });
    }
    if (temporal::weekday_of(w).is_some() || temporal::unit_of(w).is_some() || w == "weekend")
        && matches!(prev, Some("last" | "this" | "next" | "previous"))
    {
        return Some(i - 1);
    }
    if temporal::unit_of(w).is_some() && next == Some("ago") {
        return i.checked_sub(1);
    }
    if (temporal::year_number(w).is_some() || temporal::weekday_of(w).is_some())
        && matches!(prev, Some("on" | "in" | "during" | "since" | "before" | "after" | "by"))
    {
        return Some(i);
    }
    if let Some(fields) = tokens.get(i..i + 3) {
        // Keep these original delimiters. A series of numbers in a
        // measurement is ordinary content.
        let separator = |j: usize| &text[fields[j].end..fields[j + 1].start];
        let digit = |j: usize| fields[j].text.as_bytes().first().is_some_and(u8::is_ascii_digit);
        if (0..3).all(digit)
            && matches!(separator(0), "-" | "/")
            && separator(0) == separator(1)
            && (fields[0].text.len() == 4 || fields[2].text.len() == 4)
        {
            return Some(i);
        }
    }
    None
}
pub(super) fn past_form(word: &str) -> bool {
    if word.len() > 3 && word.ends_with("ed") {
        return true;
    }
    if matches!(
        word,
        "sent"
            | "held"
            | "made"
            | "took"
            | "went"
            | "built"
            | "bought"
            | "began"
            | "found"
            | "flew"
            | "left"
            | "brought"
            | "gave"
            | "sold"
            | "paid"
            | "laid"
            | "drove"
            | "kept"
            | "lent"
            | "spent"
            | "swept"
            | "dug"
            | "lit"
            | "wove"
            | "ran"
            | "wrote"
            | "saw"
            | "spoke"
            | "met"
            | "cut"
            | "set"
            | "put"
            | "hung"
            | "drew"
            | "read"
            | "did"
            | "had"
            | "got"
            | "told"
            | "slid"
            | "spun"
            | "struck"
            | "stuck"
            | "strung"
            | "swung"
            | "wrung"
            | "bound"
            | "wound"
            | "ground"
            | "blew"
            | "grew"
            | "threw"
            | "knew"
            | "fell"
            | "chose"
            | "broke"
            | "froze"
            | "stole"
            | "wore"
            | "tore"
            | "bore"
            | "shook"
            | "stood"
            | "sat"
            | "shot"
            | "shut"
            | "split"
            | "spread"
            | "cast"
            | "hit"
            | "hurt"
            | "let"
            | "quit"
            | "fed"
            | "led"
            | "fled"
            | "sped"
            | "bred"
            | "felt"
            | "dealt"
            | "meant"
            | "knelt"
            | "slept"
            | "crept"
            | "wept"
            | "bent"
            | "burned"
            | "burnt"
            | "caught"
            | "taught"
            | "fought"
            | "sought"
            | "thought"
            | "heard"
            | "won"
            | "sank"
            | "sang"
            | "rang"
            | "drank"
            | "swam"
            | "sprang"
            | "shrank"
    ) {
        return true;
    }
    false
}
