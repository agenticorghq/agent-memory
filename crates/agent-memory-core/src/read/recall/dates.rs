//! Resolve dates for extracted events, reusing the recall temporal spotter's calendar helpers.
//! The extraction validator checks those dates against the event's source evidence.

use agent_memory_proto::time::{civil_from_days, days_from_civil};

use super::temporal::{day_number, day_start, month_of, number, unit_of, weekday, weekday_of, words, year_number, Millis, Unit, DAY};

/// Words that follow a day number without making it a date (`May 3 times`).
fn is_count_word(w: &str) -> bool {
    matches!(
        w,
        "times"
            | "time"
            | "days"
            | "day"
            | "weeks"
            | "week"
            | "months"
            | "month"
            | "years"
            | "year"
            | "hours"
            | "hour"
            | "minutes"
            | "people"
            | "more"
            | "of"
            | "per"
            | "pm"
            | "am"
            | "mins"
            | "miles"
            | "km"
            | "pounds"
            | "lbs"
    )
}

/// Words that make a sentence about a plan, a wish or a recurring date rather than a past event.
fn is_plan_cue(w: &str) -> bool {
    matches!(
        w,
        "will"
            | "plan"
            | "plans"
            | "planning"
            | "planned"
            | "upcoming"
            | "scheduled"
            | "intends"
            | "intend"
            | "going"
            | "hopes"
            | "hope"
            | "hoping"
            | "would"
            | "next"
            | "tomorrow"
            | "soon"
            | "wants"
            | "want"
            | "considering"
            | "thinking"
            | "thinks"
            | "needs"
            | "need"
            | "should"
            | "looking"
            | "interested"
            | "birthday"
            | "birthdays"
            | "anniversary"
            | "annual"
            | "annually"
            | "yearly"
            | "every"
            | "born"
            | "task"
            | "tasks"
    )
}

/// Words that make a count approximate (`about three weeks ago`).
fn is_approximator(w: &str) -> bool {
    matches!(
        w,
        "about" | "around" | "roughly" | "approximately" | "nearly" | "almost" | "over" | "some" | "maybe" | "or"
    )
}

/// The `YYYY-MM-DD` dates written in `text` (day starts; an impossible date such as 02-31 is not one).
fn iso_dates(text: &str) -> Vec<Millis> {
    let b = text.as_bytes();
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    let mut out = Vec::new();
    for i in 0..b.len() {
        let is_date = i + 10 <= b.len()
            && (i == 0 || !b[i - 1].is_ascii_digit())
            && (0..4).all(|k| digit(i + k))
            && b[i + 4] == b'-'
            && digit(i + 5)
            && digit(i + 6)
            && b[i + 7] == b'-'
            && digit(i + 8)
            && digit(i + 9)
            && !digit(i + 10);
        if !is_date {
            continue;
        }
        let n = |r: std::ops::Range<usize>| text[r].parse::<i64>().unwrap_or(0);
        let (y, m, d) = (n(i..i + 4), n(i + 5..i + 7) as u32, n(i + 8..i + 10) as u32);
        if (1900..=2100).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d) {
            let days = days_from_civil(y, m, d);
            if civil_from_days(days) == (y, m, d) {
                out.push(days * DAY);
            }
        }
    }
    out
}

/// Order of the first two fields of a slash-separated calendar date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumericDateOrder {
    MonthFirst,
    DayFirst,
    Unspecified,
}

/// Precision actually present in source evidence. A calendar day is encoded at midnight;
/// a timestamp carries its original RFC 3339 spelling, including its offset and fraction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventDate {
    Day(Millis),
    Timestamp {
        instant: Millis,
        calendar_day: Millis,
        original: String,
    },
}

impl EventDate {
    pub fn instant(&self) -> Millis {
        match self {
            Self::Day(day) => *day,
            Self::Timestamp { instant, .. } => *instant,
        }
    }

    pub fn calendar_day(&self) -> Millis {
        match self {
            Self::Day(day) => *day,
            Self::Timestamp { calendar_day, .. } => *calendar_day,
        }
    }
}

