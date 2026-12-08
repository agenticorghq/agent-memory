//! Event dates (improvement cycle I3, fix F1): the day a text puts its event on, read with the
//! temporal spotter's calendar helpers ([`super::temporal`]). The validator uses it to date an
//! extracted event whose model output left it on the episode's own day (ingestion §10, V10).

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

/// The day (UTC day start) a text puts its event on, relative to `at` (the time the text was
/// written), when it names exactly one and the reading is unambiguous; `None` otherwise.
///
/// Recognised: `YYYY-MM-DD`; `yesterday` and `the day before yesterday`; `N days ago` and `N weeks
/// ago` (N a number, `a`, `an` or a number word; not `a couple` or `a few`); `last <weekday>` (the
/// most recent one before the day of `at`); `March 3`, `March 3rd, 2022`, `3rd of March`, `on 3
/// March`. A month and day without a year is its latest occurrence not after `at`, and is left
/// alone when the sentence sounds like a plan, a wish or a recurring date (a birthday), and so is a count
/// that is approximate (`about three weeks ago`). Months and years ago, weeks, weekends, seasons and
/// every other expression are not read; two different dates in one text are ambiguous. A date
/// after `at` is never returned: a past event is dated, a plan is not.
pub fn event_date(text: &str, at: Millis) -> Option<Millis> {
    let today = day_start(at);
    let mut found: Vec<Millis> = iso_dates(text);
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
            "yesterday" => {
                let back = if prev == Some("before") && i >= 2 && w[i - 2] == "day" {
                    2
                } else {
                    1
                };
                found.push(today - back * DAY);
            }
            "last" => {
                if let Some(d) = tok(i + 1).and_then(weekday_of) {
                    let b = (weekday(at) - d).rem_euclid(7);
                    found.push(today - if b == 0 { 7 } else { b } * DAY);
                }
            }
            _ => {}
        }
        // `N days ago`, `N weeks ago`.
        if let (Some(n), Some(u), Some("ago")) = (number(cur), tok(i + 1).and_then(unit_of), tok(i + 2)) {
            let vague = matches!(cur, "couple" | "few")
                || (prev == Some("of") && i >= 2 && matches!(w[i - 2].as_str(), "couple" | "few"))
                || prev.is_some_and(is_approximator);
            match u {
                Unit::Day if !vague => found.push(today - n * DAY),
                Unit::Week if !vague => found.push(today - n * 7 * DAY),
                _ => {}
            }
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
            if cur == "may" {
                None
            } else {
                month_day(today, m, d, tok(i + 1).and_then(year_number))
            }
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

/// A month and day as a day start: with a year, that date; without, the latest such date not after
/// `today` and within the last 366 days, and `None` for an impossible date.
fn month_day(today: Millis, month: u32, day: u32, year: Option<i64>) -> Option<Millis> {
    let valid = |y: i64| {
        let days = days_from_civil(y, month, day);
        (civil_from_days(days) == (y, month, day)).then_some(days * DAY)
    };
    if let Some(y) = year {
        return valid(y);
    }
    let (ty, _, _) = civil_from_days(today.div_euclid(DAY));
    [ty, ty - 1]
        .into_iter()
        .filter_map(valid)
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
        assert_eq!(event_date("The user moved two months ago", at), None);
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
