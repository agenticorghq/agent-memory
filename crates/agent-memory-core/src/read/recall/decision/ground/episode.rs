//! Some questions ask for the action itself or for the circumstances
//! of a change. Bind the participant and the object before looking for
//! a location, time, or action. Stay within one visible assertion.
use super::{
    article, conditional, conjunction, content, context, links, modal, negative, object_matches, past, place, predicate, same, same_name,
    Word,
};

fn object(required: &[Word], supplied: &[Word]) -> bool {
    if object_matches(required, supplied) {
        return true;
    }
    // A quantity or container may introduce the affected item. A
    // description or image of it would not be equivalent.
    let Some(i) = supplied.iter().position(|w| w.raw == "of") else {
        return false;
    };
    let Some((w, quantity)) = supplied[..i].split_last() else {
        return false;
    };
    matches!(
        w.stem.as_str(),
        "lot"
            | "bag"
            | "box"
            | "pack"
            | "batch"
            | "bundl"
            | "bunch"
            | "case"
            | "pair"
            | "handful"
            | "bottl"
            | "cup"
            | "jar"
            | "piec"
            | "carton"
    ) && quantity.iter().all(|w| article(w) || w.raw.chars().all(char::is_numeric))
        && object_matches(required, &supplied[i + 1..])
}

fn at_place(observed: &[Word], item: &[Word]) -> bool {
    observed.iter().enumerate().any(|(i, w)| {
        matches!(
            w.raw.as_str(),
            "at" | "from" | "in" | "on" | "under" | "behind" | "beside" | "inside" | "outside" | "near" | "above" | "below" | "into"
        ) && object(item, &observed[..i])
            && place(&observed[i + 1..])
    })
}

fn timestamp(subject: &[Word], action: &[Word], words: &[Word]) -> bool {
    let Some((verb, rest)) = action.split_first() else {
        return false;
    };
    let Some((observed, tail)) = words.split_first() else {
        return false;
    };
    past(observed)
        && predicate(verb) == predicate(observed)
        && tail.len() > rest.len() + 1
        && same(rest, &tail[..rest.len()])
        && context::temporal(&tail[rest.len()], &tail[rest.len() + 1..])
        && !subject.is_empty()
}

// In "Which state did S report for X?", S is the reporter and X is
// the subject of the reported state. Keep them on opposite sides of
// the reporting verb. Mere co-occurrence cannot answer the question.
fn reported_state(query: &[Word], observed: &[Word]) -> bool {
    let [ask, field, aux, rest @ ..] = query else {
        return false;
    };
    if !matches!(ask.raw.as_str(), "what" | "which")
        || !matches!(field.raw.as_str(), "status" | "state" | "condition")
        || !matches!(aux.raw.as_str(), "do" | "does" | "did")
        || observed.iter().any(|w| negative(w) || modal(w) || conditional(w) || conjunction(w))
    {
        return false;
    }
    let reporting = |w: &Word| matches!(predicate(w), "show" | "report" | "indic" | "record" | "displai" | "log");
    let Some(i) = rest.iter().position(reporting) else {
        return false;
    };
    if i == 0 || !rest.get(i + 1).is_some_and(|w| matches!(w.raw.as_str(), "of" | "for")) || rest.len() <= i + 2 {
        return false;
    }
    let (source, target) = (&rest[..i], &rest[i + 2..]);
    let Some(verb) = observed.iter().position(reporting) else {
        return false;
    };
    if !same(source, &observed[..verb]) || !source.iter().any(content) || !target.iter().any(content) {
        return false;
    }
    let clause = &observed[verb + 1..];
    let clause = &clause[usize::from(clause.first().is_some_and(|w| w.raw == "that"))..];
    let Some(i) = clause
        .iter()
        .position(|w| super::copula(w) || matches!(w.raw.as_str(), "has" | "have" | "had" | "as"))
    else {
        return false;
    };
    if !same(target, &clause[..i]) {
        return false;
    }
    let value = match &clause[i..] {
        [aux, been, value @ ..] if matches!(aux.raw.as_str(), "has" | "have" | "had") && been.raw == "been" => value,
        [aux, value @ ..] if super::copula(aux) || aux.raw == "as" => value,
        _ => return false,
    };
    value.first().is_some_and(|w| content(w) && !links(w) && !super::helper(w))
}