/// A source date can carry an explicit RFC 3339 offset. Ambiguous slash dates remain unresolved
/// unless the source's date order is known. A bare time or named zone is not a UTC offset.
pub fn source_event_date(text: &str, at: Millis, order: NumericDateOrder) -> Option<EventDate> {
    let mut timestamps = text
        .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '[' | ']' | '"' | ',' | ';'))
        .map(|w| w.trim_end_matches('.'))
        .filter_map(|word| {
            let instant = agent_memory_proto::time::parse_ms(word).ok()?;
            let [day] = iso_dates(word)[..] else { return None };
            let hour: i64 = word.get(11..13)?.parse().ok()?;
            let minute: i64 = word.get(14..16)?.parse().ok()?;
            let second: i64 = word.get(17..19)?.parse().ok()?;
            let local = day + (hour * 3600 + minute * 60 + second) * 1000;
            Some((word, instant, day, local - instant.div_euclid(1000) * 1000))
        });
    if let Some((original, instant, calendar_day, offset)) = timestamps.next() {
        if timestamps.any(|(_, other, _, _)| other != instant)
            || instant > at
            || event_date_with_order(text, at.saturating_add(offset), order) != Some(calendar_day)
        {
            return None;
        }
        return Some(EventDate::Timestamp {
            instant,
            calendar_day,
            original: original.into(),
        });
    }
    event_date_with_order(text, at, order).map(EventDate::Day)
}

/// The day (UTC day start) an English (US) text puts its past event on.
pub fn event_date(text: &str, at: Millis) -> Option<Millis> {
    event_date_with_order(text, at, NumericDateOrder::MonthFirst)
}

/// Resolves one day in the source's calendar. Pass a local reference time when an offset is
/// known. The return value represents the calendar day, encoded as UTC midnight, not an instant.
pub fn event_date_with_order(text: &str, at: Millis, order: NumericDateOrder) -> Option<Millis> {
    let today = day_start(at);
    let mut found = iso_dates(text);
    // Keep numeric fields attached to their separators, so fractions and other counts cannot
    // accidentally become dates.
    for candidate in text.split(|c: char| !c.is_ascii_digit() && c != '/') {
        let fields: Vec<&str> = candidate.split('/').collect();
        if let [a, b, y] = fields[..] {
            if a.len() <= 2 && b.len() <= 2 {
                let (Some(a), Some(b), Some(y)) = (day_number(a), day_number(b), year_number(y)) else {
                    return None;
                };
                let (m, d) = match order {
                    NumericDateOrder::MonthFirst => (a, b),
                    NumericDateOrder::DayFirst => (b, a),
                    NumericDateOrder::Unspecified if a > 12 => (b, a),
                    NumericDateOrder::Unspecified if b > 12 || a == b => (a, b),
                    NumericDateOrder::Unspecified => return None,
                };
                found.push(valid_day(y, m, d)?);
            }
        }
    }
    let w = words(text);
    if w.iter().any(|x| is_plan_cue(x)) {
        return None;
    }
    let tok = |i: usize| w.get(i).map(String::as_str);
    let is_year = |x: &str| x.len() == 4 && x.parse::<i64>().is_ok();
    for i in 0..w.len() {
        let cur = w[i].as_str();
        let prev = if i > 0 { tok(i - 1) } else { None };
        match cur {
            "today" if prev != Some("by") => found.push(today),
            "yesterday" => {
                if prev.is_some_and(is_approximator) {
                    return None;
                }
                let back = if prev == Some("before") && i >= 2 && w[i - 2] == "day" {
                    2
                } else {
                    1
                };
                found.push(today - back * DAY);
            }
            "last" => {
                if tok(i + 1).is_some_and(|x| matches!(x, "weekend" | "week" | "month" | "year")) {
                    return None;
                }
                if let Some(d) = tok(i + 1).and_then(weekday_of) {
                    let b = (weekday(at) - d).rem_euclid(7);
                    found.push(today - if b == 0 { 7 } else { b } * DAY);
                }
            }
            _ => {}
        }
        // Calendar months and years clamp to the final day of the destination month.
        if let (Some(u), Some("ago")) = (tok(i + 1).and_then(unit_of), tok(i + 2)) {
            let n = number(cur)?;
            if matches!(cur, "couple" | "few")
                || prev.is_some_and(is_approximator)
                || matches!(prev, Some("least" | "than" | "half" | "and" | "a"))
            {
                return None;
            }
            found.push(match u {
                Unit::Day => today - n * DAY,
                Unit::Week => today - n * 7 * DAY,
                Unit::Month => months_before(today, n)?,
                Unit::Year => months_before(today, n * 12)?,
            });
        }
        // A month with a day: `March 3`, `March 3rd, 2022`, `3rd of March`, `on 3 March`.
        let Some(m) = month_of(cur) else { continue };
        let day_after = tok(i + 1).filter(|x| !is_year(x)).and_then(day_number);
        let date = if let Some(d) = day_after {
            let year = tok(i + 2).and_then(year_number);
            let counted = year.is_none() && tok(i + 2).is_some_and(is_count_word);
            (!counted).then(|| month_day(today, m, d, year)).flatten()
        } else if let (Some("of"), Some(d)) = (prev, if i >= 2 { day_number(&w[i - 2]) } else { None }) {
            month_day(today, m, d, tok(i + 1).and_then(year_number))
        } else if let (Some(d), Some("on" | "the" | "from" | "until" | "by")) =
            (prev.and_then(day_number), if i >= 2 { tok(i - 2) } else { None })
        {
            month_day(today, m, d, tok(i + 1).and_then(year_number))
        } else {
            None
        };
        found.extend(date);
    }
    found.sort_unstable();
    found.dedup();
    match found[..] {
        [one] if one <= today => Some(one),
        _ => None,
    }
}

