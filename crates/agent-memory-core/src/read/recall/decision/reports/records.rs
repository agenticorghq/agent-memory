//! Align source-bound claims whose subjects and values are in different
//! parts of a sentence. Keep the roles and qualifiers of each assertion.

use super::{fts, normalized, opposite, predicate_stem, proposition, quantity, FtsToken, Words};

#[derive(PartialEq, Eq)]
enum Slot {
    Nominal(Vec<String>),
    Action {
        actor: Vec<String>,
        object: Vec<String>,
    },
    ActionCount {
        actor: Vec<String>,
        object: Vec<String>,
        predicate: String,
    },
}

enum Value {
    Amount(quantity::Quantity),
    Category(String),
    Predicate { word: String, negative: bool },
}

pub(super) struct Claim {
    slot: Slot,
    scope: Vec<String>,
    value: Value,
}

impl Claim {
    pub(super) fn has_roles(&self) -> bool {
        matches!(
            &self.slot,
            Slot::Action { actor, .. } | Slot::ActionCount { actor, .. } if !actor.is_empty()
        )
    }

    pub(super) fn same_actor_compatible_scope(&self, other: &Self) -> bool {
        fn action_actor(s: &Slot) -> Option<&[String]> {
            match s {
                Slot::Action { actor, .. } if !actor.is_empty() => Some(actor),
                _ => None,
            }
        }
        let same_actor = action_actor(&self.slot).zip(action_actor(&other.slot)).is_some_and(|(a, b)| a == b);
        if !same_actor {
            return false;
        }
        self.scope == other.scope
            || self
                .scope
                .strip_prefix(other.scope.as_slice())
                .is_some_and(|t| t.first().is_some_and(|w| w == "and"))
            || other
                .scope
                .strip_prefix(self.scope.as_slice())
                .is_some_and(|t| t.first().is_some_and(|w| w == "and"))
    }

    pub(super) fn compatible_result_categories(&self, other: &Self) -> bool {
        let (Slot::Nominal(a), Slot::Nominal(b)) = (&self.slot, &other.slot) else {
            return false;
        };
        if a.last().map(String::as_str) != Some("result")
            || b.last().map(String::as_str) != Some("result")
            || !matches!((&self.value, &other.value), (Value::Category(_), Value::Category(_)))
        {
            return false;
        }
        // Reject differing qualifiers right before the event noun (e.g. "doubles match" vs "singles match").
        fn mod_before<'a>(xs: &'a [String], noun: &str) -> Option<&'a str> {
            xs.iter()
                .position(|w| w == noun)
                .and_then(|i| i.checked_sub(1))
                .map(|i| xs[i].as_str())
        }
        for noun in ["match", "game", "heat", "round", "bout", "race", "set"] {
            if let (Some(ma), Some(mb)) = (mod_before(a, noun), mod_before(b, noun)) {
                if ma != mb {
                    return false;
                }
            }
        }
        true
    }

    pub(super) fn same_value(&self, other: &Self) -> bool {
        matches!((&self.value, &other.value), (Value::Amount(x), Value::Amount(y)) if x.unit == y.unit && !x.differs(y))
    }

    pub(super) fn disagreement(&self, other: &Self) -> Option<Words> {
        if self.slot != other.slot || self.scope != other.scope {
            return None;
        }
        let (x, y) = match (&self.value, &other.value) {
            (Value::Amount(x), Value::Amount(y)) if x.differs(y) => {
                let mut heads = Words::from([x.unit.clone()]);
                match &self.slot {
                    Slot::Nominal(label) => heads.extend(label.last().cloned()),
                    Slot::ActionCount { object, .. } => heads.extend(object.last().cloned()),
                    Slot::Action { .. } => return None,
                }
                if x.monetary() {
                    heads.insert("money".into());
                }
                return Some(heads);
            }
            (Value::Category(x), Value::Category(y)) if x != y => {
                // A report can restate a completion category using another
                // participle, just as a predicate can change voice.
                if category(x) == category(y) {
                    return None;
                }
                (x, y)
            }
            (Value::Predicate { word: x, negative: nx }, Value::Predicate { word: y, negative: ny })
                if x == y && nx != ny || !nx && !ny && opposite(x, y) =>
            {
                (x, y)
            }
            _ => return None,
        };
        let mut heads: Words = [x.clone(), y.clone()].into_iter().collect();
        if let Slot::Nominal(label) = &self.slot {
            heads.extend(label.last().cloned());
            if heads.contains("result") {
                heads.insert("outcom".into());
            }
        }
        if matches!(&self.slot, Slot::Action { actor, .. } if actor.is_empty()) {
            heads.insert("statu".into());
        }
        if heads.contains("complet") {
            heads.extend(
                ["finish", "done", "incomplet", "unfinish", "undon", "outstand", "pend"]
                    .into_iter()
                    .map(str::to_owned),
            );
        }
        if heads.contains("chang") {
            heads.extend(["alter", "modifi", "unchang"].into_iter().map(str::to_owned));
        }
        Some(heads)
    }
}

