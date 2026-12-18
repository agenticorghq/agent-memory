//! Questions that ask who performed an action, whether it happened, or its date.

use super::{auxiliary, content, finish, fts, modifier, normalize, query_terms, reporting, FtsToken, HashSet, Question, Value};

pub(super) fn parse(query: &str, tokens: &[FtsToken], topic: &HashSet<String>) -> Option<Question> {
    let (first, body) = tokens.split_first()?;
    if body.iter().any(|t| {
        matches!(
            t.text.as_str(),
            "and" | "or" | "whether" | "who" | "where" | "which" | "how" | "why"
        )
    }) {
        return None;
    }
    let mut passive = false;
    let (value, relation, subject) = match first.text.as_str() {
        "did" => {
            let relation = finite_verb(query, body)?;
            if reporting(&body[relation].text) || body[relation + 1..].iter().any(|t| t.text == "what") {
                return None;
            }
            (Value::Completion, relation, &body[..relation])
        }
        "when" if body.first().is_some_and(|t| auxiliary(&t.text)) => {
            // Restrict this to explicit due dates and passive occurrences.
            // A general "when" request can ask for a season or circumstance.
            let relation = body
                .iter()
                .rposition(|t| {
                    matches!(
                        t.text.as_str(),
                        "expire" | "expires" | "expired" | "renew" | "resume" | "reopen" | "return"
                    )
                })
                .or_else(|| {
                    matches!(body.first()?.text.as_str(), "was" | "were")
                        .then(|| body.len() - 1)
                        .filter(|&i| participle(&body[i].text))
                })?;
            if relation < 2 {
                return None;
            }
            let subject = &body[1..relation];
            let end = subject
                .iter()
                .position(|t| matches!(t.text.as_str(), "that" | "which" | "who"))
                .unwrap_or(subject.len());
            (Value::Calendar, relation, &subject[..end])
        }
        "who"
            if body.first().is_some_and(|t| {
                !auxiliary(&t.text)
                    && inflected(&t.text)
                    && !(matches!(t.text.as_str(), "offered" | "volunteered" | "promised" | "agreed")
                        && body.get(1).is_some_and(|n| n.text == "to"))
            }) =>
        {
            (Value::Person, 0, &body[..0])
        }
        "which"
            if body.len() > 2
                && !auxiliary(&body[1].text)
                && active(&body[1].text)
                && !super::super::lexicon::semantic::is_container_noun(&body[0].text)
                && !matches!(
                    body[0].text.as_str(),
                    "shelf"
                        | "drawer"
                        | "cabinet"
                        | "rack"
                        | "room"
                        | "hall"
                        | "desk"
                        | "table"
                        | "bench"
                        | "hook"
                        | "peg"
                        | "bin"
                        | "box"
                        | "tin"
                        | "tray"
                        | "pocket"
                        | "stand"
                ) =>
        {
            (Value::Person, 1, &body[..0])
        }
        "has" | "have" | "had" => {
            // In a perfect question, the participle is after the subject.
            // In the passive the auxiliary marks it explicitly.
            let explicit_passive = body
                .iter()
                .position(|t| t.text == "been")
                .map(|i| i + 1)
                .filter(|&i| body.get(i).is_some_and(|t| participle(&t.text)));
            passive = explicit_passive.is_some();
            let relation = explicit_passive.or_else(|| {
                finite_verb(query, body)
                    .filter(|&i| participle(&body[i].text))
                    .or_else(|| body.iter().skip(1).position(|t| participle(&t.text)).map(|i| i + 1))
            })?;
            (Value::Completion, relation, &body[..relation])
        }
        "was" | "were" | "is" | "are" => {
            let relation = body
                .iter()
                .enumerate()
                .skip(1)
                .rfind(|(i, t)| {
                    participle(&t.text)
                        && body
                            .get(i + 1)
                            .is_none_or(|next| object_boundary(&next.text) || adjunct(&next.text))
                })?
                .0;
            passive = true;
            (Value::Completion, relation, &body[..relation])
        }
        "on" if body.first().is_some_and(|t| t.text == "what") && body.get(1).is_some_and(|t| t.text == "date") => {
            let relation = body
                .windows(2)
                .skip(3)
                .position(|p| matches!(p[0].text.as_str(), "due" | "scheduled" | "expected") && p[1].text == "to")
                .map(|i| i + 5)
                .or_else(|| body.iter().skip(3).position(|t| participle(&t.text)).map(|i| i + 3))?;
            let subject_end = if body.get(relation - 1).is_some_and(|t| t.text == "to") {
                relation - 2
            } else {
                relation
            };
            (Value::Calendar, relation, &body[3..subject_end])
        }
        _ => return None,
    };
    let verb = body.get(relation)?;
    let actor = actor_terms(subject);
    let mut scope = if value == Value::Completion {
        Vec::new()
    } else {
        query_terms(subject, topic)
    };
    // The following clause describes the object. Preserve descriptive words
    // in the object, while leaving its finite relative clause to the caller's
    // attribution and retrieval checks.
    let tail = &body[relation + 1..];
    let end = tail
        .iter()
        .position(|t| matches!(t.text.as_str(), "that" | "which"))
        .unwrap_or(tail.len());
    scope.extend(query_terms(&tail[..end], topic));
    scope.retain(|t| !matches!(t.as_str(), "ani" | "origin" | "ever"));
    if scope.is_empty() && (value != Value::Completion || actor.is_empty()) {
        return None;
    }
    let mut property = if first.text == "which" {
        query_terms(&body[..relation], topic)
    } else {
        Vec::new()
    };
    property.push(normalize(&verb.text, fts::stem(&verb.text)));
    let mut question = finish(property, scope, value, false)?;
    question.action = true;
    if value == Value::Completion {
        question.actor = actor;
        question.object = object_terms(&tail[..end]);
        question.passive = passive;
    }
    Some(question)
}

