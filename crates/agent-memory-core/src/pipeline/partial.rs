//! Partial updates to multi-part memories (T-A1459).
//!
//! A single memory often records several independent facts (for example, the running versions of
//! several services). When a later memory updates only one of them, closing the whole older memory
//! loses the rest, and marking a conflict leaves Recall ambiguous.
//!
//! An older memory is over in part only if the news names one of its parts and not the others, going
//! by the words that one part has and the others lack. News that names no part or several is judged
//! against the whole memory. A memory has parts where it has several sentences or clauses set off by
//! `;`, or where one sentence lists several things ("A, B and C"). This costs no model call.
//!
//! When news ends a part, what is left goes on as a memory of its own ([`super::shorten`]). Where the words don't tell how it
//! reads without that part, `older.valid_to` stays open and consolidation records a `LinkType::Supersedes(newer -> older)` edge.
//! Recall uses that edge to put `newer` first when both match a question about the changed part.

mod rest;
mod split;

use std::borrow::Cow;
use std::collections::HashSet;

use crate::model::feedback::STOP;
use crate::ports::{MemoryCurator, Verifier};
use crate::read::said_by::SaidBy;
use crate::storage::Memory;

use super::consolidate::{may_replace, SURE};
use super::listen;
pub(super) use rest::Rest;
pub(super) use split::only_adds;
use split::{split_parts, statements, FILLER};

/// Whether `newer` ends one part of `older` and leaves the others. What two different people said is
/// judged whole.
pub(super) fn ends_one_part(newer: &Memory, older: &Memory, said_by: &SaidBy) -> bool {
    may_replace(newer, older) && !said_by.differ(newer, older) && names_one_part(&newer.text, &older.text)
}

/// What news that is against a memory leaves of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Left {
    Nothing,
    /// The memory without what the news names ([`rest`]).
    Rest,
    /// The news ends a part, but the words don't tell how the memory reads without it. So it stays open as it is, and the news
    /// goes before it where both match.
    Whole,
}

/// What is left of `older` without the item that `newer` names, if that can be a memory: a copy would lose a detail and a claim.
fn rest_of(newer: &Memory, older: &Memory) -> Option<Rest> {
    let short = |m: &Memory| m.text.chars().count() <= listen::MAX_QUOTE_CHARS;
    let plain = !older.has_detail && older.triple.is_none();
    (plain && short(newer) && short(older)).then(|| rest(&newer.text, &older.text))?
}

/// What `newer`, which is against `older`, leaves of it, going by the curator where the news names an item ([`over`]). Where that
/// isn't sure or there is none, the words alone decide.
pub(super) fn left(newer: &Memory, older: &Memory, said_by: &SaidBy, curator: Option<&dyn MemoryCurator>) -> Left {
    if !may_replace(newer, older) || said_by.differ(newer, older) {
        return Left::Nothing;
    }
    match curator.and_then(|c| over(c, None, newer, std::iter::once(older)).pop()) {
        Some((_, left, _)) => left,
        None if names_one_part(&newer.text, &older.text) => Left::Whole,
        None => Left::Nothing,
    }
}

/// Those of `lists` that the news ends, as a whole ([`Left::Nothing`]) or but for the rest, and how sure the curator is. It is asked
/// about the item that the news names and about the rest, each by itself, since it seldom finds a whole list over for the sake of
/// one item. `first` leaves out those whose item has nothing to do with the news.
pub(super) fn over<'a>(
    curator: &dyn MemoryCurator,
    first: Option<&dyn Verifier>,
    newer: &Memory,
    lists: impl Iterator<Item = &'a Memory>,
) -> Vec<(&'a Memory, Left, f32)> {
    let mut lists: Vec<(&Memory, Rest)> = lists.filter_map(|n| Some((n, rest_of(newer, n)?))).collect();
    if let Some(v) = first.filter(|_| !lists.is_empty()) {
        let pairs: Vec<(&str, &str)> = lists.iter().map(|(_, rest)| (newer.text.as_str(), rest.named.as_str())).collect();
        let Ok(Some(relations)) = v.relate(&pairs) else {
            return Vec::new();
        };
        let mut relations = relations.iter();
        lists.retain(|_| relations.next().is_some_and(|r| r.related() > 0.5));
    }
    let texts = lists.iter().flat_map(|(_, rest)| [rest.named.as_str(), rest.text.as_str()]);
    let texts: Vec<&str> = texts.collect();
    if texts.is_empty() {
        return Vec::new();
    }
    let Ok(Some(odds)) = curator.outdated(&newer.text, &texts) else {
        return Vec::new();
    };
    let over = lists.iter().zip(odds.as_chunks::<2>().0);
    over.filter_map(|(&(n, _), &[item, rest])| match (item, rest) {
        (_, rest) if rest >= SURE => Some((n, Left::Nothing, rest)),
        (item, _) if item >= SURE => Some((n, Left::Rest, item)),
        _ => None,
    })
    .collect()
}

/// The name a text opens with when it is written as somebody's words: `Marta: I prefer tea`.
fn speaker(text: &str) -> Option<&str> {
    text.split_once(": ")
        .map(|(name, _)| name)
        .filter(|name| !name.contains(char::is_whitespace))
}

