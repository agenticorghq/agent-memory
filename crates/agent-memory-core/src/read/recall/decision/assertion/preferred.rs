//! Align the activity and offered means in a single typed preference.

use super::{
    action, article, auxiliary, blocked, capitalized, connector, fronted, key, name_prefix, past, phrase_matches, preference, raw, routine,
    sentences, value, Arguments, Request, Slot, Word, GIST_MAX, MAX_TOKENS,
};
use std::borrow::Cow;

pub(super) fn routine_or_current(w: &Word) -> bool {
    routine(w) || current(w)
}

fn current(w: &Word) -> bool {
    matches!(raw(w), "now" | "currently")
}

pub(super) fn witness<'a>(request: &Request<'_>, names: &[Vec<Word>], source: &'a str) -> Option<&'a str> {
    if !preference(request.action.word) || request.nominal_field || request.action.particle.is_some() {
        return None;
    }
    let mut passages = sentences(source);
    let passage = passages.next()?;
    if passages.next().is_some()
        || passage.len() > GIST_MAX
        || passage.contains(['?', '？', '…', '"', '“', '”', '‘', ';', ':', '(', ')'])
        || passage.starts_with('\'')
        || passage.contains("...")
    {
        return None;
    }
    let words = super::fts::unicode61(passage);
    if words.len() > MAX_TOKENS {
        return None;
    }
    let mut required = Arguments {
        scopes: request.arguments.scopes.clone(),
        object: request.arguments.object,
    };
    let purpose = take_scope(&mut required, |link| link == "for");
    let topic = match (request.slot, request.action.embedded, purpose) {
        (Slot::Object, verb, Some(topic)) if verb.is_none_or(use_verb) => Focus::purpose(topic),
        (Slot::Method, Some(verb), None) => Focus {
            activity: Some(verb),
            object: required.object,
        },
        _ => return None,
    };
    let (front, body) = fronted(passage, &words)?;
    let tail = &body[name_prefix(body, names)?..];
    let offset = tail.iter().position(|w| !routine_or_current(w))?;
    let (predicate, offer) = tail[offset..].split_first()?;
    let modifiers = front.iter().chain(&tail[..offset]);
    if !preference(predicate)
        || raw(predicate).ends_with("ing")
        || matches!(raw(predicate), "preference" | "preferences" | "favorite" | "favourite")
        || request.past != past(predicate)
        || request.past && tail.iter().any(current)
        || request.routine && !modifiers.clone().any(routine)
        || request.always && !modifiers.clone().any(|w| raw(w) == "always")
        || front.iter().any(blocked)
    {
        return None;
    }
    let offer = preferred_side(offer)?;
    let (stated, answer, actual) = offered_value(predicate, &offer, front, passage, request.slot)?;
    if !topic.matches(stated, request.text)
        || !offer_value(answer)
        || !class_matches(request, answer, passage)
        || required.scopes.len() != actual.scopes.len()
        || !required.scopes.iter().all(|(link, phrase)| actual.has(link, phrase, request.text))
        || !actual.scopes.iter().all(|(link, phrase)| required.has(link, phrase, passage))
    {
        return None;
    }
    Some(passage)
}

struct Focus<'a> {
    activity: Option<&'a Word>,
    object: &'a [Word],
}

impl<'a> Focus<'a> {
    fn purpose(words: &'a [Word]) -> Self {
        match words {
            [activity, object @ ..] if raw(activity).ends_with("ing") => Self {
                activity: Some(activity),
                object,
            },
            _ => Self {
                activity: None,
                object: words,
            },
        }
    }

    fn matches(&self, stated: Self, query: &str) -> bool {
        self.activity.map(key) == stated.activity.map(key)
            && if self.object.is_empty() {
                self.activity.is_some() && stated.object.is_empty()
            } else {
                phrase_matches(self.object, stated.object, query)
            }
    }
}

fn use_verb(w: &Word) -> bool {
    matches!(raw(w), "use" | "uses" | "used" | "using")
}

fn take_scope<'a>(args: &mut Arguments<'a>, matches_link: impl Fn(&str) -> bool) -> Option<&'a [Word]> {
    let i = args.scopes.iter().position(|(link, _)| matches_link(raw(link)))?;
    Some(args.scopes.remove(i).1)
}

