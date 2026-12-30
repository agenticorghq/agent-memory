//! Time in AMP: RFC 3339 UTC with milliseconds on output (`2026-03-01T09:00:00.000Z`), RFC 3339
//! with any offset or Unix milliseconds on input (interfaces §3.3 rule 5). Proleptic Gregorian
//! calendar, years 0001-9999 (the range of `google.protobuf.Timestamp`).

use prost_types::Timestamp;

/// Milliseconds per day.
const DAY_MS: i64 = 86_400_000;
/// 0001-01-01T00:00:00Z and 10000-01-01T00:00:00Z in Unix milliseconds.
pub const MIN_MS: i64 = -62_135_596_800_000;
pub const MAX_MS: i64 = 253_402_300_800_000;

/// Days since 1970-01-01 of a civil date (H. Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date `(year, month, day)` of a day count since 1970-01-01.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ` for Unix milliseconds.
pub fn format_ms(ms: i64) -> String {
    let days = ms.div_euclid(DAY_MS);
    let rem = ms.rem_euclid(DAY_MS);
    let (y, mo, d) = civil_from_days(days);
    let (h, mi, s, milli) = (rem / 3_600_000, rem / 60_000 % 60, rem / 1000 % 60, rem % 1000);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{milli:03}Z")
}

/// `YYYY-MM-DD` (UTC) of Unix milliseconds: the `day` group key and rendered dates.
pub fn format_day(ms: i64) -> String {
    let (y, mo, d) = civil_from_days(ms.div_euclid(DAY_MS));
    format!("{y:04}-{mo:02}-{d:02}")
}

/// The year (UTC) of Unix milliseconds.
pub fn year(ms: i64) -> i64 {
    civil_from_days(ms.div_euclid(DAY_MS)).0
}

/// `Nov 3`, or `Nov 3, 2025` with its year (UTC): a day in a line that an agent pays for by the token.
pub fn format_short_day(ms: i64, with_year: bool) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (y, mo, d) = civil_from_days(ms.div_euclid(DAY_MS));
    let month = MONTHS[mo as usize - 1];
    if with_year {
        format!("{month} {d}, {y}")
    } else {
        format!("{month} {d}")
    }
}

/// `YYYY-MM` (UTC) of Unix milliseconds: the `month` group key.
pub fn format_month(ms: i64) -> String {
    let (y, mo, _) = civil_from_days(ms.div_euclid(DAY_MS));
    format!("{y:04}-{mo:02}")
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        _ => 28,
    }
}

fn digits(s: &[u8], at: usize, n: usize) -> Option<u32> {
    let part = s.get(at..at + n)?;
    let mut v = 0u32;
    for &c in part {
        if !c.is_ascii_digit() {
            return None;
        }
        v = v * 10 + u32::from(c - b'0');
    }
    Some(v)
}

/// Parses RFC 3339 (`2026-03-01T09:00:00Z`, `...00.5+01:00`, `t` and `z` accepted) to
/// `(seconds, nanos)` since the Unix epoch. Leap seconds (`:60`) are refused.
pub fn parse_rfc3339(s: &str) -> Result<(i64, i32), String> {
    let b = s.as_bytes();
    let bad = || format!("not an RFC 3339 time: {s:?}");
    let y = digits(b, 0, 4).ok_or_else(bad)?;
    if b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') || !matches!(b.get(10), Some(b'T' | b't')) {
        return Err(bad());
    }
    let mo = digits(b, 5, 2).ok_or_else(bad)?;
    let d = digits(b, 8, 2).ok_or_else(bad)?;
    if b.get(13) != Some(&b':') || b.get(16) != Some(&b':') {
        return Err(bad());
    }
    let h = digits(b, 11, 2).ok_or_else(bad)?;
    let mi = digits(b, 14, 2).ok_or_else(bad)?;
    let sec = digits(b, 17, 2).ok_or_else(bad)?;
    if y == 0 || !(1..=12).contains(&mo) || d == 0 || d > days_in_month(i64::from(y), mo) || h > 23 || mi > 59 || sec > 59 {
        return Err(bad());
    }
    let mut i = 19;
    let mut nanos: i64 = 0;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            if i - start < 9 {
                nanos = nanos * 10 + i64::from(b[i] - b'0');
            }
            i += 1;
        }
        let n = i - start;
        if n == 0 {
            return Err(bad());
        }
        for _ in n..9 {
            nanos *= 10;
        }
    }
    let offset_s: i64 = match b.get(i) {
        Some(b'Z' | b'z') if i + 1 == b.len() => 0,
        Some(&sign @ (b'+' | b'-')) if i + 6 == b.len() && b[i + 3] == b':' => {
            let oh = digits(b, i + 1, 2).ok_or_else(bad)?;
            let om = digits(b, i + 4, 2).ok_or_else(bad)?;
            if oh > 23 || om > 59 {
                return Err(bad());
            }
            let o = i64::from(oh * 3600 + om * 60);
            if sign == b'+' {
                o
            } else {
                -o
            }
        }
        _ => return Err(bad()),
    };
    let days = days_from_civil(i64::from(y), mo, d);
    let secs = days * 86_400 + i64::from(h * 3600 + mi * 60 + sec) - offset_s;
    Ok((secs, nanos as i32))
}

