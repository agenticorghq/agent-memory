//! Partial updates to multi-part memories (T-A1459).
//!
//! A single memory often records several independent facts (for example, the running versions of
//! several services). When a later memory updates only one part, whole-memory comparison can only
//! close the entire older memory (losing the unchanged parts) or flag a conflict (leaving Recall
//! ambiguous).
//!
//! To avoid extra model work, parts are compared **only** when the whole-memory comparison already
//! says the two memories disagree (`Verdict::Contradicts`) or that the older one is over
//! (`Verdict::Replaces`). A memory has parts where it has several sentences or clauses set off by
//! `;`, or where one sentence lists several things ("A, B and C"). A comma alone separates nothing.
//! When in doubt, the memory stays as it is today.
//!
//! When some (but not all) parts are replaced, consolidation keeps `older.valid_to` open and
//! records a `LinkType::Supersedes(newer -> older)` edge. Recall uses that edge to put `newer`
//! first when both match a question about the changed part, while unchanged parts stay answered by
//! `older`.

mod split;

use std::borrow::Cow;

use crate::ports::{MemoryCurator, Verifier};
use crate::read::said_by::SaidBy;
use crate::storage::Memory;

use super::consolidate::{askable, may_replace, verdict, Verdict, LIKELY, SURE};
use super::listen;
pub(super) use split::only_adds;
use split::split_parts;

/// Result of comparing a newer memory against the standalone parts of an older multi-part memory.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Outcome {
    /// Leave the whole-memory verdict unchanged (not multi-part, ineligible, or no part replaced).
    Unchanged,
    /// Every standalone part of `older` is replaced by `newer`: close `older.valid_to`.
    Full(f32),
    /// Some (`1..N-1`) parts of `older` are replaced by `newer`: keep `older.valid_to` open,
    /// drop any `Contradicts` edge, and record `LinkType::Supersedes(newer -> older)`.
    Partial(f32),
}

/// Compares `newer` against each standalone part of `older` when the whole-memory `verdict`
/// already says they disagree (`Contradicts`) or that `older` is over (`Replaces`).
///
/// Makes zero model calls for any other verdict, ineligible pairs, or single-part memories.
pub(super) fn assess(
    verifier: &dyn Verifier,
    curator: Option<&dyn MemoryCurator>,
    newer: &Memory,
    older: &Memory,
    whole: Verdict,
    said_by: &SaidBy,
) -> Outcome {
    if !matches!(whole, Verdict::Replaces(_) | Verdict::Contradicts(_)) {
        return Outcome::Unchanged;
    }
    if !may_replace(newer, older) {
        return Outcome::Unchanged;
    }

    let parts = split_parts(&older.text);
    if parts.len() < 2 {
        return Outcome::Unchanged;
    }

    // Preserve speaker framing when two different people spoke, matching `consolidate::matches`.
    let differ = said_by.differ(newer, older);
    let newer_voice: Cow<'_, str> = if differ { said_by.voice(newer) } else { Cow::Borrowed(&newer.text) };
    let older_speaker = if differ { said_by.name(older.rid) } else { None };
    let older_voices: Vec<Cow<'_, str>> = parts
        .iter()
        .map(|p| match older_speaker {
            Some(name) => Cow::Owned(format!("{name}: {p}")),
            None => Cow::Borrowed(p.as_ref()),
        })
        .collect();

    let pairs: Vec<(&str, &str)> = older_voices.iter().map(|p| (newer_voice.as_ref(), p.as_ref())).collect();
    let Ok(Some(relations)) = verifier.relate(&pairs) else {
        return Outcome::Unchanged;
    };
    if relations.len() != parts.len() {
        return Outcome::Unchanged;
    }

    let mut replaced: Vec<Option<f32>> = vec![None; parts.len()];
    let mut disputed: Vec<usize> = Vec::new();
    for (idx, rel) in relations.iter().enumerate() {
        match verdict(rel, newer, older) {
            Verdict::Replaces(conf) => replaced[idx] = Some(conf),
            Verdict::Contradicts(conf) if conf >= SURE => disputed.push(idx),
            _ => {}
        }
    }

    // Ask the curator once (batched) for any part where the verifier is SURE they disagree,
    // matching `consolidate::update`'s one-voice and short-quote guards.
    let newer_short = !newer.has_detail && newer.text.chars().count() <= listen::MAX_QUOTE_CHARS;
    if !disputed.is_empty() && newer_short && !older.has_detail && said_by.one_voice(newer, older) {
        if let Some(c) = curator {
            let ask_indices: Vec<usize> = disputed
                .into_iter()
                .filter(|&i| parts[i].chars().count() <= listen::MAX_QUOTE_CHARS)
                .collect();
            if !ask_indices.is_empty() {
                let texts: Vec<&str> = ask_indices.iter().map(|&i| parts[i].as_ref()).collect();
                if let Ok(Some(odds)) = c.outdated(&newer.text, &texts) {
                    for (idx, score) in ask_indices.into_iter().zip(odds) {
                        if score >= LIKELY {
                            replaced[idx] = Some(score);
                        }
                    }
                }
            }
        }
    }

    summarize(&replaced)
}