// After an inverted auxiliary, a pronoun or capitalized name ends the
// subject directly. For common noun phrases require an overt complement
// boundary. Long or opaque sequences stay on the ordinary path.
fn finite_verb(query: &str, body: &[FtsToken]) -> Option<usize> {
    let head = body.first()?;
    // Occurrence questions can end with an intransitive predicate.
    // A booking alone does not establish that the event happened.
    if let [subject @ .., verb, particle] = body {
        if !subject.is_empty() && matches!((verb.text.as_str(), particle.text.as_str()), ("take", "place") | ("go", "ahead")) {
            return Some(subject.len());
        }
    }
    if let [subject @ .., verb] = body {
        if !subject.is_empty() && matches!(verb.text.as_str(), "happen" | "occur" | "proceed") {
            return Some(subject.len());
        }
    }
    let capital = |t: &FtsToken| super::capitalized(query, t);
    let pronoun = matches!(head.text.as_str(), "i" | "we" | "you" | "he" | "she" | "it" | "they");
    let explicit = if pronoun {
        Some(1)
    } else if capital(head) {
        let names = body.iter().take_while(|t| capital(t)).count();
        (!body
            .get(names)
            .is_some_and(|t| t.text == "s" && query[body[names - 1].end..t.start].contains(['\'', '’'])))
        .then_some(names)
    } else {
        None
    };
    let boundary = explicit.or_else(|| {
        (1..body.len().min(9)).find(|&i| {
            let raw = body[i].text.as_str();
            !super::preposition(raw)
                && content(raw)
                && body.get(i + 1).is_some_and(|next| {
                    matches!(
                        next.text.as_str(),
                        "a" | "an" | "the" | "my" | "our" | "their" | "his" | "her" | "its" | "any" | "to"
                    ) || capital(next)
                })
                && body[..i].iter().any(|t| content(&t.text))
        })
    })?;
    (boundary..body.len())
        .find(|&i| !adjunct(&body[i].text))
        .filter(|&i| content(&body[i].text))
}

fn actor_terms(subject: &[FtsToken]) -> Vec<String> {
    subject.iter().filter_map(|t| actor_word(&t.text).map(str::to_owned)).collect()
}