/// Whether `news` names one part of `older` and no other. A `Name:` that opens both may say who
/// speaks, so the two are then also compared without it.
fn names_one_part(news: &str, older: &str) -> bool {
    let named = |(news, older)| named_of(news, older, &split_parts(older)).is_some();
    named((news, older)) || after_same_name(news, older).is_some_and(named)
}

/// `older` without the item of its list, or the one of its sentences, that `news` names.
pub(super) fn rest(news: &str, older: &str) -> Option<Rest> {
    let parts = statements(older);
    if let [only] = parts[..] {
        return rest::rest(news, older, only, false);
    }
    let part = named_sentence(news, older).or_else(|| after_same_name(news, older).and_then(|(news, said)| named_sentence(news, said)))?;
    rest::rest(news, older, part, true)
}

fn named_sentence<'a>(news: &str, older: &'a str) -> Option<&'a str> {
    let parts = statements(older);
    let words: Vec<_> = parts.iter().copied().map(Cow::Borrowed).collect();
    named_of(news, older, &words).map(|i| parts[i])
}

/// What follows the `Name:`, of one to three words, that opens both texts. Not where it is the
/// first part's own label: a later part is labelled and the first has no label besides this one.
fn after_same_name<'a>(news: &'a str, older: &'a str) -> Option<(&'a str, &'a str)> {
    let (name, said) = news.split_once(": ")?;
    if !(1..=3).contains(&name.split_whitespace().count()) || name.contains(['.', ';', '!', '?', '\n']) {
        return None;
    }
    let rest = older.strip_prefix(name)?.strip_prefix(": ")?;
    let parts = split_parts(rest);
    let (first, later) = parts.split_first()?;
    let labelled = |part: &Cow<str>| part.contains(": ");
    (labelled(first) || !later.iter().any(labelled)).then_some((said, rest))
}

/// The one part of `older` that has all the words of `news` that only one part has.
fn named_of(news: &str, older: &str, split: &[Cow<str>]) -> Option<usize> {
    let parts: Vec<HashSet<String>> = split.iter().map(|part| names(part)).collect();
    if parts.len() < 2 {
        return None;
    }
    let mut said = names(news);
    // `Yard: open. Gate: shut.` labels its parts: nobody is speaking.
    let spoken = speaker(older).filter(|first| split.iter().all(|part| speaker(part).is_none_or(|name| name == *first)));
    if let Some(own) = spoken {
        // A name that `older` speaks of is none of another speaker.
        if speaker(news).is_some_and(|new| !names(new).is_subset(&names(older))) {
            return None;
        }
        // In front of the whole text, the speaker's name tells no part from another.
        for name in names(own) {
            said.remove(&name);
        }
    }
    let named: HashSet<usize> = said
        .iter()
        .filter_map(|word| {
            let mut holders = parts.iter().enumerate().filter(|(_, part)| part.contains(word));
            match (holders.next(), holders.next()) {
                (Some((only, _)), None) => Some(only),
                _ => None,
            }
        })
        .collect();
    let only = named.len() == 1;
    named.into_iter().next().filter(|_| only)
}