fn copula(w: &str) -> bool {
    matches!(w, "is" | "are" | "was" | "were")
}

pub(super) fn contextual(w: &str) -> bool {
    matches!(
        w,
        "at" | "on" | "in" | "during" | "for" | "from" | "before" | "after" | "throughout" | "under"
    )
}

fn weekday(w: &str) -> bool {
    matches!(
        w,
        "monday" | "tuesday" | "wednesday" | "thursday" | "friday" | "saturday" | "sunday"
    )
}

// Scope markers travel with their argument across the report introduction,
// the label and the asserted value. Preserve their order and wording.
fn scope_words(text: &str, introduction: &[String], clause: &[FtsToken], suffix: &[FtsToken]) -> Vec<String> {
    introduction
        .iter()
        .cloned()
        .chain(normalized(text, clause))
        .chain(normalized(text, suffix))
        .collect()
}

fn label<'a>(text: &str, tokens: &'a [FtsToken]) -> Option<(Vec<String>, &'a [FtsToken])> {
    let end = tokens.iter().position(|t| contextual(&t.text)).unwrap_or(tokens.len());
    let (main, scope) = tokens.split_at(end);
    let mut parts = main.splitn(2, |t| t.text == "of");
    let left = normalized(text, parts.next()?);
    let mut name = if let Some(after) = parts.next() {
        let mut left = left;
        let mut right = normalized(text, after);
        if right.is_empty() || left.is_empty() {
            return None;
        }
        right.append(&mut left);
        right
    } else {
        left
    };
    let head = name.last_mut()?;
    if head == "outcom" {
        *head = "result".into();
    }
    Some((name, scope))
}

fn category_slot(name: &[String]) -> bool {
    name.last().is_some_and(|head| {
        matches!(
            head.as_str(),
            "result" | "verdict" | "decis" | "statu" | "rate" | "label" | "grade" | "classif" | "categori"
        )
    })
}

fn nominal_value<'a>(text: &str, tokens: &'a [FtsToken], name: &[String]) -> Option<(Value, &'a [FtsToken])> {
    let start = usize::from(tokens.first()?.text == "exactly");
    if let Some(q) = quantity::quantity(text, tokens, start) {
        let suffix = &tokens[q.to..];
        if suffix.is_empty() || suffix.first().is_some_and(|t| contextual(&t.text)) {
            return Some((Value::Amount(q), suffix));
        }
    }
    if name.len() < 2 || !category_slot(name) {
        return None;
    }
    let end = tokens.iter().position(|t| contextual(&t.text)).unwrap_or(tokens.len());
    let words = normalized(text, &tokens[..end]);
    let [value] = words.as_slice() else {
        return None;
    };
    if matches!(
        value.as_str(),
        "unknown" | "unclear" | "uncertain" | "possibl" | "undetermin" | "undecid" | "tbd" | "none"
    ) {
        return None;
    }
    Some((Value::Category(value.clone()), &tokens[end..]))
}