// Physical capability can be supported by explicit custody of the
// corresponding key. This supplies the record, never an authorization.
fn held_key(query: &[Word], observed: &[Word]) -> bool {
    let Some(i) = query.iter().position(|w| w.raw == "can") else {
        return false;
    };
    let Some((action, actor)) = query[i + 1..].split_last() else {
        return false;
    };
    if i < 2 || actor.is_empty() || action.raw != "unlock" || !matches!(query[0].raw.as_str(), "what" | "which") {
        return false;
    }
    let target = &query[1..i];
    if target.iter().any(|w| !content(w) || links(w))
        || observed.iter().any(|w| negative(w) || modal(w) || conditional(w) || conjunction(w))
    {
        return false;
    }
    let key_for = |phrase: &[Word]| {
        let phrase = &phrase[phrase.iter().take_while(|w| article(w)).count()..];
        matches!(phrase, [key, prep, object @ ..] if matches!(key.raw.as_str(), "key" | "keys")
            && matches!(prep.raw.as_str(), "to" | "for") && object_matches(target, object))
    };
    if observed.len() > actor.len() && same_name(actor, &observed[..actor.len()]) {
        let (verb, object) = (&observed[actor.len()], &observed[actor.len() + 1..]);
        return matches!(verb.raw.as_str(), "has" | "keeps" | "holds" | "carries") && key_for(object);
    }
    let Some(i) = observed
        .iter()
        .position(|w| matches!(w.raw.as_str(), "is" | "are" | "stays" | "stay" | "remains" | "remain"))
    else {
        return false;
    };
    let Some((prep, rest)) = observed[i + 1..].split_first() else {
        return false;
    };
    prep.raw == "with"
        && key_for(&observed[..i])
        && rest.len() >= actor.len()
        && same_name(actor, &rest[..actor.len()])
        && (rest.len() == actor.len() || matches!(rest[actor.len()].raw.as_str(), "between" | "during" | "at"))
}

pub(super) fn supports(query: &[Word], observed: &[Word]) -> bool {
    let [ask, aux, rest @ ..] = query else {
        return false;
    };
    if matches!(ask.raw.as_str(), "what" | "which") && aux.raw != "did" {
        return reported_state(query, observed) || held_key(query, observed);
    }
    if aux.raw != "did"
        || !matches!(ask.raw.as_str(), "when" | "what" | "where")
        || rest.len() < 2
        || rest
            .iter()
            .chain(observed)
            .any(|w| negative(w) || conditional(w) || conjunction(w) || modal(w))
    {
        return false;
    }
    let words = if ask.raw == "when" {
        // A report may give the occurrence time in its complement.
        let report = observed
            .iter()
            .position(|w| matches!(w.stem.as_str(), "report" | "show" | "record" | "confirm" | "state" | "indic"));
        if let Some(i) = report.filter(|&i| i > 0 && observed[..i].iter().all(|w| !past(w) && !links(w))) {
            let tail = &observed[i + 1..];
            &tail[usize::from(tail.first().is_some_and(|w| w.raw == "that"))..]
        } else {
            observed
        }
    } else {
        observed
    };
    // A question about discovery can promote the object to subject.
    if ask.raw == "where"
        && rest.len() > 2
        && matches!(rest[rest.len() - 2].raw.as_str(), "turn" | "end")
        && rest.last().is_some_and(|w| w.raw == "up")
    {
        return words.iter().enumerate().any(|(i, w)| {
            i > 0
                && matches!(w.raw.as_str(), "found" | "discovered" | "located")
                && words[..i].iter().all(|w| !past(w) && !links(w))
                && at_place(&words[i + 1..], &rest[..rest.len() - 2])
        });
    }
    for i in 1..rest.len().min(words.len()) {
        if !same_name(&rest[..i], &words[..i]) {
            continue;
        }
        let verb = &words[i];
        if !past(verb) {
            continue;
        }
        let tail = &words[i + 1..];
        if ask.raw == "where" && predicate(&rest[i]) == predicate(verb) && i + 1 < rest.len() && at_place(tail, &rest[i + 1..]) {
            return true;
        }
        if ask.raw == "when" && timestamp(&rest[..i], &rest[i..], &words[i..]) {
            return true;
        }
        if ask.raw == "what"
            && rest[i].raw == "do"
            && rest.get(i + 1).is_some_and(|w| w.raw == "with")
            && i + 2 < rest.len()
            && content(verb)
            && !matches!(
                verb.stem.as_str(),
                "plan" | "want" | "intend" | "propos" | "consider" | "discuss" | "mention" | "expect" | "hope"
            )
            && (1..=tail.len())
                .any(|j| (j == tail.len() || links(&tail[j]) || tail[j].raw == "together") && object(&rest[i + 2..], &tail[..j]))
        {
            return true;
        }
    }
    false
}
