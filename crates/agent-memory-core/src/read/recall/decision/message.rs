//! Supplemental proof for a single, intact episode message. The caller has already
//! checked source visibility, trust and time, and compares competing witnesses.

use super::Snippet;
use crate::read::recall::{episodes::SNIPPET_BYTES, temporal};
use crate::text::fts::{self, FtsToken};

const MAX_QUERY_BYTES: usize = 384;
const MAX_QUERY_WORDS: usize = 48;
type Words<'a> = &'a [FtsToken];

mod gap;

pub(super) fn supports(query: &str, snippet: &Snippet, user_role: bool) -> bool {
    if query.len() > MAX_QUERY_BYTES
        || snippet.hit.text.len() > 4096
        || snippet.text.len() > SNIPPET_BYTES
        || snippet.text.ends_with("..")
        || !snippet.hit.text.split_whitespace().eq(snippet.text.split(' '))
    {
        return false;
    }
    let query = query.trim().trim_end_matches(['?', '？', '.', '。']);
    let text = snippet.text.strip_suffix(['.', '。', '!', '！']).unwrap_or(&snippet.text);
    // Do not put an answer in a question, alternative, quotation, or a second
    // clause. A missing terminal period alone is normal for chat messages.
    if !single_clause(query) || !single_clause(text) {
        return false;
    }
    let request = fts::unicode61(query);
    let statement = fts::unicode61(text);
    if request.len() > MAX_QUERY_WORDS
        || request.iter().chain(&statement).any(|w| blocked(raw(w)))
        || statement.first().is_none_or(|w| auxiliary(raw(w)) || interrogative(raw(w)))
    {
        return false;
    }
    let author = (snippet.hit.author.is_some() && snippet.author_ref.is_some())
        .then_some(snippet.author_name.as_deref())
        .flatten()
        .filter(|name| name.len() <= MAX_QUERY_BYTES)
        .map(fts::unicode61)
        .unwrap_or_default();
    let speaker = Speaker {
        author: &author,
        user: user_role && snippet.hit.author.is_none(),
    };
    action(&request, &statement, text, speaker)
        || gap::supports(&request, &statement, query, text, speaker)
        || !gap::has_relative_boundary(&request, &statement)
            && (account(&request, &statement, text, speaker)
                || instruction(&request, &statement, text, speaker)
                || location(&request, &statement, text, speaker))
}

fn single_clause(text: &str) -> bool {
    !text.starts_with(['\'', '‘', '’', '>', '`'])
        && !text.ends_with(['\'', '‘', '’', '`'])
        && !text.contains(['?', '？', '!', '！', '。', ';', '“', '”', '"', '…', '(', ')', '[', ']', '«', '»'])
        && !text.char_indices().any(|(i, c)| {
            c == '.'
                && !text
                    .as_bytes()
                    .get(i.wrapping_sub(1))
                    .zip(text.as_bytes().get(i + 1))
                    .is_some_and(|(a, b)| a.is_ascii_digit() && b.is_ascii_digit())
        })
}

fn raw(word: &FtsToken) -> &str {
    &word.text
}

fn first(words: Words<'_>) -> &str {
    words.first().map_or("", raw)
}

fn blocked(word: &str) -> bool {
    matches!(
        word,
        "not"
            | "never"
            | "no"
            | "cannot"
            | "t"
            | "nt"
            | "if"
            | "unless"
            | "whether"
            | "assuming"
            | "although"
            | "perhaps"
            | "maybe"
            | "possibly"
            | "probably"
            | "apparently"
            | "allegedly"
            | "supposedly"
            | "reportedly"
            | "unknown"
            | "unclear"
            | "unconfirmed"
            | "unavailable"
            | "unspecified"
            | "undecided"
            | "unverified"
            | "pending"
            | "missing"
            | "redacted"
            | "tbd"
            | "or"
            | "and"
            | "but"
            | "while"
            | "whereas"
            | "yesterday"
            | "today"
            | "tomorrow"
            | "previously"
            | "formerly"
            | "current"
            | "currently"
            | "now"
            | "next"
            | "last"
            | "since"
            | "until"
            | "already"
            | "still"
            | "latest"
            | "earliest"
    )
}

