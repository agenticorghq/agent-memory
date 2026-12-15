//! An authored offer is stronger when an independent visible claim
//! attributes the same work to that person. Treat the two as one unit.

use super::{fts, relevance, review::Review, Decision, Kind, Proof};
use crate::model::{
    enums::{Sensitivity, Status, Trust},
    memory::Origin,
};
use crate::read::recall::{episodes::SNIPPET_BYTES, pack::GIST_MAX, trace::ReviewResult};

pub(super) fn requested(query: &str) -> bool {
    query.len() <= 384 && query.split_whitespace().next().is_some_and(|s| s.eq_ignore_ascii_case("who"))
}

pub(super) fn resolve(input: &Review<'_>, proof: &mut Proof) -> Option<Decision> {
    if !requested(input.query) || input.mentions.is_empty() {
        return None;
    }
    let query = words(input.query.trim_end_matches(['?', '？']))?;
    let (verb, task) = undertaking(&query[1..])?;
    if task.len() < 3 {
        return None;
    }
    let trace = &mut proof.review;
    let mut matched = None;
    for &(index, s) in input.snippets {
        let (Some(author), Some(name), Some(_)) = (s.hit.author, s.author_name.as_ref(), s.author_ref.as_ref()) else {
            continue;
        };
        if !input.speakers.reviewable[index]
            || s.hit.text.len() > SNIPPET_BYTES
            || s.text.len() > SNIPPET_BYTES
            || !s.hit.text.split_whitespace().eq(s.text.split_whitespace())
            || name.len() > 384
        {
            continue;
        }
        let Some(speech) = words(&s.text) else {
            continue;
        };
        if !first_person(verb, task, &speech) {
            continue;
        }
        let Some(name) = words(name) else {
            continue;
        };
        for &row in input.rows {
            if row.stale
                || row.status != Status::Active
                || row.sensitivity != Sensitivity::Normal
                || !matches!(row.kind(), Kind::Fact | Kind::Event | Kind::Observation)
                || row.text.len() > GIST_MAX
                || !matches!(row.trust, Trust::Person | Trust::Admin)
                || !matches!(row.origin, Origin::Remember | Origin::Capture)
                || row.source.is_some()
                || row.triple.is_some()
                || !input.mentions.iter().any(|m| m.node == author && m.memory == row.rid)
            {
                continue;
            }
            let Some(claim) = words(&row.text) else {
                continue;
            };
            let Some((actual, payload)) = claim.strip_prefix(name.as_slice()).and_then(undertaking) else {
                continue;
            };
            if actual != verb || task != payload {
                continue;
            }
            if matched.is_some() {
                trace.result = ReviewResult::Competing;
                return Some(Decision::Abstain);
            }
            matched = Some((row, index, &s.text));
        }
    }
    let (row, index, text) = matched?;
    for passage in [&row.text, text] {
        trace.scored += 1;
        if relevance::score(input.query, passage) < relevance::RECALL_FLOOR {
            trace.result = ReviewResult::Weak;
            return Some(Decision::Abstain);
        }
        trace.above_floor += 1;
    }
    trace.result = ReviewResult::Corroborated;
    Some(Decision::Corroborated(row.rid, index))
}

fn words(text: &str) -> Option<Vec<String>> {
    let text = text.trim().trim_end_matches(['.', '!']);
    if text.is_empty() || text.contains(['?', '？', '!', '.', '…', '"', '“', '”', ':', ';', ',']) {
        return None;
    }
    let words: Vec<_> = fts::unicode61(text).into_iter().map(|w| w.text).collect();
    if words.is_empty()
        || words.len() > 48
        || words.iter().any(|w| {
            matches!(
                w.as_str(),
                "not"
                    | "t"
                    | "no"
                    | "never"
                    | "if"
                    | "unless"
                    | "instead"
                    | "only"
                    | "maybe"
                    | "possibly"
                    | "perhaps"
                    | "or"
                    | "but"
                    | "and"
                    | "without"
            )
        })
    {
        return None;
    }
    Some(words)
}

fn undertaking(words: &[String]) -> Option<(&str, &[String])> {
    let words = if words.first().is_some_and(|w| w == "has" || w == "had") {
        &words[1..]
    } else {
        words
    };
    let [verb, to, task @ ..] = words else {
        return None;
    };
    let kind = match verb.as_str() {
        "offered" | "volunteered" => "offer",
        "promised" => "promise",
        "agreed" => "agree",
        _ => return None,
    };
    (to == "to").then_some((kind, task))
}

fn first_person(verb: &str, task: &[String], speech: &[String]) -> bool {
    let [speaker, modal, rest @ ..] = speech else {
        return false;
    };
    if speaker != "i" {
        return false;
    }
    if let Some((actual, payload)) = undertaking(&speech[1..]) {
        return actual == verb && task == payload;
    }
    // A bare ability statement cannot establish an offer. It may
    // corroborate an independent assertion of the identical task.
    if verb != "offer" || !matches!(modal.as_str(), "can" | "will" | "ll") {
        return false;
    }
    rest.starts_with(task)
        && (rest.len() == task.len()
            || matches!(
                rest.get(task.len()).map(String::as_str),
                Some("for" | "on" | "at" | "during" | "this")
            ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offering_and_completing_are_distinct() {
        let q = words("Who offered to proofread the draft").unwrap();
        let (verb, task) = undertaking(&q[1..]).unwrap();
        assert!(first_person(verb, task, &words("I can proofread the draft on Saturday.").unwrap()));
        assert!(!first_person(verb, task, &words("I can proofread the draft proposal.").unwrap()));
        assert!(!first_person(verb, task, &words("He can proofread the draft.").unwrap()));
        assert!(words("I can proofread the draft if needed.").is_none());
        assert!(undertaking(&words("finished proofreading the draft").unwrap()).is_none());
    }
}