/// Compares `newer` against each standalone part of `older` using the curator alone, called only
/// after whole-memory `update` or `overtake` already decided `older` is over.
///
/// Makes zero model calls for ineligible or single-part memories.
pub(super) fn assess_curator(curator: &dyn MemoryCurator, newer: &Memory, older: &Memory, said_by: &SaidBy) -> Outcome {
    if !askable(newer, older) {
        return Outcome::Unchanged;
    }

    let parts = split_parts(&older.text);
    if parts.len() < 2 {
        return Outcome::Unchanged;
    }

    let differ = said_by.differ(newer, older);
    let news: Cow<'_, str> = if differ { said_by.voice(newer) } else { Cow::Borrowed(&newer.text) };
    let older_speaker = if differ { said_by.name(older.rid) } else { None };
    let older_voices: Vec<Cow<'_, str>> = parts
        .iter()
        .map(|p| match older_speaker {
            Some(name) => Cow::Owned(format!("{name}: {p}")),
            None => Cow::Borrowed(p.as_ref()),
        })
        .collect();

    let texts: Vec<&str> = older_voices.iter().map(|p| p.as_ref()).collect();
    let Ok(Some(odds)) = curator.outdated(&news, &texts) else {
        return Outcome::Unchanged;
    };
    if odds.len() != parts.len() {
        return Outcome::Unchanged;
    }

    let replaced: Vec<Option<f32>> = odds.into_iter().map(|score| (score >= LIKELY).then_some(score)).collect();
    summarize(&replaced)
}

