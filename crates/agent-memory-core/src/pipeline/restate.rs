//! A fact told again in other words: once the verifier is sure that a newer memory says the same as
//! an older one, the newer is retired into it, as an exact twin is at stage link. The retired memory
//! stays readable. Whatever could make the two different facts keeps both.

use std::collections::BTreeSet;
use std::time::Duration;

use crate::error::ApiError;
use crate::model::enums::{Kind, Stage, Status};
use crate::ports::Verifier;
use crate::proto::v1::MentionRole;
use crate::read::said_by::SaidBy;
use crate::storage::*;

use super::consolidate::SURE;
use super::link::{merge, renew, same_tags};

/// Words that start a sentence with a capital without naming anything.
const FUNCTION_WORDS: &[&str] = &[
    "a", "also", "an", "and", "as", "at", "before", "but", "by", "for", "from", "he", "her", "his", "i", "in", "it", "its", "my", "note",
    "of", "on", "our", "she", "so", "the", "their", "they", "to", "we", "with", "you", "your",
];

/// Small words that change what is said: when it happened, that it happened once more, or that it did not.
const TELLING_WORDS: &[&str] = &[
    "again",
    "another",
    "last",
    "never",
    "next",
    "no",
    "not",
    "this",
    "today",
    "tomorrow",
    "tonight",
    "yesterday",
];

/// A request or a to-do answers these, the fact it names does not. English for every language: the verifier
/// reads across them.
const TO_DO: [&str; 2] = ["What do I need to do?", "What am I asked to do?"];

/// How far apart two memories may answer [`TO_DO`] and still say the same.
const TO_DO_APART: f32 = 0.3;

/// How long the second look waits for a busy verifier.
const WAIT: Duration = Duration::from_secs(1);

/// Which of the `supports` of a plan may be merged: the same sentence in one voice as it is, and a pair in
/// other words that the verifier is [`SURE`] of only after a second look. `known` holds their memories.
pub(super) fn mergeable(
    v: &dyn Verifier,
    supports: &[(MemRid, MemRid, f32)],
    known: &[&Memory],
    said_by: &SaidBy,
) -> Vec<(MemRid, MemRid)> {
    let memory = |rid| known.iter().find(|m| m.rid == rid);
    supports
        .iter()
        .filter(|(_, _, same)| *same >= SURE)
        .filter(|(newer, older, _)| match (memory(*newer), memory(*older)) {
            (Some(newer), Some(older)) => said_by.repeats(newer, older) || same_thing(v, &newer.text, &older.text),
            _ => false,
        })
        .map(|&(newer, older, _)| (newer, older))
        .collect()
}

/// The second look: the older says the same as the newer too, and both or neither are something to do.
/// A verifier that fails or is too busy says no.
fn same_thing(v: &dyn Verifier, newer: &str, older: &str) -> bool {
    let Ok(Some(back)) = v.relate(&[(older, newer)]) else {
        return false;
    };
    if !back.first().is_some_and(|r| r.same >= SURE) {
        return false;
    }
    let asked: Vec<(&str, &str)> = [newer, older]
        .iter()
        .flat_map(|&text| TO_DO.map(|question| (question, text)))
        .collect();
    let Ok(Some(scores)) = v.verify_within(&asked, WAIT) else {
        return false;
    };
    let [a, b, c, d] = scores.as_slice() else {
        return false;
    };
    (a.support.max(b.support) - c.support.max(d.support)).abs() < TO_DO_APART
}

/// The words of `text` that tell two memories apart: numbers, names and [`TELLING_WORDS`].
fn marks(text: &str) -> BTreeSet<String> {
    // "Doesn't" and "cannot" deny as "not" does, and the words below are taken apart at the apostrophe.
    let lower = text.to_lowercase().replace('\u{2019}', "'");
    let denied = lower.contains("n't") || lower.split(|c: char| !c.is_alphanumeric()).any(|w| w == "cannot");
    text.split(|c: char| !c.is_alphanumeric())
        .filter_map(|w| {
            let lower = w.to_lowercase();
            let named = w.chars().any(|c| c.is_numeric() || c.is_uppercase()) && !FUNCTION_WORDS.contains(&lower.as_str());
            // "This" at the start of a note names no time either, but keeping both then is the safe side.
            (named || TELLING_WORDS.contains(&lower.as_str())).then_some(lower)
        })
        .chain(denied.then(|| "not".to_string()))
        .collect()
}

/// Retires the newer of two memories that say the same into the older one, if nothing but the wording
/// tells them apart and the verifier is [`SURE`] of it. Returns the one that is gone: of two wishes the older ([`renew`]).
///
/// The newer one stays until it has been compared itself, as only then is it known what it ends: its
/// stage says so, or it is the memory `applying` whose links have just been written.
pub(super) fn retire(
    txn: &mut dyn WriteTxn,
    newer: MemRid,
    older: MemRid,
    same: f32,
    applying: Option<MemRid>,
    now: Millis,
) -> Result<Option<MemRid>, ApiError> {
    if same < SURE {
        return Ok(None);
    }
    let rows = txn.memories(&[newer, older])?;
    let row = |rid| rows.iter().find(|m| m.rid == rid);
    let (Some(newer), Some(older)) = (row(newer), row(older)) else {
        return Ok(None);
    };
    if newer.stage < Stage::Consolidated && applying != Some(newer.rid) {
        return Ok(None);
    }
    let said_by = SaidBy::load(txn, &[newer.rid, older.rid])?;
    restated(txn, newer, older, &said_by, now)
}