/// The words of `text` that can tell one part from another, lower case and without a final "s". A
/// number and the word it counts ("40,000 euros", "29 December") state a value, not what it is of.
fn names(text: &str) -> HashSet<String> {
    let mut names = HashSet::new();
    let mut after_number = false;
    for token in text.split_whitespace() {
        let number = token.ends_with(|c: char| c.is_ascii_digit()) && !token.contains(char::is_alphabetic);
        if std::mem::replace(&mut after_number, number) {
            continue;
        }
        for word in token.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '.')) {
            let word = word.trim_matches(['-', '.']).to_lowercase();
            if word.chars().count() < 2 || !word.contains(char::is_alphabetic) {
                continue;
            }
            if STOP.contains(&word.as_str()) || FILLER.contains(&word.as_str()) {
                continue;
            }
            let singular = word.strip_suffix('s').filter(|w| w.len() > 2 && !w.ends_with('s'));
            names.insert(singular.map_or_else(|| word.clone(), str::to_owned));
        }
    }
    names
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

    #[test]
    fn a_sentence_that_leans_on_another_is_no_part() {
        let text = "I'm a big fan of Lena Ost's novels. Her language is so vivid.";
        assert_eq!(parts(text), vec!["I'm a big fan of Lena Ost's novels."]);
    }

    #[test]
    fn a_label_is_no_speaker_and_a_speaker_names_no_part() {
        let labels = "Depot-1: v2.1.4; Depot-2: v2.1.4; Depot-3: v2.1.3";
        assert!(names_one_part("Depot-2: v2.2.0", labels));
        assert!(names_one_part("Gate: shut", "Yard: open\nGate: open"));
        assert!(names_one_part(
            "Update: remove Ops Manager.",
            "Stakeholders: Finance Lead, Ops Manager, and Legal Counsel."
        ));

        let spoken = "Adaeze: Depot-1 runs v2.1.4. Depot-2 runs v2.1.4.";
        assert!(names_one_part("Adaeze: Depot-2 now runs v2.2.0.", spoken));
        assert!(!names_one_part("Adaeze: I moved to Porto.", spoken));
        assert!(!names_one_part("Kofi: Depot-2 now runs v2.2.0.", spoken));
    }

    #[test]
    fn news_about_one_part_of_a_spoken_or_labelled_memory_keeps_the_others() {
        let duties = "Marta: I run the Tuesday standup. I own the release notes.";
        let belongings = "Marta: I drive a blue Skoda. My flat is on Linden Street.";
        let yards = "North yard: open for trucks; South yard: open for vans";
        let hours = "Depot-1: opens at 7:00; Depot-2: opens at 7:00";
        let rota = "Marta: I cover Mondays. Jonas: I cover Fridays.";
        let builds = "Marta: Depot-1: v2.1.4; Depot-2: v2.1.4";

        for (older, news) in [
            (duties, "Marta: Jonas runs the Tuesday standup now."),
            (duties, "Jonas runs the Tuesday standup now."),
            (duties, "Marta no longer owns the release notes."),
            (belongings, "Marta: I sold the Skoda."),
            (yards, "The south yard is closed."),
            (hours, "Depot-2: opens at 8:30"),
            (rota, "Marta: I cover Tuesdays now."),
            (rota, "Priya: Jonas swapped to Thursdays."),
            (builds, "Depot-2 is on v2.2.0."),
            (builds, "Marta: Depot-1 is on v2.2.0."),
        ] {
            assert!(names_one_part(news, older), "{news}");
        }
    }

    #[test]
    fn a_name_that_opens_both_is_the_speaker() {
        let builds = "Marta: Depot-1: v2.1.4; Depot-2: v2.1.4";
        let duties = "Marta Falk: I run the standup. I own the release notes.";
        let team = "Ana de Souza: I run the standup. I own the release notes.";

        assert!(names_one_part("Marta: Depot-2 is on v2.2.0.", builds));
        assert!(names_one_part("Marta Falk: I handed the release notes to Ben.", duties));
        assert!(names_one_part("Ana de Souza: I handed the release notes to Ben.", team));
        // The same words as a label still name their part.
        assert!(names_one_part("Yard: closed", "Yard: open. Gate: open."));
        assert!(names_one_part("North yard: closed", "North yard: open; South yard: open"));
    }

    /// Known limits, judged whole: another speaker, or news of one speaker about another's part.
    #[test]
    fn news_across_speakers_is_judged_whole() {
        for (older, news) in [
            (
                "Marta: Depot-1 runs v2.1.4. Jonas: Depot-2 runs v2.1.4.",
                "Marta: Depot-2 now runs v2.2.0.",
            ),
            (
                "Marta: I cover Mondays. Jonas: I cover Fridays.",
                "Marta: Jonas covers Mondays now.",
            ),
            (
                "Depot-1: run by Marta; Depot-2: run by Jonas",
                "Marta: Jonas left, Priya runs Depot-2.",
            ),
        ] {
            assert!(!names_one_part(news, older), "{news}");
        }
    }

    #[test]
    fn news_that_replaces_every_part_is_judged_whole() {
        for (older, news) in [
            (
                "Depot-1: opens at 7:00; Depot-2: opens at 7:00",
                "Depot-1: opens at 8:00; Depot-2: opens at 8:30",
            ),
            (
                "North yard: open for trucks; South yard: open for vans",
                "North yard: closed; South yard: closed",
            ),
            (
                "Marta: I cover Mondays. Jonas: I cover Fridays.",
                "Marta: I cover Tuesdays. Jonas: I cover Thursdays.",
            ),
            ("Yard: open today. Gate: open today.", "Yard: closed today. Gate: closed today."),
            // A sentence before the colon is no name.
            ("Yard shut. Gate: open. Door open.", "Yard shut. Gate: closed, door closed."),
        ] {
            assert!(!names_one_part(news, older), "{news}");
        }
    }

    #[test]
    fn news_ends_a_part_only_if_it_names_that_part_alone() {
        let novels = "I'm a big fan of Lena Ost's novels. Her language is so vivid.";
        let batik = "I find the colours and shapes of batik calming";
        let budget = "The budget is 40,000 euros, covering travel, printing and rent";
        let minutes = "Send the minutes to Nora and Ben";
        let depots = "As of 29 December the depots no longer run v1.8. Depot-1 runs v2.3. \
                      Depot-2, Depot-3 and Depot-4 run their own build from 26 December. Depot-2 is next to get v2.5.";

        assert!(!names_one_part("I don't like Lena Ost's novels any more", novels));
        assert!(!names_one_part("Batik doesn't calm me any more", batik));
        assert!(!names_one_part("The budget is now 45,000 euros", budget));
        assert!(!names_one_part("Remove Nora and Ben from the minutes", minutes));

        assert!(names_one_part("Remove Ben from the minutes", minutes));
        assert!(names_one_part("Depot-2 runs v2.5", depots));
        assert!(names_one_part("Depot-2 runs v2.5 since 29 December, about 15:37 UTC.", depots));
    }
}