fn article(word: &FtsToken) -> bool {
    matches!(raw(word), "a" | "an" | "the")
}

fn bare(words: Words<'_>) -> Words<'_> {
    &words[words.iter().take_while(|w| article(w)).count()..]
}

fn tokens_match(a: Words<'_>, b: Words<'_>) -> bool {
    a.iter().map(raw).eq(b.iter().map(raw))
}

fn copula(w: &str) -> bool {
    matches!(w, "am" | "is" | "are" | "was" | "were" | "be" | "been" | "being")
}

fn modal(w: &str) -> bool {
    matches!(
        w,
        "will" | "would" | "can" | "could" | "should" | "must" | "may" | "might" | "shall"
    )
}

fn auxiliary(w: &str) -> bool {
    copula(w) || modal(w) || matches!(w, "do" | "does" | "did" | "have" | "has" | "had")
}

fn interrogative(w: &str) -> bool {
    matches!(w, "what" | "which" | "who" | "whose" | "whom" | "where" | "how" | "when" | "why")
}

fn link(w: &str) -> bool {
    matches!(
        w,
        "of" | "for"
            | "from"
            | "to"
            | "about"
            | "in"
            | "at"
            | "on"
            | "into"
            | "onto"
            | "inside"
            | "outside"
            | "near"
            | "under"
            | "over"
            | "above"
            | "below"
            | "behind"
            | "beside"
            | "between"
            | "with"
            | "without"
            | "by"
            | "via"
            | "using"
            | "during"
            | "before"
            | "after"
            | "because"
            | "as"
    )
}

fn unresolved(w: &str) -> bool {
    matches!(
        w,
        "it" | "its"
            | "this"
            | "that"
            | "these"
            | "those"
            | "he"
            | "his"
            | "him"
            | "she"
            | "her"
            | "they"
            | "them"
            | "their"
            | "you"
            | "your"
            | "we"
            | "our"
            | "us"
            | "here"
            | "there"
            | "something"
            | "anything"
            | "somewhere"
            | "someone"
            | "somebody"
            | "somehow"
            | "else"
            | "appropriate"
            | "n"
            | "na"
            | "none"
            | "same"
    )
}

fn value(words: Words<'_>) -> bool {
    let words = bare(words);
    !words.is_empty()
        && !words
            .iter()
            .any(|w| unresolved(raw(w)) || auxiliary(raw(w)) || interrogative(raw(w)))
        && words.last().is_some_and(|w| !link(raw(w)) && !article(w))
        && !link(first(words))
}

fn first_link(words: Words<'_>) -> usize {
    words.iter().position(|w| link(raw(w))).unwrap_or(words.len())
}

#[derive(Clone, Copy)]
struct Speaker<'a> {
    author: Words<'a>,
    user: bool,
}

impl Speaker<'_> {
    fn matches(self, asked: Words<'_>, seen: Words<'_>) -> bool {
        let asked = bare(asked);
        let seen = bare(seen);
        if matches!(first(asked), "i" | "me" | "my") {
            return self.user && asked.len() == 1 && tokens_match(asked, seen);
        }
        !asked.is_empty()
            && !asked.iter().any(|w| unresolved(raw(w)) || link(raw(w)))
            && (tokens_match(asked, seen) || seen.len() == 1 && first(seen) == "i" && tokens_match(asked, self.author))
    }

    fn authored(self, asked: Words<'_>) -> bool {
        let asked = bare(asked);
        matches!(asked, [w] if matches!(raw(w), "i" | "me")) && self.user || !self.author.is_empty() && tokens_match(asked, self.author)
    }
}

fn phrase(asked: Words<'_>, seen: Words<'_>, speaker: Speaker<'_>, authored: bool) -> bool {
    let asked = bare(asked);
    let seen = bare(seen);
    if asked.is_empty() || seen.is_empty() {
        return false;
    }
    let possessive = first(asked);
    if possessive == "my" {
        return speaker.user && tokens_match(asked, seen);
    }
    if authored && matches!(possessive, "his" | "her" | "their") && first(seen) == "my" {
        return noun(&asked[1..], &seen[1..]);
    }
    !asked.iter().chain(seen).any(|w| unresolved(raw(w)) || raw(w) == "my") && noun(asked, seen)
}