/// Retires `newer` into `older` if nothing but the wording tells them apart. The caller has found
/// that they say the same; both rows are as they are now.
fn restated(txn: &mut dyn WriteTxn, newer: &Memory, older: &Memory, said_by: &SaidBy, now: Millis) -> Result<Option<MemRid>, ApiError> {
    let open = |m: &Memory| m.status == Status::Active && !m.is_rule() && !m.stale && m.valid_at(now) && m.valid_to.is_none();
    let alike = open(newer)
        && open(older)
        && newer.supersedes.is_none()
        // What happened twice is two events. Fact or opinion is only how the same words were filed.
        && newer.kind() != Kind::Event
        && older.kind() != Kind::Event
        // A lesson carries more weight than a fact that says the same.
        && (newer.kind() != Kind::Lesson || older.kind() == Kind::Lesson)
        && newer.trajectory == older.trajectory
        && newer.trust == older.trust
        && newer.sensitivity == older.sensitivity
        && newer.polarity == older.polarity
        && newer.stack == older.stack
        && newer.triple == older.triple
        && newer.subject_rid == older.subject_rid
        && newer.object_rid == older.object_rid
        // Two sources that agree corroborate each other.
        && newer.source == older.source
        && same_tags(newer, older)
        && !newer.has_detail
        // What two people said are two facts, and so is what one said and what nobody is known to have said.
        && said_by.one_voice(newer, older)
        // "A coffee on Monday" and "a coffee on Tuesday", or "a coffee", are not one coffee.
        && marks(&newer.text) == marks(&older.text);
    if !alike {
        return Ok(None);
    }
    // A fact that somebody disputes may have been told again to settle it: its date then matters.
    // Some conflicts are linked one way only.
    let disputed = txn.links(&[older.rid, newer.rid], Direction::Both, Some(&[LinkType::Contradicts]), 1)?;
    if !disputed.is_empty() {
        return Ok(None);
    }
    // Where news has ended one part of a memory, only links say so: the one that ended it is not retired,
    // and the whole told again afterwards is news.
    let ends = txn.links(&[newer.rid], Direction::Out, Some(&[LinkType::Supersedes]), 1)?;
    let ended = txn.links(&[older.rid, newer.rid], Direction::In, Some(&[LinkType::Supersedes]), 1)?;
    if !ends.is_empty() || !ended.is_empty() {
        return Ok(None);
    }
    if renew(txn, newer, older, now)? {
        return Ok(Some(older.rid));
    }
    // What the newer one is about stays findable through the older one.
    let mentions: Vec<Mention> = txn
        .mentions_in(&[newer.rid])?
        .into_iter()
        // Who said the older one stays as it is.
        .filter(|m| m.role != MentionRole::Author as i32)
        .map(|m| Mention { memory: older.rid, ..m })
        .collect();
    txn.put_mentions(&mentions)?;
    merge(txn, newer, older, now)?;
    Ok(Some(newer.rid))
}

#[cfg(test)]
mod tests {
    use super::marks;

    #[test]
    fn a_lead_in_or_other_words_mark_nothing() {
        for (newer, older) in [
            ("By the way: Henrik's birthday is on 13 April.", "Henrik's birthday is on 13 April."),
            (
                "Before I forget it: Adaeze is allergic to peanuts.",
                "Adaeze is allergic to peanuts.",
            ),
            ("The disk of draco holds 1320 GB.", "draco has a disk of 1320 GB."),
            (
                "Callum's phone extension is 3601.",
                "For your notes: Callum can be reached at extension 3601.",
            ),
        ] {
            assert_eq!(marks(newer), marks(older), "{newer} / {older}");
        }
    }

    #[test]
    fn another_number_name_day_or_time_marks_something_new() {
        for (newer, older) in [
            ("Ines lives in Graz.", "Ines lives in Cork."),
            ("Callum lives in Cork.", "Ines lives in Cork."),
            ("Tundra went from Redis to Cassandra.", "We have migrated Tundra to Cassandra."),
            ("draco has a disk of 2640 GB.", "draco has a disk of 1320 GB."),
            ("I had a coffee on Tuesday.", "I had a coffee on Monday."),
            ("I had a coffee.", "I had a coffee on Monday."),
            ("I had a coffee again.", "I had a coffee."),
            ("I had another coffee.", "I had a coffee."),
            ("Ines does not eat fish.", "Ines does eat fish."),
            ("Ines doesn't eat fish.", "Ines does eat fish."),
            ("Ines can\u{2019}t swim.", "Ines can swim."),
            ("Ines cannot swim.", "Ines can swim."),
        ] {
            assert_ne!(marks(newer), marks(older), "{newer} / {older}");
        }
    }
}