fn offered_value<'a>(
    predicate: &'a Word,
    offer: &'a [Word],
    front: &'a [Word],
    passage: &str,
    slot: Slot,
) -> Option<(Focus<'a>, &'a [Word], Arguments<'a>)> {
    let (explicit_use, offered) = match offer {
        [to, verb, rest @ ..] if raw(to) == "to" && use_verb(verb) => (true, rest),
        [verb, rest @ ..] if raw(verb) == "using" => (true, rest),
        _ => (false, offer),
    };
    let mut args = Arguments::parse(offered);
    args.add_front(front)?;
    if let Some(purpose) = take_scope(&mut args, |link| link == "for") {
        return (slot == Slot::Object).then(|| (Focus::purpose(purpose), args.object, args));
    }
    if explicit_use {
        return None;
    }
    let (action, rest) = action(predicate, offer);
    let activity = action.embedded?;
    if action.particle.is_some() {
        return None;
    }
    let mut args = Arguments::parse(rest);
    args.add_front(front)?;
    let answer = if let Some(answer) = take_scope(&mut args, |link| matches!(link, "via" | "using")) {
        answer
    } else {
        let with = take_scope(&mut args, |link| link == "with")?;
        // A person accompanying the actor does not fill the means slot.
        let (first, last) = (with.first()?, with.last()?);
        if capitalized(passage, first) || super::super::lexicon::instance_of(&passage[first.start..last.end], "person") {
            return None;
        }
        with
    };
    Some((
        Focus {
            activity: Some(activity),
            object: args.object,
        },
        answer,
        args,
    ))
}

fn offer_value(words: &[Word]) -> bool {
    const INDEFINITE: &[&str] = &[
        "it",
        "one",
        "this",
        "that",
        "same",
        "something",
        "anything",
        "either",
        "neither",
        "whatever",
    ];
    value(words) && words.iter().find(|w| !article(w)).is_some_and(|w| !INDEFINITE.contains(&raw(w)))
}

fn class_matches(request: &Request<'_>, answer: &[Word], passage: &str) -> bool {
    let slice = |words: &[Word]| words.first().zip(words.last()).map(|(first, last)| first.start..last.end);
    let Some(class) = slice(request.class) else { return true };
    let actual = answer.iter().filter(|w| !article(w)).map(key);
    let requested = request.class.iter().filter(|w| !article(w)).map(key);
    !actual.eq(requested) && slice(answer).is_some_and(|span| super::super::lexicon::instance_of(&passage[span], &request.text[class]))
}

fn contrast(words: &[Word]) -> Option<usize> {
    words
        .windows(2)
        .position(|pair| matches!((raw(&pair[0]), raw(&pair[1])), ("rather", "than") | ("instead", "of")))
}

fn uncertain(w: &Word) -> bool {
    blocked(w) || matches!(raw(w), "and" | "that")
}

// Strip only a rejected alternative. A final purpose may qualify both
// choices in a contrast of bare values. It cannot replace a purpose
// already attached to the preferred side.
fn preferred_side(words: &[Word]) -> Option<Cow<'_, [Word]>> {
    let Some(i) = contrast(words) else {
        return (!words.iter().any(uncertain)).then_some(Cow::Borrowed(words));
    };
    let (chosen, alternate) = (&words[..i], &words[i + 2..]);
    if chosen.is_empty() || contrast(alternate).is_some() || chosen.iter().chain(alternate).any(uncertain) {
        return None;
    }
    let after_value = alternate.iter().position(connector).unwrap_or(alternate.len());
    let (rejected, shared) = alternate.split_at(after_value);
    if !offer_value(rejected) || rejected.iter().any(|w| auxiliary(w) || preference(w)) {
        return None;
    }
    if shared.is_empty() {
        return Some(Cow::Borrowed(chosen));
    }
    (raw(&shared[0]) == "for" && !chosen.iter().any(|w| raw(w) == "for"))
        .then(|| Cow::Owned(chosen.iter().chain(shared).cloned().collect()))
}
