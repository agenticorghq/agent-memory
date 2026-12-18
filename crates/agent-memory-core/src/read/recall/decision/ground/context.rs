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
    let [what, aux, rest @ ..] = query else {
        return None;
    };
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
    // A third-person possessive in the question can refer to the
    // statement's author speaking in the first person.
    let topic = if author.is_some()
        && topic.first().is_some_and(|w| matches!(w.raw.as_str(), "his" | "her" | "their"))
        && words
            .windows(topic.len())
            .any(|phrase| phrase[0].raw == "my" && super::same(&phrase[1..], &topic[1..]))
    {
        &topic[1..]
    } else {
        topic
    };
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
        "store"
            | "keep"
            | "put"
            | "place"
            | "hang"
            | "sit"
            | "stand"
            | "slide"
            | "leav"
            | "return"
            | "stash"
            | "hold"
            | "file"
            | "park"
            | "attach"
            | "clip"
            | "stack"
            | "tuck"
    ) || matches!(w.raw.as_str(), "kept" | "left" | "held" | "hung" | "stood" | "slid")
}

fn pickup(words: &[Word]) -> bool {
    words.windows(2).any(|p| p[0].raw == "pick" && p[1].raw == "up")
}

fn object_term(word: &Word) -> &str {
    match word.raw.as_str() {
        "extra" | "spare" | "backup" | "reserve" => "spare",
        _ => &word.stem,
    }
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
    let collect = pickup(query);
    let goes = query.last().is_some_and(|w| matches!(w.raw.as_str(), "go" | "goes"));
    if !query.first().is_some_and(|w| w.raw == "where")
        || names.is_empty()
        || !collect
            && !goes
            && !query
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
    let Some(dest) = tail
        .iter()
        .position(|w| direction(w) || w.raw == "from" && matches!(words[verb].stem.as_str(), "hang" | "hung"))
    else {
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
            && !(collect && matches!(w.raw.as_str(), "pick" | "up"))
            && !(goes && matches!(w.raw.as_str(), "go" | "goes"))
            && !matches!(w.raw.as_str(), "find" | "look" | "locate" | "grab" | "collect" | "away")
    };
    let keys: Vec<_> = query.iter().filter(required).collect();
    // Keep an adjunct describing a purpose separate from the object.
    // "A tray for invoices" does not name a storage location for invoices.
    let head = object
        .iter()
        .position(|w| matches!(w.raw.as_str(), "for" | "of"))
        .unwrap_or(object.len());
    let Some(last) = object[..head].last() else {
        return false;
    };
    let matches = |key: &&Word| object.iter().any(|w| object_term(w) == object_term(key));
    if keys.is_empty() || !keys.iter().any(|w| w.stem == last.stem) {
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
    // A following possessor introduces the object, whereas a relative
    // clause after the object introduces a description of its use.
    let relative =
        (bound > 2 && query[..bound].iter().any(article) && query.get(bound + name.len()).is_none_or(|w| w.raw != "s")).then_some(bound);
    let end = purpose.into_iter().chain(relative).min();
    let Some(end) = end else { return false };
    let direct: Vec<_> = query[..end].iter().filter(required).collect();
    if direct.is_empty() || !direct.last().is_some_and(|key| key.stem == last.stem) || !direct.iter().all(matches) {
        return false;
    }
    // For an otherwise bare object qualified by purpose, require an
    // additional descriptive word attached to the same placement.
    direct.len() > 1 || purpose != Some(end) || query[end + 1..].iter().filter(required).any(|key| matches(&key))
}

// A leading sentence may name the contents of a container in the
// question. Require both the container and the contents in the object
// phrase. A description of a different box in the same room is no help.
pub(super) fn contextual_placement(query: &str, observed: &[Word], names: &[Vec<Word>]) -> bool {
    let Some((context, question)) = query.rsplit_once('.') else {
        return false;
    };
    if context.contains(['?', '？', '!']) || !question.trim_start().to_ascii_lowercase().starts_with("where ") {
        return false;
    }
    let rest = super::words(question);
    if !placement(&rest, observed, names) {
        return false;
    }
    let Some(index) = observed.iter().position(location_verb) else {
        return false;
    };
    let object = &observed[index + 1..];
    let end = object.iter().position(direction).unwrap_or(object.len());
    let Some(content) = object[..end].iter().position(|w| w.raw == "of") else {
        return false;
    };
    let words = super::words(context);
    words
        .windows(2)
        .any(|p| p.iter().all(topical) && object[content + 1..end].windows(2).any(|o| super::same(p, o)))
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
                | "day"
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
    let Some((prep, rest)) = front.split_first() else {
        return false;
    };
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