// Compare heads as well as modifiers, in order. A requested noun cannot be
// supplied by a modifier of another object or by a different argument.
fn noun(asked: Words<'_>, seen: Words<'_>) -> bool {
    !asked.is_empty() && asked.len() == seen.len() && asked.iter().zip(seen).all(|(a, b)| fts::stem(raw(a)) == fts::stem(raw(b)))
}

fn report(word: &str) -> bool {
    matches!(
        fts::stem(word).as_str(),
        "sai"
            | "said"
            | "tell"
            | "told"
            | "write"
            | "wrote"
            | "report"
            | "mention"
            | "note"
            | "explain"
            | "state"
            | "record"
            | "document"
            | "log"
    )
}

fn pending(word: &str) -> bool {
    matches!(
        fts::stem(word).as_str(),
        "ask"
            | "wonder"
            | "think"
            | "guess"
            | "assum"
            | "hop"
            | "expect"
            | "want"
            | "need"
            | "look"
            | "seem"
            | "appear"
            | "plan"
            | "intend"
            | "suggest"
            | "propos"
            | "discuss"
            | "consider"
            | "decid"
            | "schedul"
            | "predict"
            | "tri"
            | "fail"
            | "declin"
            | "refus"
            | "avoid"
            | "prevent"
    )
}

fn definite_action(word: &str) -> bool {
    !word.is_empty()
        && !matches!(
            word,
            "i" | "my" | "a" | "an" | "the" | "s" | "m" | "re" | "d" | "ll" | "ve" | "please"
        )
        && !auxiliary(word)
        && !link(word)
        && !unresolved(word)
        && !interrogative(word)
        && !pending(word)
        && !report(word)
}

fn irregular(w: &str) -> Option<&'static str> {
    Some(match w {
        "went" | "gone" | "goes" => "go",
        "wrote" | "written" => "write",
        "said" => "say",
        "sent" => "send",
        "took" | "taken" => "take",
        "made" => "make",
        "gave" | "given" => "give",
        "bought" => "buy",
        "brought" => "bring",
        "left" => "leave",
        "kept" => "keep",
        "put" => "put",
        "set" => "set",
        _ => return None,
    })
}

fn past(w: &str) -> bool {
    w.ends_with("ed") || irregular(w).is_some() && w != "goes"
}

fn predicate(w: &str) -> String {
    fts::stem(irregular(w).unwrap_or(w))
}

// A narrow way to align an action when the object and the destination
// independently agree. Direction and placement remain mandatory.
fn location_action(asked: &str, observed: &str) -> bool {
    let (a, b) = (predicate(asked), predicate(observed));
    let related = |w: &str| match w {
        "put" | "place" | "leav" | "set" => Some(0),
        "practic" | "practis" | "rehears" => Some(1),
        _ => None,
    };
    a == b || related(&a).is_some_and(|group| related(&b) == Some(group))
}

fn between<'a>(text: &'a str, a: &FtsToken, b: &FtsToken) -> &'a str {
    &text[a.end..b.start]
}

fn simple_text(text: &str, words: Words<'_>) -> bool {
    words.windows(2).all(|p| {
        let gap = between(text, &p[0], &p[1]);
        matches!(raw(&p[1]), "s") && matches!(gap, "'" | "’")
            || gap
                .chars()
                .all(|c| c.is_whitespace() || matches!(c, '-' | '_' | '/' | '.' | '°' | '$' | '€' | '£'))
    })
}

fn report_payload<'a>(source: Words<'a>, text: &str) -> Option<Words<'a>> {
    let at = source.iter().position(|w| report(raw(w)))?;
    let (verb, tail) = source[at..].split_first()?;
    let next = tail.first()?;
    if raw(next) == "that" && between(text, verb, next).trim().is_empty() {
        Some(&tail[1..])
    } else if between(text, verb, next).trim() == ":" {
        Some(tail)
    } else {
        None
    }
}

