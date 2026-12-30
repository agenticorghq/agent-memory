//! How the verifier is shown memories and messages.

use super::Snippet;
use crate::model::enums::Kind;
use crate::read::said_by::SaidBy;
use crate::storage::Memory;

/// Formats a UTC date (`YYYY-MM-DD`) from millisecond epoch timestamp without chrono/time deps.
fn iso_date(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    // Howard Hinnant's civil-from-days algorithm (Gregorian proleptic calendar).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

pub(super) fn format_memory(m: &Memory, clock: i64, said_by: &SaidBy) -> String {
    let text = spoken(said_by.name(m.rid), &m.text);
    if m.kind() == Kind::Event {
        let days_ago = clock.div_euclid(86_400_000) - m.valid_from.div_euclid(86_400_000);
        let rel = match days_ago {
            0 => "today".to_string(),
            1 => "yesterday".to_string(),
            -1 => "tomorrow".to_string(),
            d if d > 1 => format!("{d} days ago"),
            d => format!("in {} days", -d),
        };
        format!("[Event {} ({}) | Today {}] {}", rel, iso_date(m.valid_from), iso_date(clock), text)
    } else {
        text
    }
}

pub(super) fn format_snippet(s: &Snippet) -> String {
    spoken(s.author_name.as_deref(), &s.text)
}

/// A question of a stored conversation together with what was said then.
pub(super) fn format_exchange(s: &Snippet, said: [Option<&str>; 2]) -> String {
    said.into_iter().flatten().fold(format_snippet(s), |text, said| text + " " + said)
}

/// Words with who said them, as the verifier reads both memories and messages.
fn spoken(speaker: Option<&str>, text: &str) -> String {
    match speaker {
        Some(name) => format!("[Speaker: {name}] {text}"),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_date_formats_known_epochs() {
        assert_eq!(iso_date(0), "1970-01-01");
        assert_eq!(iso_date(1_735_689_600_000), "2025-01-01");
    }
}