/// Unix milliseconds of a timestamp (nanoseconds below a millisecond are dropped).
pub fn timestamp_ms(t: &Timestamp) -> i64 {
    t.seconds * 1000 + i64::from(t.nanos.div_euclid(1_000_000))
}

/// The timestamp of Unix milliseconds.
pub fn ms_timestamp(ms: i64) -> Timestamp {
    Timestamp {
        seconds: ms.div_euclid(1000),
        nanos: (ms.rem_euclid(1000) * 1_000_000) as i32,
    }
}

/// Parses RFC 3339 to Unix milliseconds.
pub fn parse_ms(s: &str) -> Result<i64, String> {
    let (secs, nanos) = parse_rfc3339(s)?;
    Ok(secs * 1000 + i64::from(nanos / 1_000_000))
}

/// Parses a duration of the fixtures and of `list --around` (`1ms`, `30s`, `5m`, `36h`, `7d`).
pub fn parse_duration_ms(s: &str) -> Option<i64> {
    let split = s.find(|c: char| !c.is_ascii_digit())?;
    let (num, unit) = s.split_at(split);
    if num.is_empty() || num.starts_with('0') {
        return None;
    }
    let n: i64 = num.parse().ok()?;
    let mul = match unit {
        "ms" => 1,
        "s" => 1000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => DAY_MS,
        _ => return None,
    };
    n.checked_mul(mul)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        for s in [
            "2026-03-01T09:00:00.000Z",
            "1970-01-01T00:00:00.000Z",
            "2024-02-29T23:59:59.999Z",
            "0001-01-01T00:00:00.000Z",
            "1969-12-31T23:59:59.999Z",
        ] {
            assert_eq!(format_ms(parse_ms(s).unwrap()), s);
        }
        assert_eq!(
            parse_ms("2026-03-01T10:00:00+01:00").unwrap(),
            parse_ms("2026-03-01T09:00:00Z").unwrap()
        );
        assert_eq!(parse_ms("1970-01-01T00:00:00.0019Z").unwrap(), 1);
        assert_eq!(parse_ms("0001-01-01T00:00:00Z").unwrap(), MIN_MS);
        assert_eq!(format_day(parse_ms("2026-03-12T23:00:00Z").unwrap()), "2026-03-12");
        assert_eq!(format_month(parse_ms("2026-02-28T23:00:00Z").unwrap()), "2026-02");
        let (day, new_year) = (parse_ms("2026-12-31T23:59:59Z").unwrap(), parse_ms("2027-01-01T00:00:00Z").unwrap());
        assert_eq!((year(day), year(new_year)), (2026, 2027));
        assert_eq!(format_short_day(day, false), "Dec 31");
        assert_eq!(format_short_day(day, true), "Dec 31, 2026");
        assert_eq!(format_short_day(new_year, true), "Jan 1, 2027");
    }

    #[test]
    fn refuses_bad_times() {
        for s in [
            "2026-02-30T00:00:00Z",
            "2026-13-01T00:00:00Z",
            "2026-03-01 09:00:00Z",
            "2026-03-01T09:00:60Z",
            "2026-03-01T09:00:00",
            "2026-03-01T09:00:00.Z",
            "2026-03-01T09:00:00Zx",
        ] {
            assert!(parse_ms(s).is_err(), "{s}");
        }
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration_ms("7d"), Some(7 * DAY_MS));
        assert_eq!(parse_duration_ms("1ms"), Some(1));
        assert_eq!(parse_duration_ms("36h"), Some(36 * 3_600_000));
        assert_eq!(parse_duration_ms("0s"), None);
        assert_eq!(parse_duration_ms("5w"), None);
    }
}
