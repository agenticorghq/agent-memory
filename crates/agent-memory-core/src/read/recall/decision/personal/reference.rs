//! Carry one explicitly owned object across adjacent clauses. Match a
//! transient expansion with the regular verifier and quote the original
//! pair. No pronoun or inference becomes persistent state.

use super::{assertion, fts, negative, nonfactual, words, Answer, Question, Slot, Tense};

pub(super) fn resolve(q: &Question<'_>, setup: &str, continuation: &str) -> Option<Answer> {
    if !matches!(q.slot, Slot::Place) || !matches!(q.tense, Tense::Present) || q.head.len() < 2 {
        return None;
    }
    let (owner, contracted) = if q.speaker == "i" { ("my", "i've") } else { ("our", "we've") };
    if q.head[0].lower() != owner {
        return None;
    }
    let setup = words(setup)?;
    let (intro, object) = setup.split_at(setup.len().checked_sub(q.head.len())?);
    if !object.iter().map(|w| w.lower()).eq(q.head.iter().map(|w| w.lower())) {
        return None;
    }
    // A second referent in the setup would make the pronoun unsafe.
    let [speaker, rest @ ..] = intro else { return None };
    if speaker.lower() != q.speaker
        || rest.is_empty()
        || rest.len() > 5
        || rest.iter().any(|w| {
            negative(w.lower())
                || nonfactual(w.lower())
                || w.raw.starts_with(char::is_uppercase)
                || matches!(
                    w.lower(),
                    "his" | "my" | "her" | "their" | "our" | "the" | "a" | "an" | "it" | "them" | "he" | "she" | "they" | "you"
                )
        })
    {
        return None;
    }
    let pronoun = if object.last()?.lower().ends_with('s') { "them" } else { "it" };
    let body = assertion(continuation)?.replace('’', "'");
    let (clause, aside) = body.split_once(',').unwrap_or((&body, ""));
    // Retain a following description in the quote. Corrections, denials
    // and alternative placements cannot be discarded as an aside.
    if !aside.is_empty() {
        let aside = words(aside.trim())?;
        let mut tail = aside.iter().map(|w| w.lower());
        if tail.next() != Some("and")
            || tail.next() != Some(if pronoun == "them" { "they're" } else { "it's" })
            || tail.any(|w| negative(w) || nonfactual(w) || super::locative(w) || fts::stem(w) == q.stem)
        {
            return None;
        }
    }
    let clause = words(clause)?;
    let tokens: Vec<_> = clause.iter().map(|w| w.lower()).collect();
    let (ongoing, rest) = match &tokens[..] {
        [who, "have", "been", rest @ ..] if *who == q.speaker => (true, rest),
        [who, "been", rest @ ..] if *who == contracted => (true, rest),
        [who, rest @ ..] if *who == q.speaker => (false, rest),
        _ => return None,
    };
    let now = rest.first() == Some(&"currently");
    let [verb, reference, tail @ ..] = &rest[usize::from(now)..] else {
        return None;
    };
    if *reference != pronoun || q.current && !ongoing && !now || tail.is_empty() {
        return None;
    }
    if ongoing {
        if !verb.ends_with("ing") || fts::stem(verb) != q.stem {
            return None;
        }
    } else if *verb != q.verb {
        return None;
    }
    let mut expanded = vec![q.speaker];
    if ongoing || now {
        expanded.push("currently");
    }
    expanded.push(q.verb);
    expanded.extend(object.iter().map(|w| w.raw));
    expanded.extend(clause[clause.len() - tail.len()..].iter().map(|w| w.raw));
    q.answer(&expanded.join(" "))
}
