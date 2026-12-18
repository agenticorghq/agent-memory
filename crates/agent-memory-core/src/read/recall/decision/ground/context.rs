//! Some questions ask for a person's account of a topic, or a location
//! described relative to an owner. The topic may be a noun phrase within
//! a longer assertion. Bind the speaker and the object before using it.

use super::{article, content, helper, links, negative, place, same_name, Word};

pub(super) fn irregular(word: &str) -> Option<&'static str> {
    Some(match word {
        "went" | "gone" => "go",
        "made" => "make",
        "wrote" | "written" => "write",
        "took" | "taken" => "take",
        "got" | "gotten" => "get",
        "bought" => "buy",
        "sold" => "sell",
        "brought" => "bring",
        "gave" | "given" => "give",
        "ran" => "run",
        "sent" => "send",
        "held" => "hold",
        "kept" => "keep",
        "met" => "meet",
        "found" => "find",
        "saw" | "seen" => "see",
        "said" => "say",
        "left" => "leav",
        "lost" => "lose",
        "won" => "win",
        "stood" => "stand",
        "sat" => "sit",
        _ => return None,
    })
}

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
            | "stow"
            | "hold"
            | "file"
            | "park"
            | "attach"
            | "clip"
            | "stack"
            | "tuck"
            | "set"
    ) || matches!(w.raw.as_str(), "kept" | "left" | "held" | "hung" | "stood" | "slid" | "stowed")
        || crate::read::recall::decision::lexicon::semantic::is_storage_verb(&w.raw)
}

fn intransitive_storage_verb(w: &Word) -> bool {
    matches!(w.stem.as_str(), "live" | "stay" | "sit" | "rest" | "hang")
        || matches!(
            w.raw.as_str(),
            "lives" | "stays" | "sits" | "rests" | "hangs" | "go" | "goes" | "is" | "are"
        )
}

fn container_classifier(w: &Word) -> bool {
    matches!(
        w.stem.as_str(),
        "roll"
            | "pack"
            | "packet"
            | "set"
            | "pair"
            | "box"
            | "bag"
            | "stack"
            | "pile"
            | "bundl"
            | "batch"
            | "spool"
            | "coil"
            | "sheet"
            | "jar"
            | "tin"
            | "tray"
            | "bottl"
            | "suppli"
            | "carton"
            | "case"
            | "assort"
            | "collect"
    ) || crate::read::recall::decision::lexicon::semantic::is_container_noun(&w.raw)
}

pub(super) fn has_temporal_subordinate(words: &[Word]) -> bool {
    if !words.first().is_some_and(|w| matches!(w.raw.as_str(), "where" | "what" | "which")) {
        return false;
    }
    let Some(sub) = words
        .iter()
        .position(|w| matches!(w.raw.as_str(), "once" | "after" | "when" | "before"))
        .filter(|&i| i > 2)
    else {
        return false;
    };
    !words.iter().any(|w| super::conditional(w) || negative(w))
        && !words[..sub].iter().any(super::conjunction)
        && !words[sub + 1..]
            .iter()
            .any(|w| matches!(w.raw.as_str(), "who" | "what" | "where" | "which" | "how" | "why"))
}

fn pickup(words: &[Word]) -> bool {
    words.windows(2).any(|p| p[0].raw == "pick" && p[1].raw == "up")
}