fn account(query: Words<'_>, source: Words<'_>, text: &str, speaker: Speaker<'_>) -> bool {
    let [ask, aux, asked @ ..] = query else { return false };
    if raw(ask) != "what" || !matches!(raw(aux), "do" | "does" | "did") {
        return false;
    }
    let Some(about) = asked.iter().position(|w| raw(w) == "about") else {
        return false;
    };
    let Some((verb, actor)) = asked[..about].split_last() else {
        return false;
    };
    if !report(raw(verb)) || actor.is_empty() {
        return false;
    }
    let topic = &asked[about + 1..];
    if speaker.authored(actor) && topic_assertion(topic, source, text, speaker, true) {
        return true;
    }
    let Some(at) = source.iter().position(|w| report(raw(w))) else {
        return false;
    };
    speaker.matches(actor, &source[..at])
        && tense(raw(aux), raw(&source[at]))
        && report_payload(source, text).is_some_and(|payload| topic_assertion(topic, payload, text, speaker, false))
}

fn topic_assertion(topic: Words<'_>, payload: Words<'_>, text: &str, speaker: Speaker<'_>, authored: bool) -> bool {
    if payload.iter().any(|w| interrogative(raw(w)) || pending(raw(w)) || report(raw(w))) || !simple_text(text, payload) {
        return false;
    }
    // An attributed topic may be itself the subject of a predication.
    if let Some(i) = payload.iter().position(|w| copula(raw(w))) {
        return phrase(topic, &payload[..i], speaker, authored) && predicate_value(&payload[i + 1..]);
    }
    // An imperative or a first-person/named report can supply a direct
    // action on the topic. Require the complete object and a concrete detail.
    for i in 0..payload.len().min(2) {
        let verb = raw(&payload[i]);
        if !definite_action(verb) || i == 0 && !authored || i == 1 && !(first(payload) == "i" && (authored || speaker.user)) {
            continue;
        }
        let tail = &payload[i + 1..];
        let end = first_link(tail);
        if phrase(topic, &tail[..end], speaker, authored) && qualifier(&tail[end..]).is_some_and(|(_, detail)| value(detail)) {
            return true;
        }
    }
    false
}

fn predicate_value(words: Words<'_>) -> bool {
    value(words) || qualifier(words).is_some_and(|(_, tail)| value(tail))
}

fn qualifier(words: Words<'_>) -> Option<(&str, Words<'_>)> {
    let (prep, tail) = words.split_first()?;
    (link(raw(prep)) && !tail.is_empty()).then_some((raw(prep), tail))
}

fn tense(aux: &str, observed: &str) -> bool {
    match aux {
        "did" => past(observed),
        "do" | "does" => !past(observed) || matches!(observed, "put" | "set"),
        _ => false,
    }
}

fn plan(word: &str) -> bool {
    matches!(fts::stem(word).as_str(), "plan" | "intend")
}

fn instruction(query: Words<'_>, source: Words<'_>, text: &str, speaker: Speaker<'_>) -> bool {
    let [ask, aux, actor, directive, addressee, to, verb, object @ ..] = query else {
        return false;
    };
    if raw(ask) != "where"
        || raw(aux) != "did"
        || raw(actor) != "i"
        || !speaker.user
        || !matches!(raw(directive), "ask" | "tell" | "instruct")
        || raw(addressee) != "you"
        || raw(to) != "to"
        || !definite_action(raw(verb))
        || !simple_text(text, source)
    {
        return false;
    }
    let source = if first(source) == "please" { &source[1..] } else { return false };
    let Some((observed, tail)) = source.split_first() else {
        return false;
    };
    let (item, destination) = tail.split_at(first_link(tail));
    definite_action(raw(observed))
        && (!past(raw(observed)) || matches!(raw(observed), "put" | "set"))
        && location_action(raw(verb), raw(observed))
        && phrase(object, item, speaker, false)
        && fills("where", destination, text)
}

