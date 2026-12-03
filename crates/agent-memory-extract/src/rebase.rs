//! Date rebasing for recorded outputs. A session is the same session whatever date a history
//! gives it, but the extraction input carries `reference_time`, so a cache keyed on the whole
//! input would extract it once per date. The key normalises `reference_time`; the file records
//! the reference time it was extracted at; a replay at another reference time shifts the stored
//! times by the difference: `valid_from`, `valid_to`, the `valid_to` of supersessions, and every
//! `YYYY-MM-DD` date written in a memory's text (the prompts ask for absolute dates in that
//! form). A month-only or spelled-out date in a text is not shifted.

use agent_memory_core::proto::time::{civil_from_days, days_from_civil, format_ms, parse_ms};
use serde_json::Value;

const MARKER: &str = "\"reference_time\":\"";
const DAY_MS: i64 = 86_400_000;

/// `input` with the value of `reference_time` replaced by a fixed word, and that value in
/// milliseconds (`None` when the input has none or it does not parse).
pub fn normalise(input: &str) -> (String, Option<i64>) {
    let Some(start) = input.find(MARKER).map(|i| i + MARKER.len()) else {
        return (input.to_string(), None);
    };
    let Some(len) = input[start..].find('"') else {
        return (input.to_string(), None);
    };
    let ms = parse_ms(&input[start..start + len]).ok();
    (format!("{}@reference_time{}", &input[..start], &input[start + len..]), ms)
}

fn shift_time(s: &str, delta: i64) -> Option<String> {
    parse_ms(s).ok().map(|ms| format_ms(ms + delta))
}

/// Shifts every `YYYY-MM-DD` of `text` by `days`.
fn shift_dates(text: &str, days: i64) -> String {
    let b = text.as_bytes();
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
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
        if is_date {
            let n = |r: std::ops::Range<usize>| text[r].parse::<i64>().unwrap_or(0);
            let (y, m, d) = (n(i..i + 4), n(i + 5..i + 7), n(i + 8..i + 10));
            if (1..=12).contains(&m) && (1..=31).contains(&d) {
                let (y, m, d) = civil_from_days(days_from_civil(y, m as u32, d as u32) + days);
                out.push_str(&format!("{y:04}-{m:02}-{d:02}"));
                i += 10;
                continue;
            }
        }
        // Copy one whole character.
        let c = text[i..].chars().next().unwrap_or(' ');
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// The payload of an extraction at `from` (ms) as it would read at `to`.
pub fn shift_payload(payload: &str, from: i64, to: i64) -> String {
    let delta = to - from;
    if delta == 0 {
        return payload.to_string();
    }
    let Ok(mut v) = serde_json::from_str::<Value>(payload) else {
        return payload.to_string();
    };
    let days = to.div_euclid(DAY_MS) - from.div_euclid(DAY_MS);
    let shift_field = |o: &mut Value, k: &str| {
        if let Some(t) = o.get(k).and_then(Value::as_str).and_then(|s| shift_time(s, delta)) {
            o[k] = Value::String(t);
        }
    };
    for m in v.get_mut("memories").and_then(Value::as_array_mut).into_iter().flatten() {
        shift_field(m, "valid_from");
        shift_field(m, "valid_to");
        if let Some(t) = m.get("text").and_then(Value::as_str).map(|t| shift_dates(t, days)) {
            m["text"] = Value::String(t);
        }
        for s in m.get_mut("supersedes").and_then(Value::as_array_mut).into_iter().flatten() {
            shift_field(s, "valid_to");
        }
    }
    v.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reference_time_is_normalised_out_of_the_key_input() {
        let a = r#"{"reference_time":"2023-05-20T02:21:00.000Z","messages":[]}"#;
        let b = r#"{"reference_time":"2024-01-01T10:00:00.000Z","messages":[]}"#;
        let (na, ra) = normalise(a);
        let (nb, rb) = normalise(b);
        assert_eq!(na, nb);
        assert_eq!(ra, parse_ms("2023-05-20T02:21:00.000Z").ok());
        assert_ne!(ra, rb);
        assert_eq!(normalise("{}"), ("{}".to_string(), None));
        assert_ne!(normalise(r#"{"reference_time":"x","messages":[1]}"#).0, na, "other content differs");
    }

    #[test]
    fn times_and_text_dates_shift_by_the_difference() {
        let p = r#"{"memories":[{"text":"On 2023-05-20 the user bought a bike (2023-05-2 and 12023-05-20 stay).","valid_from":"2023-05-20T00:00:00Z","valid_to":null,
            "supersedes":[{"ref":"c1","valid_to":"2023-05-19T00:00:00Z"}]}]}"#;
        let from = parse_ms("2023-05-21T10:00:00Z").unwrap();
        let to = parse_ms("2023-06-04T12:30:00Z").unwrap();
        let v: Value = serde_json::from_str(&shift_payload(p, from, to)).unwrap();
        let m = &v["memories"][0];
        assert_eq!(m["valid_from"], "2023-06-03T02:30:00.000Z", "shifted by the exact difference");
        assert_eq!(m["valid_to"], Value::Null, "null stays null");
        assert_eq!(m["supersedes"][0]["valid_to"], "2023-06-02T02:30:00.000Z");
        let text = m["text"].as_str().unwrap();
        assert!(text.starts_with("On 2023-06-03 the user bought"), "{text}");
        assert!(text.contains("(2023-05-2 and 12023-05-20 stay)"), "{text}");
        assert_eq!(shift_payload(p, from, from), p, "no difference, no change");
        assert_eq!(shift_payload("not json", from, to), "not json");
    }
}