// The measured subject can also possess a named property. Keep the
// property label and the subject's scope on the same side of the reading.
fn has_reading(text: &str, tokens: &[FtsToken], introduction: &[String]) -> Option<Claim> {
    let has = tokens.iter().position(|t| matches!(t.text.as_str(), "has" | "have" | "had"))?;
    let [article, property @ ..] = &tokens[has + 1..] else {
        return None;
    };
    if !matches!(article.text.as_str(), "a" | "an" | "the") {
        return None;
    }
    let reading = property.iter().position(|t| t.text == "of")?;
    let (mut name, before) = label(text, &tokens[..has])?;
    let value_tokens = &property[reading + 1..];
    let (property, property_scope) = label(text, &property[..reading])?;
    if !property_scope.is_empty() {
        return None;
    }
    name.extend(property);
    let (value, after) = nominal_value(text, value_tokens, &name)?;
    Some(Claim {
        slot: Slot::Nominal(name),
        scope: scope_words(text, introduction, before, after),
        value,
    })
}

fn nominal(text: &str, tokens: &[FtsToken], introduction: &[String]) -> Option<Claim> {
    // Reports may put a reading before its label, e.g. "14:02 as the
    // Monday arrival time of the neighborhood shuttle".
    if let Some(as_pos) = tokens.iter().position(|t| t.text == "as") {
        let descriptor = &tokens[as_pos + 1..];
        let day = descriptor.iter().position(|t| !matches!(t.text.as_str(), "a" | "an" | "the"))?;
        let (descriptor, front) = if weekday(&descriptor[day].text) {
            (&descriptor[day + 1..], vec!["on".into(), fts::stem(&descriptor[day].text)])
        } else {
            (descriptor, Vec::new())
        };
        if let Some((name, qualifiers)) = label(text, descriptor).filter(|(name, _)| name.len() >= 2) {
            if let Some((value, suffix)) = nominal_value(text, &tokens[..as_pos], &name) {
                if suffix.is_empty() {
                    let mut scope = scope_words(text, introduction, &[], &[]);
                    scope.extend(front);
                    scope.extend(normalized(text, qualifiers));
                    return Some(Claim {
                        slot: Slot::Nominal(name),
                        scope,
                        value,
                    });
                }
            }
        }
        // A report may give the label first with the same explicit marker.
        if let Some((name, before)) = label(text, &tokens[..as_pos]).filter(|(name, _)| name.len() >= 2) {
            if let Some((value, after)) = nominal_value(text, &tokens[as_pos + 1..], &name) {
                return Some(Claim {
                    slot: Slot::Nominal(name),
                    scope: scope_words(text, introduction, before, after),
                    value,
                });
            }
        }
    }

    if let Some(claim) = has_reading(text, tokens, introduction) {
        return Some(claim);
    }
    let join = tokens.iter().enumerate().skip(1).find(|(_, t)| copula(&t.text)).or_else(|| {
        tokens
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, t)| matches!(t.text.as_str(), "totaled" | "totalled" | "equaled" | "equalled" | "cost"))
    })?;
    let (idx, separator) = join;
    let (mut name, before) = label(text, &tokens[..idx])?;
    if !copula(&separator.text) {
        let head = fts::stem(&separator.text);
        if name.last() != Some(&head) {
            name.push(head);
        }
    }
    if name.len() < 2 {
        return None;
    }
    let (value, after) = nominal_value(text, &tokens[idx + 1..], &name)?;
    Some(Claim {
        slot: Slot::Nominal(name),
        scope: scope_words(text, introduction, before, after),
        value,
    })
}

fn completion(word: &str) -> Option<bool> {
    match word {
        "complet" | "finish" | "done" => Some(false),
        "incomplet" | "unfinish" | "undon" | "outstand" | "pend" => Some(true),
        _ => None,
    }
}

fn category(word: &str) -> &str {
    match word {
        "win" | "victori" => "win",
        "loss" | "defeat" => "loss",
        "draw" | "tie" => "draw",
        _ => match completion(word) {
            Some(false) => "complet",
            Some(true) => "pend",
            None => word,
        },
    }
}

fn predicate(word: &str, mut negative: bool) -> Value {
    let mut word = predicate_stem(word);
    if let Some(pending) = completion(&word) {
        word = "complet".into();
        negative ^= pending;
    } else {
        match word.as_str() {
            "alter" | "modifi" => word = "chang".into(),
            "unchang" | "unalter" | "unmodifi" => {
                word = "chang".into();
                negative = !negative;
            }
            _ => {}
        }
    }
    Value::Predicate { word, negative }
}