fn valid_day(year: i64, month: u32, day: u32) -> Option<Millis> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    (civil_from_days(days) == (year, month, day)).then_some(days * DAY)
}

fn months_before(today: Millis, months: i64) -> Option<Millis> {
    let (year, month, day) = civil_from_days(today.div_euclid(DAY));
    let index = year * 12 + i64::from(month) - 1 - months;
    let (year, month) = (index.div_euclid(12), index.rem_euclid(12) as u32 + 1);
    (1..=day).rev().find_map(|day| valid_day(year, month, day))
}

/// A month and day as a day start: with a year, that date; without, the latest such date not after
/// `today` and within the last 366 days, and `None` for an impossible date.
fn month_day(today: Millis, month: u32, day: u32, year: Option<i64>) -> Option<Millis> {
    if let Some(y) = year {
        return valid_day(y, month, day);
    }
    let (ty, _, _) = civil_from_days(today.div_euclid(DAY));
    [ty, ty - 1]
        .into_iter()
        .filter_map(|y| valid_day(y, month, day))
        .find(|t| *t <= today && today - *t <= 366 * DAY)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2023-05-30 (a Tuesday), 12:00 UTC.
    fn now() -> Millis {
        days_from_civil(2023, 5, 30) * DAY + 12 * 3_600_000
    }

    fn day(y: i64, m: u32, d: u32) -> Millis {
        days_from_civil(y, m, d) * DAY
    }

    #[test]
    fn month_end_leap_year_and_numeric_orders() {
        let at = day(2024, 3, 31);
        assert_eq!(event_date("I joined one month ago.", at), Some(day(2024, 2, 29)));
        assert_eq!(event_date("I joined one year ago.", day(2024, 2, 29)), Some(day(2023, 2, 28)));
        assert_eq!(event_date("I joined on 02/03/2024.", at), Some(day(2024, 2, 3)));
        assert_eq!(
            event_date_with_order("I joined on 02/03/2024.", at, NumericDateOrder::DayFirst),
            Some(day(2024, 3, 2))
        );
        assert_eq!(
            event_date_with_order("I joined on 02/03/2024.", at, NumericDateOrder::Unspecified),
            None
        );
        assert_eq!(event_date("I joined on 02/30/2024.", at), None);
        assert_eq!(event_date("We met yesterday or about three days ago.", at), None);
    }

    #[test]
    fn offset_timestamps_distinguish_the_two_instants_in_a_dst_fold() {
        let at = day(2024, 11, 4);
        let date = |text| source_event_date(text, at, NumericDateOrder::Unspecified).unwrap();
        let first = date("I called at 2024-11-03T01:30:00.250-04:00.");
        let second = date("I called at 2024-11-03T01:30:00.250-05:00.");
        assert_eq!(second.instant() - first.instant(), 3_600_000);
        assert_eq!(first.calendar_day(), second.calendar_day());
        assert_eq!(
            first,
            EventDate::Timestamp {
                instant: day(2024, 11, 3) + 19_800_250,
                calendar_day: day(2024, 11, 3),
                original: "2024-11-03T01:30:00.250-04:00".into(),
            }
        );
        assert_eq!(
            date("I called on 2024-11-03 at 01:30 in America/New_York."),
            EventDate::Day(day(2024, 11, 3)),
            "an ambiguous local time does not acquire an offset"
        );
    }

    #[test]
    fn event_dates_resolve_only_unambiguous_expressions() {
        let at = now();
        let d = |y, m, dd| Some(day(y, m, dd));
        assert_eq!(event_date("The user bought a bike on 2023-05-14.", at), d(2023, 5, 14));
        assert_eq!(event_date("The user went hiking yesterday", at), d(2023, 5, 29));
        assert_eq!(event_date("The user met Sam the day before yesterday", at), d(2023, 5, 28));
        assert_eq!(event_date("The user started a course two weeks ago", at), d(2023, 5, 16));
        assert_eq!(event_date("The user got a dog a week ago", at), d(2023, 5, 23));
        assert_eq!(event_date("The user saw a play 3 days ago", at), d(2023, 5, 27));
        assert_eq!(event_date("The user went to a show last Sunday", at), d(2023, 5, 28));
        assert_eq!(event_date("The user visited Rome on May 3rd", at), d(2023, 5, 3));
        assert_eq!(event_date("The user ran a 5K on the 3rd of March", at), d(2023, 3, 3));
        assert_eq!(event_date("The user ran a 5K on 3 March 2022", at), d(2022, 3, 3));
        assert_eq!(event_date("The user attended a concert on December 25", at), d(2022, 12, 25));
        assert_eq!(event_date("The user graduated on June 5, 2019", at), d(2019, 6, 5));
        // Ambiguous or not an event date: left alone.
        assert_eq!(event_date("The user went on a trip a couple of days ago", at), None);
        assert_eq!(event_date("The user moved two months ago", at), d(2023, 3, 30));
        assert_eq!(event_date("The user went hiking last weekend", at), None);
        assert_eq!(event_date("The user was away from 2023-05-01 to 2023-05-03", at), None);
        assert_eq!(event_date("The user went hiking yesterday and last Sunday", at), None);
        assert_eq!(event_date("The user plans to visit Rome on May 3rd", at), None);
        assert_eq!(
            event_date("The user plans to clean shoes worn to a picnic on 2023-05-01", at),
            None,
            "a plan"
        );
        assert_eq!(
            event_date("The user is thinking of a gift for her birthday on 2023-03-01", at),
            None
        );
        assert_eq!(
            event_date("The user's friend has a birthday on 2023-04-20", at),
            None,
            "a recurring date"
        );
        assert_eq!(
            event_date("The user spent $30 about three weeks ago", at),
            None,
            "an approximate count"
        );
        assert_eq!(
            event_date("The user will attend a wedding on 2023-06-10", at),
            None,
            "after the text's own time"
        );
        assert_eq!(event_date("The user ran may 3 times a week", at), None);
        assert_eq!(event_date("The user may ask later", at), None);
        assert_eq!(event_date("The user booked 2023-02-31", at), None, "an impossible date");
        assert_eq!(event_date("The user recently bought a bike", at), None);
    }
}
