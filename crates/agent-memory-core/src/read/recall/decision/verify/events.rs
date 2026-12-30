//! Two dated events that are an answer only together.

use std::time::Duration;

use super::super::scope::Scoped;
use super::wording::format_memory;
use super::{ask, grounds, Clock};
use crate::model::enums::Kind;
use crate::ports::Verifier;
use crate::storage::Memory;

/// The two dated events that together answer a comparison such as "How many days passed between A
/// and B?", the earlier one first. Each pair of events goes to the verifier as one text.
pub(super) fn compare<'m>(
    query: &str,
    clock: Clock,
    scoped: &Scoped<'_>,
    in_place: bool,
    candidates: &[&'m Memory],
    verifier: &dyn Verifier,
    max_wait: Duration,
) -> Result<Option<(&'m Memory, &'m Memory)>, &'static str> {
    let events: Vec<&Memory> = candidates.iter().copied().filter(|m| m.kind() == Kind::Event).take(4).collect();
    let mut both: Vec<(&Memory, &Memory)> = Vec::new();
    for (i, &a) in events.iter().enumerate() {
        both.extend(
            events[i + 1..]
                .iter()
                .map(|&b| if a.valid_from <= b.valid_from { (a, b) } else { (b, a) }),
        );
    }
    both.truncate(4);
    if both.is_empty() {
        return Ok(None);
    }
    let texts: Vec<String> = both
        .iter()
        .map(|(a, b)| {
            format!(
                "{} {}",
                format_memory(a, clock, scoped, in_place),
                format_memory(b, clock, scoped, in_place)
            )
        })
        .collect();
    let pairs: Vec<(&str, &str)> = texts.iter().map(|text| (query, text.as_str())).collect();
    let scores = ask(verifier, &pairs, max_wait)?;
    Ok(both
        .into_iter()
        .zip(&scores)
        .filter(|(_, sc)| grounds(sc))
        .max_by(|a, b| a.1.support.total_cmp(&b.1.support))
        .map(|(pair, _)| pair))
}