pub(super) fn actor_word(word: &str) -> Option<&str> {
    match word {
        "i" | "me" => Some("i"),
        "he" | "him" => Some("he"),
        "she" | "her" => Some("she"),
        "we" | "us" => Some("we"),
        "they" | "them" => Some("they"),
        "you" | "it" => Some(word),
        _ => (content(word) && !adjunct(word)).then_some(word),
    }
}

pub(super) fn adjunct(word: &str) -> bool {
    modifier(word) || matches!(word, "already" | "ever" | "still" | "just" | "not" | "never" | "yet")
}

pub(super) fn object_boundary(word: &str) -> bool {
    super::preposition(word)
        || matches!(
            word,
            "near" | "beside" | "behind" | "before" | "after" | "until" | "while" | "when" | "because"
        )
}

pub(super) fn object_terms(tokens: &[FtsToken]) -> Vec<String> {
    // An infinitive is itself the object of a decision, promise or request.
    // Keep its marker when comparing it to the observed complement.
    let infinitive = tokens.first().is_some_and(|t| t.text == "to");
    tokens
        .iter()
        .enumerate()
        .take_while(|(i, t)| !object_boundary(&t.text) || *i == 0 && infinitive)
        .filter(|(i, t)| content(&t.text) && !adjunct(&t.text) || *i == 0 && infinitive)
        .map(|(_, t)| normalize(&t.text, fts::stem(&t.text)))
        .collect()
}

pub(super) fn measure(
    query: &str,
    body: &[FtsToken],
    topic: &HashSet<String>,
    value: Value,
    exact: bool,
    passive: bool,
) -> Option<Question> {
    if body
        .iter()
        .any(|t| matches!(t.text.as_str(), "and" | "or" | "then" | "where" | "when" | "who" | "which" | "what"))
    {
        return None;
    }
    let verb = if passive {
        body.len().checked_sub(1).filter(|&i| participle(&body[i].text))?
    } else {
        finite_verb(query, body).or_else(|| {
            // A stranded preposition or a typed question word can represent
            // the missing complement of a terminal verb.
            let verb = body.iter().rposition(|t| !super::preposition(&t.text))?;
            (verb > 1 && verb < 10 && content(&body[verb].text) && !adjunct(&body[verb].text)).then_some(verb)
        })?
    };
    measured_relation(body, verb, topic, value, exact, passive)
}

pub(super) fn measured_relation(
    body: &[FtsToken],
    verb: usize,
    topic: &HashSet<String>,
    value: Value,
    exact: bool,
    passive: bool,
) -> Option<Question> {
    let actor = actor_terms(&body[..verb]);
    let scope = query_terms(&body[verb + 1..], topic);
    if actor.is_empty() && scope.is_empty() {
        return None;
    }
    let property = vec![normalize(&body[verb].text, fts::stem(&body[verb].text))];
    let mut question = finish(property, scope, value, exact)?;
    question.action = true;
    question.actor = actor;
    question.passive = passive;
    let tail = &body[verb + 1..];
    question.object = object_terms(
        if value == Value::Money && tail.first().is_some_and(|t| matches!(t.text.as_str(), "on" | "for")) {
            &tail[1..]
        } else {
            tail
        },
    );
    Some(question)
}

pub(super) fn participle(word: &str) -> bool {
    word.len() > 4 && word.ends_with("ed")
        || matches!(
            word,
            "paid"
                | "sent"
                | "made"
                | "cut"
                | "built"
                | "done"
                | "read"
                | "written"
                | "bought"
                | "sold"
                | "lent"
                | "given"
                | "taken"
                | "held"
                | "spent"
                | "chose"
                | "chosen"
                | "went"
                | "took"
        )
}

fn inflected(word: &str) -> bool {
    participle(word) || word.len() > 3 && word.ends_with('s') || active(word)
}

fn active(word: &str) -> bool {
    matches!(word, "wrote" | "made" | "cut" | "built" | "drew" | "sent" | "lent" | "sold")
}
