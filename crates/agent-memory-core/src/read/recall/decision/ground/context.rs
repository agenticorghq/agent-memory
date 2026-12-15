//! Some questions ask for a person's account of a topic, or a location
//! described relative to an owner. The topic may be a noun phrase within
//! a longer assertion. Bind the speaker and the object before using it.

use super::{article, content, helper, links, negative, place, same_name, Word};

fn mentions(words: &[Word], name: &[Word]) -> bool {
    !name.is_empty() && words.windows(name.len()).any(|w| same_name(name, w))
}

fn topical(w: &Word) -> bool {
    content(w) && !links(w) && !matches!(w.raw.as_str(), "doing" | "going" | "getting" | "having")
}

/// Direct speech can be attributed by an eligible message's author. For
/// reported information, require the source in the assertion itself.
pub(super) fn account(query: &[Word], words: &[Word], author: Option<&[Word]>, names: &[Vec<Word>]) -> Option<bool> {
    let [what, aux, rest @ ..] = query else { return None };
    if what.raw != "what" || !helper(aux) {
        return None;
    }
    let at = rest.iter().position(|w| w.raw == "about")?;
    let (verb, speaker) = rest[..at].split_last()?;
    if speaker.is_empty() || !matches!(verb.raw.as_str(), "say" | "share" | "report" | "mention" | "write" | "tell") {
        return None;
    }
    let topic = &rest[at + 1..];
    let actor = &speaker[usize::from(article(&speaker[0]))..];
    if actor.is_empty() {
        return Some(false);
    }
    let known = names.iter().any(|name| same_name(actor, name));
    let attributed = |who: &[Word]| {
        let subject = &who[usize::from(who.first().is_some_and(article))..];
        let begins = |name: &[Word]| !name.is_empty() && subject.get(..name.len()).is_some_and(|tokens| same_name(name, tokens));
        begins(actor) || known && names.iter().any(|n| begins(n))
    };
    if !author.map_or_else(|| attributed(words), attributed) {
        return Some(false);
    }
    let keys: Vec<_> = topic.iter().filter(|w| topical(w)).collect();
    Some(
        !keys.is_empty()
            && keys.iter().all(|w| words.iter().any(|v| v.stem == w.stem))
            && words
                .iter()
                .any(|w| topical(w) && !keys.iter().any(|k| k.stem == w.stem) && !actor.iter().any(|a| a.stem == w.stem)),
    )
}

fn location_verb(w: &Word) -> bool {
    matches!(
        w.stem.as_str(),
        "store" | "keep" | "put" | "place" | "hang" | "sit" | "stand" | "slide" | "leav" | "return" | "stash" | "hold"
    ) || matches!(w.raw.as_str(), "kept" | "left" | "held" | "hung" | "stood" | "slid")
}

fn direction(w: &Word) -> bool {
    matches!(
        w.raw.as_str(),
        "in" | "inside" | "under" | "underneath" | "at" | "above" | "below" | "behind" | "into" | "to" | "on" | "onto" | "beside"
    )
}

/// An owner-bound storage question may be phrased as a search for
/// an object. Require the destination after the same owner's placement
/// verb and keep material modifiers of simple objects mandatory.
pub(super) fn placement(query: &[Word], words: &[Word], names: &[Vec<Word>]) -> bool {
    if !query.first().is_some_and(|w| w.raw == "where")
        || names.is_empty()
        || !query
            .iter()
            .any(|w| location_verb(w) || matches!(w.raw.as_str(), "find" | "look" | "locate" | "collect" | "grab"))
        || words.iter().any(|w| negative(w) || super::modal(w) || super::conditional(w))
    {
        return false;
    }
    let Some(verb) = words.iter().position(location_verb) else {
        return false;
    };
    let Some(name) = names
        .iter()
        .find(|name| !name.is_empty() && name.len() <= verb && same_name(name, &words[verb - name.len()..verb]) && mentions(query, name))
    else {
        return false;
    };
    let tail = &words[verb + 1..];
    let Some(dest) = tail.iter().position(direction) else {
        return false;
    };
    let (object, location) = tail.split_at(dest);
    if object.is_empty() || !place(&location[1..]) || object.iter().any(|w| super::conjunction(w)) {
        return false;
    }
    let required = |w: &&Word| {
        topical(w)
            && !name.iter().any(|n| n.raw == w.raw)
            && !location_verb(w)
            && !matches!(w.raw.as_str(), "find" | "look" | "locate" | "grab" | "collect" | "away")
    };
    let keys: Vec<_> = query.iter().filter(required).collect();
    let matches = |key: &&Word| object.iter().any(|w| w.stem == key.stem);
    if keys.is_empty() || !object.last().is_some_and(|last| keys.iter().any(|w| w.stem == last.stem)) {
        return false;
    }
    if keys.iter().all(matches) {
        return true;
    }
    // A purpose or owner-relative clause may describe the same item
    // without appearing in the placement predicate's direct object.
    let bound = query.windows(name.len()).position(|q| same_name(q, name)).unwrap_or_default();
    let purpose = query
        .iter()
        .enumerate()
        .find(|(i, w)| w.raw == "for" && query.get(i.saturating_sub(1)).is_some_and(|a| a.raw != "look"))
        .map(|(i, _)| i);
    let end = if bound > 2 && query[..bound].iter().any(|w| w.raw == "the") {
        Some(bound)
    } else {
        purpose
    };
    let Some(end) = end else { return false };
    let direct: Vec<_> = query[..end].iter().filter(required).collect();
    !direct.is_empty() && direct.iter().all(matches)
}

