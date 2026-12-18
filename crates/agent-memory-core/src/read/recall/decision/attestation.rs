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
    let query = words(input.query.trim_end_matches(['?', '？']), false)?;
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
        let Some(speech) = words(&s.text, true) else {
            continue;
        };
        if !first_person(verb, task, &speech) {
            continue;
        }
        let Some(name) = words(name, false) else {
            continue;
        };
        for &row in input.rows {
            if row.stale
                || row.status != Status::Active
                || row.sensitivity != Sensitivity::Normal
                || !matches!(row.kind(), Kind::Fact | Kind::Event | Kind::Observation)
                || row.text.len() > GIST_MAX
                || !matches!(row.trust, Trust::Person | Trust::Admin | Trust::Agent)
                || !matches!(row.origin, Origin::Remember | Origin::Capture)
                || row.source.is_some()
                || row.triple.is_some()
                || !input.mentions.iter().any(|m| m.node == author && m.memory == row.rid)
            {
                continue;
            }
            let Some(claim) = words(&row.text, false) else {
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

fn words(text: &str, allow_and: bool) -> Option<Vec<String>> {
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
                    | "without"
            ) || (!allow_and && w == "and")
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
    if rest.starts_with(task)
        && (rest.len() == task.len()
            || matches!(
                rest.get(task.len()).map(String::as_str),
                Some("for" | "on" | "at" | "during" | "this" | "next")
            ))
    {
        return true;
    }
    if task.len() < 4 || !rest.contains(&task[0]) {
        return false;
    }
    let func = |w: &str| matches!(w, "a" | "an" | "the" | "s" | "of" | "for" | "in" | "on" | "to" | "as" | "into");
    let task_content: Vec<&str> = task.iter().map(String::as_str).filter(|w| !func(w)).collect();
    if task_content.len() < 3 || !task_content.iter().all(|w| rest.iter().any(|r| r == w)) {
        return false;
    }
    // Check that every extra word before a trailing time/purpose adjunct is a benign quantifier,
    // pronoun, or light coordinating verb ("take ... and ... them"), never a different head noun.
    let mut seen_all_at = 0usize;
    for w in &task_content {
        if let Some(pos) = rest.iter().position(|r| r == w) {
            seen_all_at = seen_all_at.max(pos + 1);
        }
    }
    let tail_ok = seen_all_at == rest.len()
        || matches!(
            rest.get(seen_all_at).map(String::as_str),
            Some("for" | "on" | "at" | "during" | "this" | "next")
        );
    let prefix_ok = rest[..seen_all_at].iter().all(|w| {
        let s = w.as_str();
        func(s) || task_content.contains(&s) || matches!(s, "all" | "every" | "empty" | "spare" | "extra" | "take" | "and" | "them" | "it")
    });
    tail_ok && prefix_ok
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offering_and_completing_are_distinct() {
        let q = words("Who offered to proofread the draft", false).unwrap();
        let (verb, task) = undertaking(&q[1..]).unwrap();
        assert!(first_person(
            verb,
            task,
            &words("I can proofread the draft on Saturday.", true).unwrap()
        ));
        assert!(!first_person(
            verb,
            task,
            &words("I can proofread the draft proposal.", true).unwrap()
        ));
        assert!(!first_person(verb, task, &words("He can proofread the draft.", true).unwrap()));
        assert!(words("I can proofread the draft if needed.", true).is_none());
        assert!(undertaking(&words("finished proofreading the draft", false).unwrap()).is_none());
        let q2 = words("Who offered to translate the radio transcripts into Spanish", false).unwrap();
        let (v2, t2) = undertaking(&q2[1..]).unwrap();
        assert!(first_person(
            v2,
            t2,
            &words(
                "I can take the radio transcripts and translate them into Spanish for the community broadcast.",
                true
            )
            .unwrap()
        ));
        let q3 = words("Who has offered to sew mesh covers for the leaf litter trays", false).unwrap();
        let (v3, t3) = undertaking(&q3[1..]).unwrap();
        assert!(first_person(
            v3,
            t3,
            &words("I can sew mesh covers for all the leaf litter trays this weekend.", true).unwrap()
        ));
        let q4 = words("Who offered to record the workshop's stop announcements in Cantonese", false).unwrap();
        let (v4, t4) = undertaking(&q4[1..]).unwrap();
        assert!(first_person(
            v4,
            t4,
            &words("I can record the stop announcements in Cantonese for the workshop.", true).unwrap()
        ));
    }
}