fn simple_role(tokens: &[FtsToken]) -> bool {
    // A prepositional complement alone is not a direct object.
    tokens
        .first()
        .is_some_and(|t| !matches!(t.text.as_str(), "to" | "by" | "with" | "about" | "against"))
        && !tokens
            .iter()
            .any(|t| matches!(t.text.as_str(), "and" | "or" | "but" | "not" | "never" | "yet"))
}

fn action(text: &str, tokens: &[FtsToken], introduction: &[String]) -> Option<Claim> {
    // Adjuncts name the event or window. "By" is parsed separately for
    // voice because its argument must fill the same role as the actor.
    let boundary = tokens.iter().position(|t| contextual(&t.text)).unwrap_or(tokens.len());
    let (main, qualifier) = tokens.split_at(boundary);
    let copula_at = main
        .iter()
        .position(|t| copula(&t.text) || matches!(t.text.as_str(), "remains" | "remained"));
    let (actor, object, word, negative) = if let Some(i) = copula_at {
        let object = &main[..i];
        let pred = &main[i + 1..];
        let skipped = pred
            .iter()
            .take_while(|t| matches!(t.text.as_str(), "not" | "never" | "still" | "yet" | "left"))
            .count();
        let (word, tail) = pred[skipped..].split_first()?;
        let actor = match tail {
            [] => &tail[..0],
            [by, actor @ ..] if by.text == "by" && simple_role(actor) => actor,
            _ => return None,
        };
        let negative = pred[..skipped].iter().any(|t| matches!(t.text.as_str(), "not" | "never"));
        (actor, object, word, negative)
    } else {
        let idx = main.iter().enumerate().skip(1).find_map(|(i, t)| {
            (matches!(t.text.as_str(), "did" | "does" | "has" | "have" | "had" | "left")
                || t.text.ends_with("ed") && t.text.len() > 3 && !text[t.start..t.end].starts_with(char::is_uppercase))
            .then_some(i)
        })?;
        let (mut actor, rest) = main.split_at(idx);
        if actor.last().is_some_and(|t| t.text == "still") {
            actor = &actor[..actor.len() - 1];
        }
        if !simple_role(actor) || normalized(text, actor).is_empty() {
            return None;
        }
        let (word, object, negative) = match rest {
            [aux, yet, to, word, object @ ..]
                if matches!(aux.text.as_str(), "has" | "have" | "had") && yet.text == "yet" && to.text == "to" =>
            {
                (word, object, true)
            }
            [aux, object @ .., word]
                if matches!(aux.text.as_str(), "has" | "have" | "had" | "left") && completion(&predicate_stem(&word.text)).is_some() =>
            {
                (word, object, false)
            }
            _ => {
                let skipped = rest
                    .iter()
                    .take_while(|t| matches!(t.text.as_str(), "did" | "does" | "has" | "have" | "had" | "not" | "never"))
                    .count();
                let (word, object) = rest[skipped..].split_first()?;
                let negative = rest[..skipped].iter().any(|t| matches!(t.text.as_str(), "not" | "never"));
                (word, object, negative)
            }
        };
        (actor, object, word, negative)
    };
    if !simple_role(object) || matches!(word.text.as_str(), "no" | "none" | "unknown") {
        return None;
    }
    let actor = normalized(text, actor);
    let object_words = normalized(text, object);
    if object_words.is_empty() {
        return None;
    }
    let scope = scope_words(text, introduction, &[], qualifier);
    if !negative && !actor.is_empty() {
        if let Some(q) = quantity::quantity(text, object, 0) {
            if q.to < object.len() && !q.unit.is_empty() {
                return Some(Claim {
                    slot: Slot::ActionCount {
                        actor,
                        object: normalized(text, &object[q.to..]),
                        predicate: predicate_stem(&word.text),
                    },
                    scope,
                    value: Value::Amount(q),
                });
            }
        }
    }
    Some(Claim {
        slot: Slot::Action {
            actor,
            object: object_words,
        },
        scope,
        value: predicate(&word.text, negative),
    })
}

pub(super) fn claims(text: &str, tokens: &[FtsToken], introduction: &[String], normalized: &[String]) -> [Option<Claim>; 2] {
    if proposition(normalized).is_none() {
        return [None, None];
    }
    [nominal(text, tokens, introduction), action(text, tokens, introduction)]
}