fn location(query: Words<'_>, source: Words<'_>, text: &str, speaker: Speaker<'_>) -> bool {
    let [ask, aux, subject @ ..] = query else { return false };
    if raw(ask) != "where" || !matches!(raw(aux), "is" | "are" | "was" | "were") || !simple_text(text, source) {
        return false;
    }
    source.iter().enumerate().any(|(i, verb)| {
        (raw(verb) == raw(aux)
            || matches!(
                (raw(aux), raw(verb)),
                (
                    "is" | "are",
                    "sit" | "sits" | "stand" | "stands" | "lie" | "lies" | "remain" | "remains"
                ) | ("was" | "were", "sat" | "stood" | "lay" | "remained")
            ))
            && phrase(subject, &source[..i], speaker, false)
            && fills("where", &source[i + 1..], text)
    })
}

fn weekday_phrase(words: Words<'_>) -> bool {
    matches!(words, [prep, day] if raw(prep) == "on" && weekday(raw(day)).is_some())
}

fn weekday(word: &str) -> Option<i64> {
    temporal::weekday_of(word).or_else(|| word.strip_suffix('s').and_then(temporal::weekday_of))
}

fn compare_weekday(asked: Words<'_>, seen: Words<'_>) -> bool {
    weekday_phrase(asked) && weekday_phrase(seen) && weekday(raw(&asked[1])) == weekday(raw(&seen[1]))
}

fn action(query: Words<'_>, source: Words<'_>, text: &str, speaker: Speaker<'_>) -> bool {
    let (front, source) = if source.len() > 2 && weekday_phrase(&source[..2]) {
        if !matches!(between(text, &source[1], &source[2]).trim(), "" | ",") {
            return false;
        }
        source.split_at(2)
    } else {
        (&[][..], source)
    };
    if !simple_text(text, source) {
        return false;
    }
    let [ask, aux, request @ ..] = query else { return false };
    if raw(ask) == "who" && !auxiliary(raw(aux)) {
        return !gap::has_relative_boundary(request, source) && front.is_empty() && who(raw(aux), request, source, text, speaker);
    }
    if !matches!(raw(ask), "what" | "where" | "how" | "why" | "when") || !auxiliary(raw(aux)) {
        return false;
    }
    let end = first_link(request);
    for i in 1..end {
        let (actor, asked) = (&request[..i], &request[i..]);
        for at in 1..source.len() {
            if !speaker.matches(actor, &source[..at]) {
                continue;
            }
            let Some((asked, seen)) = action_form(raw(aux), asked, &source[at..]) else {
                continue;
            };
            let (Some((verb, required)), Some((observed, tail))) = (asked.split_first(), seen.split_first()) else {
                continue;
            };
            if !definite_action(raw(observed)) || tail.iter().any(|w| modal(raw(w)) || pending(raw(w)) || report(raw(w))) {
                continue;
            }
            let routine = tail.iter().enumerate().find(|(i, _)| weekday_phrase(&tail[*i..])).map(|(i, _)| i);
            let (tail, back) = tail.split_at(routine.unwrap_or(tail.len()));
            if !front.is_empty() && !back.is_empty() {
                continue;
            }
            let day = if front.is_empty() { back } else { front };
            let requested_day = required
                .iter()
                .enumerate()
                .find(|(i, _)| weekday_phrase(&required[*i..]))
                .map(|(i, _)| i);
            let (required, asked_day) = required.split_at(requested_day.unwrap_or(required.len()));
            if !(day.is_empty() && asked_day.is_empty() || compare_weekday(asked_day, day)) {
                continue;
            }
            // Some activity verbs take a prepositional object in place of
            // a direct object. Restrict this alternation to practice on an
            // instrument, where the following phrase names the activity's object.
            let tail = if first(tail) == "on" && matches!(predicate(raw(observed)).as_str(), "practic" | "practis" | "rehears") {
                &tail[1..]
            } else {
                tail
            };
            let actor_is_author = first(&source[..at]) == "i" && speaker.authored(actor);
            let ask = raw(ask);
            if predicate(raw(verb)) == predicate(raw(observed)) && gap::scoped_action(ask, required, tail, text, speaker, actor_is_author) {
                return true;
            }
            if gap::has_relative_boundary(required, tail) {
                continue;
            }
            let (object, complement) = tail.split_at(first_link(tail));
            if ask == "what" && raw(verb) == "do" && first(required) == "with" {
                if phrase(&required[1..], object, speaker, actor_is_author) {
                    return true;
                }
                continue;
            }
            let same_action = if ask == "where" && fills("where", complement, text) {
                location_action(raw(verb), raw(observed))
            } else {
                predicate(raw(verb)) == predicate(raw(observed))
            };
            if !same_action {
                continue;
            }
            if ask == "what" && required.is_empty() && value(object) && !object.iter().any(|w| raw(w) == "my") {
                return true;
            }
            if phrase(required, object, speaker, actor_is_author) && fills(ask, complement, text) {
                return true;
            }
        }
    }
    false
}

