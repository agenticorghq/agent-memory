//! The temporal spotter of `recall`: a deterministic reading of the time expressions a question
//! carries (English, generic: no dataset format), turned into windows on the memories' `valid_from`
//! and an ordering cue. Used by the optional time-aware boost ([`super::tuning::Temporal`]).
//!
//! Expressions: `today`, `yesterday`, `tomorrow`, `N <unit> ago` (N a number, a number word, `a`,
//! `an`, `couple`, `few`), `last|this|next <unit>` (calendar week, month or year), `last|past N
//! <unit>` (the trailing span), `last|this <weekday>`, `last weekend`, month names (`in March`,
//! `March 3rd`, `3rd of March`, `March 2023`, `since March`) and bare years after a preposition
//! (`in 2022`). Ordering cues: `earliest`, `first time`, `originally` and `latest`, `most recent`,
//! `last time`, `currently`. Days are UTC days; weeks start on Monday. Everything else (numeric
//! dates, seasons, holidays, `before/after <event>`) is not spotted: the question's windows are
//! then empty and the boost is 1.

use agent_memory_proto::time::{civil_from_days, days_from_civil};

pub type Millis = i64;

pub(super) const DAY: Millis = 86_400_000;

/// The preference between older and newer memories a question's words express.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Earliest,
    Latest,
}

/// What the spotter found: windows `[start, end)` on `valid_from`, and an ordering cue.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TimeCues {
    pub windows: Vec<(Millis, Millis)>,
    pub order: Option<Order>,
}

impl TimeCues {
    pub fn is_empty(&self) -> bool {
        self.windows.is_empty() && self.order.is_none()
    }
}

pub(super) fn day_start(ms: Millis) -> Millis {
    ms.div_euclid(DAY) * DAY
}

/// Monday = 0 (1970-01-01 was a Thursday).
pub(super) fn weekday(ms: Millis) -> i64 {
    (ms.div_euclid(DAY) + 3).rem_euclid(7)
}

fn month_start(y: i64, m: u32) -> Millis {
    days_from_civil(y, m, 1) * DAY
}

fn next_month(y: i64, m: u32) -> (i64, u32) {
    if m == 12 {
        (y + 1, 1)
    } else {
        (y, m + 1)
    }
}

fn month_window(y: i64, m: u32) -> (Millis, Millis) {
    let (ny, nm) = next_month(y, m);
    (month_start(y, m), month_start(ny, nm))
}

fn year_window(y: i64) -> (Millis, Millis) {
    (month_start(y, 1), month_start(y + 1, 1))
}