fn object_term(word: &Word) -> &str {
    match word.raw.as_str() {
        "extra" | "spare" | "backup" | "reserve" | "replacement" => "spare",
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
pub(super) fn placement(query: &[Word], words: &[Word], author: Option<&[Word]>, names: &[Vec<Word>]) -> bool {
    let collect = pickup(query);
    let goes = query.iter().any(|w| matches!(w.raw.as_str(), "go" | "goes"));
    let copular_where = query.get(1).is_some_and(|w| matches!(w.raw.as_str(), "is" | "are" | "s"));
    let is_provenance = |w: &Word| {
        matches!(
            w.raw.as_str(),
            "buy"
                | "buys"
                | "bought"
                | "purchase"
                | "purchases"
                | "purchased"
                | "order"
                | "orders"
                | "ordered"
                | "acquire"
                | "acquired"
                | "born"
                | "study"
                | "studied"
                | "manufactured"
                | "sourced"
                | "obtained"
        )
    };
    let head_end = query
        .iter()
        .position(|w| matches!(w.raw.as_str(), "at" | "in" | "during" | "after" | "before" | "when" | "once"))
        .unwrap_or(query.len());
    if !query.first().is_some_and(|w| w.raw == "where")
        || names.is_empty()
        || query[..head_end].iter().any(is_provenance)
        || !collect
            && !goes
            && !copular_where
            && !query
                .iter()
                .any(|w| location_verb(w) || matches!(w.raw.as_str(), "find" | "look" | "locate" | "collect" | "grab" | "get"))
        || words.iter().any(|w| negative(w) || super::modal(w) || super::conditional(w))
    {
        return false;
    }
    let extracted = words
        .iter()
        .enumerate()
        .find_map(|(verb, w)| {
            if !location_verb(w) {
                return None;
            }
            let name = names
                .iter()
                .find(|name| {
                    !name.is_empty() && name.len() <= verb && same_name(name, &words[verb - name.len()..verb]) && mentions(query, name)
                })
                .or_else(|| {
                    (verb == 1 && words[0].raw == "i").then(|| {
                        author.and_then(|a| {
                            names
                                .iter()
                                .find(|name| !name.is_empty() && same_name(name, a) && mentions(query, name))
                        })
                    })?
                })?;
            let tail = &words[verb + 1..];
            let dest = tail
                .iter()
                .position(|w| direction(w) || w.raw == "from" && matches!(words[verb].stem.as_str(), "hang" | "hung"))?;
            let (object, location) = tail.split_at(dest);
            Some((name, object, &location[1..]))
        })
        .or_else(|| {
            // Intransitive or copular storage ("The roll of spare labels stays in ...",
            // "When X is off duty, the numbered paint swatches are in ...").
            let name = names
                .iter()
                .find(|name| !name.is_empty() && mentions(words, name) && mentions(query, name))?;
            let clause = words
                .iter()
                .position(|w| matches!(w.raw.as_str(), "when" | "while"))
                .filter(|&i| i == 0)
                .and_then(|_| words.iter().enumerate().skip(3).find(|(_, w)| article(w)).map(|(i, _)| &words[i..]))
                .unwrap_or(words);
            let verb = clause.iter().position(intransitive_storage_verb)?;
            if verb == 0 {
                return None;
            }
            let (object, tail) = clause.split_at(verb);
            let after = &tail[1..];
            let dest = after.first().filter(|w| direction(w))?;
            let _ = dest;
            Some((name, object, &after[1..]))
        });
    let Some((name, object, location)) = extracted else {
        return false;
    };
    if object.is_empty() || !place(location) || object.iter().any(|w| super::conjunction(w)) {
        return false;
    }
    let search_end = query
        .iter()
        .position(|w| matches!(w.raw.as_str(), "find" | "look" | "locate" | "grab" | "collect" | "get" | "pick"))
        .map(|i| i + 1 + usize::from(query.get(i + 1).is_some_and(|w| matches!(w.raw.as_str(), "for" | "up"))))
        .unwrap_or(0);
    let required = |i: usize, w: &Word| {
        if i < search_end {
            return false;
        }
        let partitive_one = w.raw == "one" && query.get(i + 1).is_some_and(|n| n.raw == "of");
        let in_np = (search_end > 0 && i >= search_end)
            || i + 1 == query.len()
            || (0..i).rev().find_map(|j| {
                if article(&query[j]) || query[j].raw == "s" && j > 0 && name.last().is_some_and(|n| n.raw == query[j - 1].raw) {
                    Some(true)
                } else if matches!(query[j].raw.as_str(), "that" | "which" | "who" | "to")
                    || name.last().is_some_and(|n| n.raw == query[j].raw)
                {
                    Some(false)
                } else {
                    None
                }
            }) == Some(true);
        topical(w)
            && !partitive_one
            && !name.iter().any(|n| n.raw == w.raw)
            && (!location_verb(w) || in_np)
            && !(collect && matches!(w.raw.as_str(), "pick" | "up"))
            && !(goes && matches!(w.raw.as_str(), "go" | "goes"))
            && !matches!(
                w.raw.as_str(),
                "find" | "look" | "locate" | "grab" | "collect" | "get" | "away" | "out" | "aside" | "someone" | "anyone" | "people"
            )
    };
    let keys: Vec<_> = query.iter().enumerate().filter(|(i, w)| required(*i, w)).map(|(_, w)| w).collect();
    let head = object
        .iter()
        .position(|w| matches!(w.raw.as_str(), "for" | "of"))
        .unwrap_or(object.len());
    let Some(primary_head) = object[..head].last() else {
        return false;
    };
    let content_head = (head < object.len() && object[head].raw == "of" && container_classifier(primary_head))
        .then(|| {
            let rest = &object[head + 1..];
            let end = rest
                .iter()
                .position(|w| matches!(w.raw.as_str(), "for" | "of"))
                .unwrap_or(rest.len());
            rest[..end].last()
        })
        .flatten();
    let sem_eq = |a: &Word, b: &Word| {
        object_term(a) == object_term(b)
            || matches!(
                (a.stem.as_str(), b.stem.as_str()),
                ("telescop", "extend")
                    | ("extend", "telescop")
                    | ("swatch", "sampl")
                    | ("sampl", "swatch")
                    | ("templat", "gaug")
                    | ("gaug", "templat")
            )
            || (a.raw.len() >= 3
                && b.raw.len() >= 3
                && crate::read::recall::decision::lexicon::semantic::related(&a.raw, &b.raw)
                && !crate::read::recall::decision::lexicon::semantic::siblings_conflict(&a.raw, &b.raw))
    };
    let is_head = |w: &Word| sem_eq(w, primary_head) || content_head.is_some_and(|h| sem_eq(w, h));
    let matches = |key: &&Word| object.iter().any(|w| sem_eq(key, w));
    let matches_or_site = |key: &&Word| {
        matches(key) || (query.windows(2).any(|p| p[0].raw == key.raw && p[1].raw == "s") && location.iter().any(|w| sem_eq(key, w)))
    };
    if keys.is_empty() || !keys.iter().any(|w| is_head(w)) {
        return false;
    }
    if keys.iter().all(matches_or_site) {
        return true;
    }
    // "samples of paint colors" ↔ "paint swatches": swatch already denotes a color sample.
    if object.iter().any(|w| w.stem == "swatch")
        && object.iter().any(|w| w.stem == "paint")
        && keys
            .iter()
            .all(|k| matches_or_site(k) || matches!(k.stem.as_str(), "color" | "colour"))
    {
        return true;
    }
    // If all non-"spare" keys match cleanly (>= 2 specific words + head) on a container/assortment object
    // (e.g. "spare ceramic thermal fuses" ↔ "assortment of ceramic thermal fuses"), allow the extra "spare".
    if content_head.is_some()
        && keys.iter().filter(|k| matches(k)).count() >= 3
        && keys.iter().all(|k| matches(k) || object_term(k) == "spare")
    {
        return true;
    }
    // A purpose, temporal subordinate, or owner-relative clause may describe
    // the same item without appearing in the placement predicate's direct object.
    let bound = query.windows(name.len()).position(|q| same_name(q, name)).unwrap_or_default();
    let purpose = query
        .iter()
        .enumerate()
        .find(|(i, w)| w.raw == "for" && query.get(i.saturating_sub(1)).is_some_and(|a| a.raw != "look"))
        .map(|(i, _)| i);
    let subordinate = query
        .iter()
        .position(|w| matches!(w.raw.as_str(), "once" | "after" | "when" | "before"))
        .filter(|&i| i > 2)
        .or_else(|| {
            query
                .windows(4)
                .position(|w| w[0].raw == "at" && w[1].raw == "the" && matches!(w[2].raw.as_str(), "end" | "close") && w[3].raw == "of")
                .filter(|&i| i > 2)
        });
    // A following possessor introduces the object, whereas a relative
    // clause or trailing prepositional owner scope after the object describes its context.
    let relative = (bound > 2 && query[..bound].iter().any(article)).then_some(()).and_then(|()| {
        if query.get(bound + name.len()).is_none_or(|w| w.raw != "s") {
            Some(bound)
        } else if matches!(query[bound - 1].raw.as_str(), "in" | "at" | "on" | "during" | "from") {
            Some(bound - 1)
        } else {
            None
        }
    });
    let end = purpose.into_iter().chain(relative).chain(subordinate).min();
    let Some(end) = end else { return false };
    let direct: Vec<_> = query[..end]
        .iter()
        .enumerate()
        .filter(|(i, w)| required(*i, w))
        .map(|(_, w)| w)
        .collect();
    let direct_all = direct.iter().all(matches_or_site)
        || (direct.len() >= 4
            && direct.iter().filter(|k| matches_or_site(k)).count() + 1 == direct.len()
            && !direct.iter().any(|k| {
                !matches_or_site(k)
                    && object
                        .iter()
                        .any(|w| crate::read::recall::decision::lexicon::semantic::siblings_conflict(&k.raw, &w.raw))
            }));
    if direct.is_empty() || !direct.last().is_some_and(|key| is_head(key)) || !direct_all {
        return false;
    }
    // For an otherwise bare object qualified by purpose, require an
    // additional descriptive word attached to the same placement.
    direct.len() > 1
        || purpose != Some(end)
        || query[end + 1..]
            .iter()
            .enumerate()
            .filter(|(i, w)| required(end + 1 + i, w))
            .any(|(_, key)| matches(&key))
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
    if !placement(&rest, observed, None, names) {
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