fn action_form<'a>(aux: &str, asked: Words<'a>, seen: Words<'a>) -> Option<(Words<'a>, Words<'a>)> {
    if modal(aux) {
        let seen_modal = first(seen);
        return (seen_modal == aux || matches!((aux, seen_modal), ("should", "must"))).then(|| (asked, &seen[1..]));
    }
    if copula(aux) {
        if plan(first(asked)) && first(&asked[1..]) == "to" {
            let seen = if first(seen) == aux { &seen[1..] } else { seen };
            if plan(first(seen)) && first(&seen[1..]) == "to" {
                return Some((&asked[2..], &seen[2..]));
            }
        }
        return None;
    }
    if !tense(aux, first(seen)) {
        return None;
    }
    if plan(first(asked)) && plan(first(seen)) && first(&asked[1..]) == "to" && first(&seen[1..]) == "to" {
        return Some((&asked[2..], &seen[2..]));
    }
    Some((asked, seen))
}

fn fills(ask: &str, words: Words<'_>, text: &str) -> bool {
    let Some((prep, rest)) = qualifier(words) else { return false };
    // Only the requested role can fill the gap. A location in a reason,
    // a recipient, and a place used to describe a different item differ.
    match ask {
        "where" => {
            matches!(
                prep,
                "in" | "on"
                    | "at"
                    | "into"
                    | "onto"
                    | "inside"
                    | "outside"
                    | "near"
                    | "under"
                    | "over"
                    | "above"
                    | "below"
                    | "behind"
                    | "beside"
            ) && value(rest)
                && first_link(rest) == rest.len()
                && !rest.iter().any(|w| temporal_word(raw(w)))
                && rest.first().is_some_and(|head| {
                    article(head)
                        || text[head.start..head.end].starts_with(char::is_uppercase)
                        || matches!(raw(head), "home" | "work" | "school")
                })
        }
        "how" => matches!(prep, "with" | "via" | "using") && value(rest) && first_link(rest) == rest.len(),
        "when" => matches!(prep, "at" | "on" | "in" | "during") && rest.iter().any(|w| temporal_word(raw(w))) && value(rest),
        "why" => prep == "because" && value(rest) && rest.len() > 1,
        _ => false,
    }
}

fn temporal_word(word: &str) -> bool {
    temporal::month_of(word).is_some()
        || weekday(word).is_some()
        || matches!(
            word,
            "am" | "pm" | "morning" | "afternoon" | "evening" | "night" | "noon" | "midnight" | "week" | "month" | "year"
        )
}

fn who(verb: &str, object: Words<'_>, source: Words<'_>, text: &str, speaker: Speaker<'_>) -> bool {
    if !definite_action(verb) || object.is_empty() {
        return false;
    }
    source.iter().enumerate().skip(1).any(|(i, word)| {
        let actor = &source[..i];
        let identifiable = (first(actor) == "i" && actor.len() == 1 && !speaker.author.is_empty())
            || actor.iter().all(|w| {
                !matches!(raw(w), "i" | "my")
                    && !unresolved(raw(w))
                    && !link(raw(w))
                    && text[w.start..w.end].starts_with(char::is_uppercase)
            });
        identifiable
            && !actor.iter().any(|w| pending(raw(w)) || report(raw(w)))
            && past(verb) == past(raw(word))
            && predicate(verb) == predicate(raw(word))
            && {
                let tail = &source[i + 1..];
                let observed = if first_link(object) == object.len() {
                    &tail[..first_link(tail)]
                } else {
                    tail
                };
                phrase(object, observed, speaker, false)
            }
    })
}

#[cfg(test)]
mod tests;