/// Adds `n` months to a (year, month).
fn add_months(y: i64, m: u32, n: i64) -> (i64, u32) {
    let idx = y * 12 + i64::from(m) - 1 + n;
    (idx.div_euclid(12), (idx.rem_euclid(12) + 1) as u32)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Unit {
    Day,
    Week,
    Month,
    Year,
}

pub(super) fn unit_of(w: &str) -> Option<Unit> {
    match w {
        "day" | "days" => Some(Unit::Day),
        "week" | "weeks" => Some(Unit::Week),
        "month" | "months" => Some(Unit::Month),
        "year" | "years" => Some(Unit::Year),
        _ => None,
    }
}

pub(super) fn number(w: &str) -> Option<i64> {
    if let Ok(n) = w.parse::<i64>() {
        return (0..=1_000).contains(&n).then_some(n);
    }
    Some(match w {
        "a" | "an" | "one" => 1,
        "two" | "couple" => 2,
        "three" | "few" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        "eleven" => 11,
        "twelve" => 12,
        _ => return None,
    })
}

pub(super) fn month_of(w: &str) -> Option<u32> {
    Some(match w {
        "january" | "jan" => 1,
        "february" | "feb" => 2,
        "march" | "mar" => 3,
        "april" | "apr" => 4,
        "may" => 5,
        "june" | "jun" => 6,
        "july" | "jul" => 7,
        "august" | "aug" => 8,
        "september" | "sep" | "sept" => 9,
        "october" | "oct" => 10,
        "november" | "nov" => 11,
        "december" | "dec" => 12,
        _ => return None,
    })
}

pub(super) fn weekday_of(w: &str) -> Option<i64> {
    Some(match w {
        "monday" => 0,
        "tuesday" => 1,
        "wednesday" => 2,
        "thursday" => 3,
        "friday" => 4,
        "saturday" => 5,
        "sunday" => 6,
        _ => return None,
    })
}

/// A day of the month as `3`, `3rd`, `21st`.
pub(super) fn day_number(w: &str) -> Option<u32> {
    let digits = w.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let suffix = &w[digits.len()..];
    if !(suffix.is_empty() || matches!(suffix, "st" | "nd" | "rd" | "th")) {
        return None;
    }
    let n: u32 = digits.parse().ok()?;
    (1..=31).contains(&n).then_some(n)
}

pub(super) fn year_number(w: &str) -> Option<i64> {
    if w.len() != 4 {
        return None;
    }
    let n: i64 = w.parse().ok()?;
    (1900..=2100).contains(&n).then_some(n)
}

pub(super) fn words(query: &str) -> Vec<String> {
    query
        .split(|c: char| !(c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Prepositions and adverbs that make a bare `may` a month.
fn month_context(prev: Option<&str>) -> bool {
    matches!(
        prev,
        Some(
            "in" | "during"
                | "since"
                | "of"
                | "last"
                | "this"
                | "next"
                | "early"
                | "late"
                | "mid"
                | "by"
                | "until"
                | "till"
                | "from"
                | "before"
                | "after"
                | "to"
                | "through"
                | "between"
                | "around"
        )
    )
}

/// The calendar unit containing `now`, `k` units back (`k < 0`: ahead), as `[start, end)`.
fn calendar_unit(unit: Unit, now: Millis, k: i64) -> (Millis, Millis) {
    match unit {
        Unit::Day => {
            let s = day_start(now) - k * DAY;
            (s, s + DAY)
        }
        Unit::Week => {
            let s = day_start(now) - weekday(now) * DAY - k * 7 * DAY;
            (s, s + 7 * DAY)
        }
        Unit::Month => {
            let (y, m, _) = civil_from_days(now.div_euclid(DAY));
            let (y, m) = add_months(y, m, -k);
            month_window(y, m)
        }
        Unit::Year => {
            let (y, _, _) = civil_from_days(now.div_euclid(DAY));
            year_window(y - k)
        }
    }
}

/// The span of `n` units ending at `now`.
fn trailing(unit: Unit, now: Millis, n: i64) -> (Millis, Millis) {
    let end = day_start(now) + DAY;
    let start = match unit {
        Unit::Day => end - n * DAY,
        Unit::Week => end - n * 7 * DAY,
        Unit::Month => {
            let (y, m, d) = civil_from_days(now.div_euclid(DAY));
            let (y, m) = add_months(y, m, -n);
            days_from_civil(y, m, d.min(28)) * DAY
        }
        Unit::Year => {
            let (y, m, d) = civil_from_days(now.div_euclid(DAY));
            days_from_civil(y - n, m, d.min(28)) * DAY
        }
    };
    (start, end)
}

/// The window around `n` units before `now`, as wide as the unit's own slack.
fn ago(unit: Unit, now: Millis, n: i64) -> (Millis, Millis) {
    let (center, slack) = match unit {
        Unit::Day => (day_start(now) - n * DAY, DAY),
        Unit::Week => (day_start(now) - n * 7 * DAY, 3 * DAY),
        Unit::Month => {
            let (y, m, d) = civil_from_days(now.div_euclid(DAY));
            let (y, m) = add_months(y, m, -n);
            (days_from_civil(y, m, d.min(28)) * DAY, 15 * DAY)
        }
        Unit::Year => {
            let (y, m, d) = civil_from_days(now.div_euclid(DAY));
            (days_from_civil(y - n, m, d.min(28)) * DAY, 91 * DAY)
        }
    };
    (center - slack, center + slack + DAY)
}

/// A month's (and optional day's and year's) window relative to `now`: without a year, the most
/// recent occurrence that has started.
fn dated(now: Millis, month: u32, day: Option<u32>, year: Option<i64>) -> (Millis, Millis) {
    let (ny, _, _) = civil_from_days(now.div_euclid(DAY));
    let year = year.unwrap_or_else(|| if month_start(ny, month) > now { ny - 1 } else { ny });
    match day {
        Some(d) => {
            let s = days_from_civil(year, month, d) * DAY;
            (s, s + DAY)
        }
        None => month_window(year, month),
    }
}

/// Spots the time expressions of `query` relative to `now` (milliseconds since the epoch, UTC).
pub fn spot(query: &str, now: Millis) -> TimeCues {
    let w = words(query);
    let at = |i: usize| w.get(i).map(String::as_str);
    let mut cues = TimeCues::default();
    let push = |win: (Millis, Millis), cues: &mut TimeCues| {
        if win.0 < win.1 && !cues.windows.contains(&win) {
            cues.windows.push(win);
        }
    };
    let mut i = 0;
    while i < w.len() {
        let cur = w[i].as_str();
        let prev = if i > 0 { at(i - 1) } else { None };
        let mut used = 1;
        match cur {
            "today" | "tonight" => push(calendar_unit(Unit::Day, now, 0), &mut cues),
            "yesterday" => push(calendar_unit(Unit::Day, now, 1), &mut cues),
            "tomorrow" => push(calendar_unit(Unit::Day, now, -1), &mut cues),
            "earliest" | "oldest" | "originally" | "initially" => cues.order = Some(Order::Earliest),
            "latest" | "newest" | "currently" | "recently" => cues.order = Some(Order::Latest),
            "first" if at(i + 1) == Some("time") => cues.order = Some(Order::Earliest),
            "most" if at(i + 1) == Some("recent") || at(i + 1) == Some("recently") => cues.order = Some(Order::Latest),
            "last" if at(i + 1) == Some("time") => cues.order = Some(Order::Latest),
            "at" if at(i + 1) == Some("first") => cues.order = Some(Order::Earliest),
            _ => {}
        }
        // `N <unit> ago`.
        if let (Some(n), Some(u), Some("ago")) = (number(cur), at(i + 1).and_then(unit_of), at(i + 2)) {
            push(ago(u, now, n), &mut cues);
            used = 3;
        } else if matches!(cur, "last" | "past" | "previous" | "this" | "next") {
            // `last|past N <unit>`: the trailing span; `last|this|next <unit>`: the calendar unit.
            let n = at(i + 1).filter(|x| !matches!(*x, "a" | "an" | "couple" | "few")).and_then(number);
            if let (Some(n), Some(u)) = (n, at(i + 2).and_then(unit_of)) {
                if matches!(cur, "last" | "past" | "previous") && n >= 1 {
                    push(trailing(u, now, n), &mut cues);
                    used = 3;
                }
            }
            if used == 1 {
                if let Some(u) = at(i + 1).and_then(unit_of).filter(|_| at(i + 1).is_some_and(|x| !x.ends_with('s'))) {
                    let k = match cur {
                        "last" | "previous" => 1,
                        "next" => -1,
                        "past" => 0,
                        _ => 0,
                    };
                    let win = if cur == "past" {
                        trailing(u, now, 1)
                    } else if cur == "this" && u != Unit::Day {
                        let (s, _) = calendar_unit(u, now, 0);
                        (s, day_start(now) + DAY)
                    } else {
                        calendar_unit(u, now, k)
                    };
                    push(win, &mut cues);
                    used = 2;
                } else if let Some(d) = at(i + 1).and_then(weekday_of) {
                    // The most recent such weekday before today (`last`), or this week's.
                    let today = weekday(now);
                    let back = match cur {
                        "last" | "previous" => {
                            let b = (today - d).rem_euclid(7);
                            if b == 0 {
                                7
                            } else {
                                b
                            }
                        }
                        "this" => (today - d).rem_euclid(7),
                        _ => -((d - today).rem_euclid(7)),
                    };
                    let s = day_start(now) - back * DAY;
                    push((s, s + DAY), &mut cues);
                    used = 2;
                } else if at(i + 1) == Some("weekend") && matches!(cur, "last" | "this") {
                    let sat = day_start(now) - weekday(now) * DAY + 5 * DAY - if cur == "last" { 7 * DAY } else { 0 };
                    let sat = if cur == "this" && sat > now { sat - 7 * DAY } else { sat };
                    push((sat, sat + 2 * DAY), &mut cues);
                    used = 2;
                }
            }
        }
        if used == 1 {
            // Months: `March`, `March 3rd`, `March 3, 2023`, `March 2023`, `3rd of March`, `since March`.
            if let Some(m) = month_of(cur) {
                let next_is_date = at(i + 1).is_some_and(|x| day_number(x).is_some() || year_number(x).is_some());
                let after_month = prev == Some("and") && i >= 2 && month_of(&w[i - 2]).is_some();
                if cur != "may" || month_context(prev) || after_month || next_is_date {
                    let (mut day, mut year) = (None, None);
                    let mut j = i + 1;
                    if let Some(d) = at(j).and_then(day_number) {
                        day = Some(d);
                        j += 1;
                    }
                    if let Some(y) = at(j).and_then(year_number) {
                        year = Some(y);
                        j += 1;
                    }
                    if day.is_none() && year.is_none() {
                        // `3rd of March` / `the 3rd of March 2023`.
                        if prev == Some("of") && i >= 2 {
                            day = w.get(i - 2).and_then(|x| day_number(x));
                        }
                    }
                    let mut win = dated(now, m, day, year);
                    if matches!(prev, Some("since" | "after" | "from")) {
                        win.1 = win.1.max(day_start(now) + DAY);
                    }
                    push(win, &mut cues);
                    used = j - i;
                }
            } else if let Some(y) = year_number(cur) {
                if matches!(
                    prev,
                    Some("in" | "during" | "since" | "of" | "from" | "before" | "after" | "by" | "until" | "back")
                ) {
                    let mut win = year_window(y);
                    if matches!(prev, Some("since" | "after" | "from")) {
                        win.1 = win.1.max(day_start(now) + DAY);
                    }
                    push(win, &mut cues);
                }
            }
        }
        i += used.max(1);
    }
    cues
}

/// The boost factor of a memory valid from `t`: `1 + weight` inside a window, falling linearly to 1
/// over a margin as wide as the window (at least a day) outside it; the largest over windows.
pub fn window_boost(cues: &TimeCues, t: Millis, weight: f64) -> f64 {
    let mut best: f64 = 0.0;
    for &(s, e) in &cues.windows {
        let d = if t < s {
            s - t
        } else if t >= e {
            t - e + 1
        } else {
            0
        };
        let margin = (e - s).max(DAY) as f64;
        let f = if d == 0 { 1.0 } else { (1.0 - d as f64 / margin).max(0.0) };
        best = best.max(f);
    }
    1.0 + weight * best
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
    fn calendar_helpers() {
        assert_eq!(weekday(now()), 1, "a Tuesday");
        assert_eq!(add_months(2023, 1, -2), (2022, 11));
        assert_eq!(add_months(2023, 12, 1), (2024, 1));
        assert_eq!(day_number("3rd"), Some(3));
        assert_eq!(day_number("32"), None);
        assert_eq!(day_number("3x"), None);
        assert_eq!(year_number("2023"), Some(2023));
        assert_eq!(year_number("1023"), None);
    }

    #[test]
    fn relative_days() {
        let c = spot("What did I do yesterday?", now());
        assert_eq!(c.windows, vec![(day(2023, 5, 29), day(2023, 5, 30))]);
        let c = spot("What is on today", now());
        assert_eq!(c.windows, vec![(day(2023, 5, 30), day(2023, 5, 31))]);
        let c = spot("three days ago", now());
        assert_eq!(c.windows.len(), 1);
        let (s, e) = c.windows[0];
        assert!(s <= day(2023, 5, 27) && e > day(2023, 5, 27) + DAY - 1, "{s} {e}");
        assert!(spot("an hour of tea", now()).windows.is_empty());
    }

    #[test]
    fn weeks_months_years_ago() {
        let c = spot("how many days since I started, about 2 weeks ago", now());
        let (s, e) = c.windows[0];
        let target = day(2023, 5, 16);
        assert!(s <= target && target < e);
        assert!(e - s <= 8 * DAY);
        let c = spot("a month ago I bought a car", now());
        let target = day(2023, 4, 28);
        assert!(c.windows[0].0 <= target && target < c.windows[0].1);
        let c = spot("two years ago", now());
        let target = day(2021, 5, 28);
        assert!(c.windows[0].0 <= target && target < c.windows[0].1);
    }

    #[test]
    fn last_this_next_and_trailing() {
        assert_eq!(spot("last week", now()).windows, vec![(day(2023, 5, 22), day(2023, 5, 29))]);
        assert_eq!(spot("last month", now()).windows, vec![(day(2023, 4, 1), day(2023, 5, 1))]);
        assert_eq!(spot("last year", now()).windows, vec![(day(2022, 1, 1), day(2023, 1, 1))]);
        assert_eq!(spot("this month", now()).windows, vec![(day(2023, 5, 1), day(2023, 5, 31))]);
        assert_eq!(spot("next week", now()).windows, vec![(day(2023, 6, 5), day(2023, 6, 12))]);
        assert_eq!(
            spot("in the last 3 days", now()).windows,
            vec![(day(2023, 5, 28), day(2023, 5, 31))]
        );
        assert_eq!(
            spot("over the past two weeks", now()).windows,
            vec![(day(2023, 5, 17), day(2023, 5, 31))]
        );
        assert_eq!(spot("the past month", now()).windows.len(), 1);
        assert!(spot("last time we met", now()).windows.is_empty());
    }

    #[test]
    fn weekdays_and_weekends() {
        assert_eq!(
            spot("what did I do last Friday", now()).windows,
            vec![(day(2023, 5, 26), day(2023, 5, 27))]
        );
        assert_eq!(spot("last Tuesday", now()).windows, vec![(day(2023, 5, 23), day(2023, 5, 24))]);
        assert_eq!(spot("last weekend", now()).windows, vec![(day(2023, 5, 27), day(2023, 5, 29))]);
        assert_eq!(spot("this weekend", now()).windows, vec![(day(2023, 5, 27), day(2023, 5, 29))]);
    }

    #[test]
    fn months_and_years() {
        assert_eq!(spot("in March", now()).windows, vec![(day(2023, 3, 1), day(2023, 4, 1))]);
        assert_eq!(
            spot("in December", now()).windows,
            vec![(day(2022, 12, 1), day(2023, 1, 1))],
            "the latest December that has started"
        );
        assert_eq!(spot("on March 3rd", now()).windows, vec![(day(2023, 3, 3), day(2023, 3, 4))]);
        assert_eq!(spot("the 3rd of March", now()).windows, vec![(day(2023, 3, 3), day(2023, 3, 4))]);
        assert_eq!(spot("March 3, 2022", now()).windows, vec![(day(2022, 3, 3), day(2022, 3, 4))]);
        assert_eq!(spot("in feb 2021", now()).windows, vec![(day(2021, 2, 1), day(2021, 3, 1))]);
        assert_eq!(spot("in 2022", now()).windows, vec![(day(2022, 1, 1), day(2023, 1, 1))]);
        assert_eq!(spot("since March", now()).windows, vec![(day(2023, 3, 1), day(2023, 5, 31))]);
        assert!(spot("the 2022 movie", now()).windows.is_empty(), "a bare year needs a preposition");
        let two = spot("between March and May", now());
        assert_eq!(two.windows.len(), 2);
    }

    #[test]
    fn may_the_verb_is_not_may_the_month() {
        assert!(spot("It may rain, may I ask", now()).windows.is_empty());
        assert_eq!(
            spot("what happened in May", now()).windows,
            vec![(day(2023, 5, 1), day(2023, 6, 1))]
        );
        assert_eq!(spot("May 5", now()).windows, vec![(day(2023, 5, 5), day(2023, 5, 6))]);
    }

    #[test]
    fn ordering_cues() {
        assert_eq!(spot("What was my earliest job?", now()).order, Some(Order::Earliest));
        assert_eq!(spot("the first time I visited", now()).order, Some(Order::Earliest));
        assert_eq!(spot("my most recent purchase", now()).order, Some(Order::Latest));
        assert_eq!(spot("the last time we talked", now()).order, Some(Order::Latest));
        assert_eq!(spot("What is my first name", now()).order, None);
        assert!(spot("plain question about tea", now()).is_empty());
    }

    #[test]
    fn the_boost_is_graded() {
        let c = spot("in March", now());
        let inside = window_boost(&c, day(2023, 3, 15), 0.5);
        let near = window_boost(&c, day(2023, 4, 10), 0.5);
        let far = window_boost(&c, day(2022, 1, 1), 0.5);
        assert!((inside - 1.5).abs() < 1e-9);
        assert!(near > 1.0 && near < inside);
        assert!((far - 1.0).abs() < 1e-9);
        assert!((window_boost(&TimeCues::default(), 0, 0.5) - 1.0).abs() < 1e-9);
    }
}
