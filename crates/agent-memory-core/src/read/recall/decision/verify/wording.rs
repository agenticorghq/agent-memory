//! What the verifier reads of a memory or a message.

use agent_memory_proto::time::{civil_from_days, format_day};

use super::super::scope::Scoped;
use crate::model::enums::Kind;
use crate::read::recall::episodes::Snippet;
use crate::storage::*;

const DAY: i64 = 86_400_000;
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The time that a question is about.
#[derive(Clone, Copy, Debug)]
pub(in crate::read::recall) struct Clock {
    pub at: Millis,
    /// The caller asks how it was then. Otherwise the time is now.
    pub past: bool,
}

impl Clock {
    /// "Where was the office in March?" finds no March in "The office is in Lisbon". That this was so in March is
    /// known from the store, so the verifier is told, in the question too in case that doesn't say it.
    pub fn held(self, text: String) -> String {
        if !self.past {
            return text;
        }
        let (year, month, _) = civil_from_days(self.at.div_euclid(DAY));
        format!("In {} {year}: {text}", MONTHS[month as usize - 1])
    }
}

/// A memory with who said it and, for an event, when it was. `in_place` puts what stood before it in front.
pub(super) fn format_memory(m: &Memory, clock: Clock, scoped: &Scoped<'_>, in_place: bool) -> String {
    let mut text = spoken(scoped.said_by.name(m.rid), &m.text);
    let setting = scoped.settings.get(&m.rid).filter(|_| in_place);
    if let Some(around) = setting.and_then(|s| s.around(&text)) {
        text = around;
    }
    if m.kind() != Kind::Event {
        return clock.held(text);
    }
    let rel = match clock.at.div_euclid(DAY) - m.valid_from.div_euclid(DAY) {
        0 => "today".to_string(),
        1 => "yesterday".to_string(),
        -1 => "tomorrow".to_string(),
        d if d > 1 => format!("{d} days ago"),
        d => format!("in {} days", -d),
    };
    format!(
        "[Event {rel} ({}) | Today {}] {text}",
        format_day(m.valid_from),
        format_day(clock.at)
    )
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