pub(super) fn time_word(word: &str) -> bool {
    use crate::read::recall::temporal::{month_of, weekday_of};
    weekday_of(word).is_some()
        || month_of(word).is_some()
        || matches!(
            word,
            "yesterday"
                | "today"
                | "tomorrow"
                | "noon"
                | "midnight"
                | "morning"
                | "afternoon"
                | "evening"
                | "night"
                | "time"
                | "hour"
                | "week"
                | "month"
                | "year"
        )
}

/// The reader may show a grounded time phrase as direct evidence. It
/// still takes two independently dated events to certify a day count.
pub(super) fn temporal(link: &Word, phrase: &[Word]) -> bool {
    if !matches!(
        link.raw.as_str(),
        "at" | "on" | "in" | "during" | "since" | "before" | "after" | "from"
    ) {
        return false;
    }
    phrase.iter().any(|w| time_word(&w.raw) && w.raw != "time")
        || matches!(phrase, [year] if year.raw.len() == 4 && year.raw.parse::<u16>().is_ok())
        || matches!(phrase, [h, m, ..] if link.raw=="at" && h.raw.parse::<u8>().is_ok_and(|n| n<24) && m.raw.len() == 2 && m.raw.parse::<u8>().is_ok_and(|n| n<60))
}

/// A period may qualify an observation through a fronted adjunct.
/// "At the evening meeting" can witness "in the evening". An event
/// described as occurring *after* that meeting cannot.
pub(super) fn named_time(link: &Word, phrase: &[Word], front: &[Word]) -> bool {
    let Some((prep, rest)) = front.split_first() else { return false };
    if !matches!(link.raw.as_str(), "in" | "at" | "on") || !matches!(prep.raw.as_str(), "in" | "at" | "on" | "during") {
        return false;
    }
    let mut keys = phrase.iter().filter(|w| !article(w));
    let Some(key) = keys.next() else { return false };
    time_word(&key.raw) && keys.next().is_none() && rest.iter().find(|w| !article(w)).is_some_and(|w| w.raw == key.raw)
}

/// A named venue can be the direct object of a reservation. Bind *all*
/// requested details to the purpose of that same action, independently
/// of the choice of venue. A bare name in a different clause cannot win.
pub(super) fn venue(verb: &Word, request: &super::Arguments<'_>, observed: &[Word], front: &[Word]) -> bool {
    if !matches!(verb.stem.as_str(), "book" | "reserv" | "rent" | "hir" | "leas")
        || !request.qualifiers.is_empty()
        || !super::value(request.head)
    {
        return false;
    }
    let args = super::Arguments::parse(observed);
    if !super::value(args.head) || !args.head.iter().any(|w| w.capitalized) || args.head.iter().any(|w| !w.capitalized && !article(w)) {
        return false;
    }
    let purpose = |link: &Word| matches!(link.raw.as_str(), "for" | "during");
    let prefix = front
        .split_first()
        .filter(|(link, _)| purpose(link))
        .map_or(&[][..], |(_, rest)| rest);
    let additional = args.qualifiers.iter().filter(|(link, _)| purpose(link));
    let context: Vec<_> = prefix.iter().chain(additional.flat_map(|(_, text)| text.iter())).collect();
    request
        .head
        .iter()
        .filter(|w| !article(w))
        .all(|w| context.iter().any(|k| k.stem == w.stem))
}