fn summarize(replaced: &[Option<f32>]) -> Outcome {
    let replaced_count = replaced.iter().filter(|r| r.is_some()).count();
    if replaced_count == 0 {
        return Outcome::Unchanged;
    }
    let max_conf = replaced.iter().flatten().copied().fold(0.0f32, f32::max);
    if replaced_count == replaced.len() {
        Outcome::Full(max_conf)
    } else {
        Outcome::Partial(max_conf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(text: &str) -> Vec<String> {
        split_parts(text).into_iter().map(Cow::into_owned).collect()
    }

    #[test]
    fn splits_sentences_semicolons_and_newlines() {
        assert_eq!(
            parts("Depot-1 runs v2.1.4. Depot-2 runs v2.1.4. Depot-3 runs v2.1.3."),
            vec!["Depot-1 runs v2.1.4.", "Depot-2 runs v2.1.4.", "Depot-3 runs v2.1.3."]
        );
        assert_eq!(
            parts("Depot-1: v2.1.4; Depot-2: v2.1.4; Depot-3: v2.1.3"),
            vec!["Depot-1: v2.1.4", "Depot-2: v2.1.4", "Depot-3: v2.1.3"]
        );
        assert_eq!(
            parts("Current versions:\nDepot-1 runs v2.1.4\nDepot-2 runs v2.1.4"),
            vec!["Depot-1 runs v2.1.4", "Depot-2 runs v2.1.4"]
        );
    }

    #[test]
    fn does_not_split_non_list_commas_or_relations() {
        assert_eq!(
            parts("Ana, who leads the team, lives in Porto."),
            vec!["Ana, who leads the team, lives in Porto."]
        );
        assert_eq!(
            parts("Depot-1, south gate, closes at nine."),
            vec!["Depot-1, south gate, closes at nine."]
        );
        assert_eq!(parts("On Monday, Ana moved to Porto."), vec!["On Monday, Ana moved to Porto."]);
        assert_eq!(
            parts("Ana works at Acme, which is in Porto."),
            vec!["Ana works at Acme, which is in Porto."]
        );
        assert_eq!(
            parts("The difference between Oslo and Turin is clear."),
            vec!["The difference between Oslo and Turin is clear."]
        );
        assert_eq!(
            parts("She works at Acme and lives in Porto."),
            vec!["She works at Acme and lives in Porto."]
        );
    }

    #[test]
    fn a_comma_alone_separates_nothing() {
        for text in [
            "Now that I think of it, I still have to repaint the shed",
            "Depot-1 runs v2.1.4, Depot-2 runs v2.1.4, Depot-3 runs v2.1.3",
            "Depot-1 runs v2.1.4, Depot-2 runs v2.1.4, and Depot-3 runs v2.1.3",
            "Honestly, we need paint and brushes.",
        ] {
            assert_eq!(parts(text), vec![text]);
        }
    }

    #[test]
    fn lead_ins_and_fillers_are_no_parts() {
        assert_eq!(
            parts("Oh, one more thing. I still have to repaint the shed."),
            vec!["I still have to repaint the shed."]
        );
        assert_eq!(
            parts("Quick update. Invite Clara and Mateo to the review. Thanks!"),
            vec!["Invite Clara to the review.", "Invite Mateo to the review."]
        );
    }

    #[test]
    fn brackets_and_quotes_stay_whole() {
        assert_eq!(
            parts("Invite Nora Falk (Sales, North) and Ben Ito (Ops and Stores) to the review."),
            vec![
                "Invite Nora Falk (Sales, North) to the review.",
                "Invite Ben Ito (Ops and Stores) to the review."
            ]
        );
        assert_eq!(
            parts("She likes \"Salt, Sand and Sea\" and “Zoë’s Café”."),
            vec!["She likes \"Salt, Sand and Sea\".", "She likes “Zoë’s Café”."]
        );
    }

    #[test]
    fn additions_are_told_from_changes() {
        for news in [
            "Please also invite Nora.",
            "Add Ben to the list too.",
            "Additionally, please copy the Finance Lead. Thanks!",
            "We've also added Mira to the rota.",
        ] {
            assert!(only_adds(news), "{news}");
        }
        for news in [
            "Invite Nora.",
            "I also moved to a town like Porto.",
            "Also invite Nora instead of Ben.",
            "Please also add Nora. Ben isn't coming.",
            "I also finished repainting the shed.",
        ] {
            assert!(!only_adds(news), "{news}");
        }
    }

    #[test]
    fn splits_coordinated_lists_into_projected_sentences() {
        assert_eq!(
            parts("The brief should be sent to the Operations Lead and the Design Reviewer."),
            vec![
                "The brief should be sent to the Operations Lead.",
                "The brief should be sent to the Design Reviewer."
            ]
        );
        assert_eq!(
            parts("Invite Clara, Mateo, and Priya to the Friday review."),
            vec![
                "Invite Clara to the Friday review.",
                "Invite Mateo to the Friday review.",
                "Invite Priya to the Friday review."
            ]
        );
        assert_eq!(
            parts("Stakeholders: Finance Lead, Ops Manager, and Legal Counsel."),
            vec![
                "Stakeholders: Finance Lead.",
                "Stakeholders: Ops Manager.",
                "Stakeholders: Legal Counsel."
            ]
        );
        assert_eq!(
            parts("Clara and Mateo are on the release team."),
            vec!["Clara are on the release team.", "Mateo are on the release team."]
        );
        assert_eq!(
            parts("She likes tea, coffee, and juice."),
            vec!["She likes tea.", "She likes coffee.", "She likes juice."]
        );
    }

    #[test]
    fn sentences_win_over_commas() {
        assert_eq!(
            parts("Ana, who leads the team, lives in Porto. Bob lives in Madrid."),
            vec!["Ana, who leads the team, lives in Porto.", "Bob lives in Madrid."]
        );
    }
}
