//! Bind a first-person bearer before applying the existing attribute proof.

use super::{attribute, negative, nonfactual, noun, same, terms, without_article, words, Answer, Word};

pub(super) struct Question<'a> {
    field: &'a str,
    copula: &'a str,
    bearer: &'a [Word<'a>],
    proof: attribute::Question,
}

impl<'a> Question<'a> {
    pub(super) fn parse(tokens: &'a [Word<'a>]) -> Option<Self> {
        let [ask, field, copula, bearer @ ..] = tokens else {
            return None;
        };
        if !matches!(ask.lower(), "what" | "which")
            || !(matches!(spelling(field.lower()), "brand" | "material")
                || spelling(field.lower()) == "color" && bearer.get(1).is_some_and(|w| preference(w).is_some()))
            || !matches!(copula.lower(), "is" | "are" | "was" | "were")
            || !bearer.first().is_some_and(|w| matches!(w.lower(), "my" | "our"))
            || bearer.len() <= 1 + usize::from(bearer.get(1).is_some_and(|w| preference(w).is_some()))
            || !noun(bearer)
            || bearer
                .iter()
                .any(|w| nonfactual(w.lower()) || negative(w.lower()) || super::preposition(w.lower()))
        {
            return None;
        }
        let bearer_text = bearer.iter().map(Word::lower).collect::<Vec<_>>().join(" ");
        let field = spelling(field.lower());
        let query = format!("What is the {field} of {bearer_text}?");
        Some(Self {
            field,
            copula: copula.lower(),
            bearer,
            proof: attribute::parse(&query, &terms(&query))?,
        })
    }

    pub(super) fn answer(&self, clause: &str) -> Option<Answer> {
        let tokens = words(clause)?;
        if tokens.iter().any(|w| nonfactual(w.lower())) {
            return None;
        }
        let at = tokens
            .iter()
            .position(|w| matches!(auxiliary(w), "is" | "are" | "was" | "were" | "has" | "have"))?;
        let (subject, state) = tokens.split_at(at);
        let [verb, reading @ ..] = state else {
            return None;
        };
        let copula = auxiliary(verb);
        let (denied, reading) = modifiers(reading, copula != verb.lower());
        if matches!(copula, "has" | "have") {
            let [been, rest @ ..] = reading else {
                return None;
            };
            if been.lower() != "been" || !matches!(self.copula, "is" | "are") {
                return None;
            }
            let (denied, rest) = modifiers(rest, denied);
            return self.preferred_value(subject, rest, denied);
        }
        let scalar_tense = matches!((self.copula, copula), ("is" | "are", "is") | ("was" | "were", "was"));
        if scalar_tense && self.property_scope(reading) {
            return self.value(subject, denied);
        }
        if scalar_tense {
            if let Some(answer) = self.preferred_value(subject, reading, denied) {
                return Some(answer);
            }
        }
        let direct = same(self.bearer, subject);
        if !(direct && self.field == "material" && self.copula == copula || scalar_tense && self.property_scope(subject)) {
            return None;
        }
        if denied {
            return Some(Answer::Denied);
        }
        self.proof.support(clause, &[], false)?;
        let value = if direct {
            match reading {
                [verb, link, value @ ..]
                    if matches!(
                        (verb.lower(), link.lower()),
                        ("made" | "constructed", "of" | "from") | ("composed", "of")
                    ) =>
                {
                    value
                }
                _ => return None,
            }
        } else {
            reading
        };
        self.value(value, false)
    }

    fn property_scope(&self, phrase: &[Word<'_>]) -> bool {
        let field = |w: &Word<'_>| spelling(w.lower()) == self.field;
        match without_article(phrase) {
            [name, link, bearer @ ..] if field(name) && link.lower() == "of" => same_topic(self.bearer, bearer),
            [prefix @ .., head, name] if field(name) => {
                let Some((required, modifiers)) = self.bearer.split_last() else {
                    return false;
                };
                same_topic(modifiers, prefix)
                    && ["'s", "’s", "'", "’"]
                        .iter()
                        .filter_map(|suffix| head.lower().strip_suffix(suffix))
                        .any(|base| spelling(base) == spelling(required.lower()))
            }
            _ => false,
        }
    }

    fn preferred_scope(&self, phrase: &[Word<'_>]) -> bool {
        let [owner, choice, topic @ ..] = self.bearer else {
            return false;
        };
        let [reporter, description @ ..] = phrase else {
            return false;
        };
        let (denied, description) = modifiers(description, false);
        let [stated_choice, field, rest @ ..] = description else {
            return false;
        };
        let scope = match rest {
            [a, b, scope @ ..]
                if matches!(self.copula, "is" | "are") && matches!((a.lower(), b.lower()), ("so", "far") | ("to", "date")) =>
            {
                scope
            }
            _ => rest,
        };
        let [link, object @ ..] = scope else {
            return false;
        };
        // The owner must report the choice. A property of an owned product
        // alone cannot establish that its owner prefers that property.
        !denied
            && reporter.lower() == owner.lower()
            && preference(choice).is_some_and(|p| Some(p) == preference(stated_choice))
            && spelling(field.lower()) == self.field
            && link.lower() == "for"
            && same_topic(
                topic,
                &object[usize::from(object.first().is_some_and(|w| w.lower() == owner.lower()))..],
            )
    }

    fn preferred_value(&self, subject: &[Word<'_>], reading: &[Word<'_>], denied: bool) -> Option<Answer> {
        if self.preferred_scope(reading) {
            self.value(subject, denied)
        } else if self.preferred_scope(subject) {
            self.value(reading, denied)
        } else {
            None
        }
    }

    fn value(&self, value: &[Word<'_>], denied: bool) -> Option<Answer> {
        if !noun(value)
            || value.iter().any(|w| {
                negative(w.lower())
                    || [
                        "none",
                        "pending",
                        "unconfirmed",
                        "unsure",
                        "tentative",
                        "provisional",
                        "unspecified",
                        "mentioned",
                        "recorded",
                        "listed",
                        "provided",
                        "available",
                        "unknown",
                        "omitted",
                        "discussed",
                    ]
                    .contains(&w.lower())
            })
        {
            return None;
        }
        let key = without_article(value)
            .iter()
            .map(|w| if self.field == "brand" { w.lower() } else { spelling(w.lower()) })
            .collect::<Vec<_>>()
            .join(" ");
        Some(if denied { Answer::Denied } else { Answer::Value(key) })
    }
}

fn auxiliary<'a>(word: &'a Word<'_>) -> &'a str {
    word.lower().trim_end_matches("n't").trim_end_matches("n’t")
}

fn modifiers<'a>(mut phrase: &'a [Word<'a>], mut denied: bool) -> (bool, &'a [Word<'a>]) {
    loop {
        phrase = match phrase {
            [word, rest @ ..] if matches!(word.lower(), "still" | "currently" | "always" | "consistently" | "long") => rest,
            [word, rest @ ..] if matches!(word.lower(), "not" | "never") => {
                denied = true;
                rest
            }
            [no, longer, rest @ ..] if no.lower() == "no" && longer.lower() == "longer" => {
                denied = true;
                rest
            }
            _ => return (denied, phrase),
        };
    }
}

fn spelling(word: &str) -> &str {
    match word {
        "colour" => "color",
        "favourite" => "favorite",
        "aluminium" => "aluminum",
        "fibreglass" => "fiberglass",
        "grey" => "gray",
        _ => word,
    }
}

fn preference<'a>(word: &'a Word<'_>) -> Option<&'a str> {
    let word = spelling(word.lower());
    matches!(word, "preferred" | "favorite").then_some(word)
}

fn same_topic(a: &[Word<'_>], b: &[Word<'_>]) -> bool {
    without_article(a)
        .iter()
        .flat_map(topic_words)
        .eq(without_article(b).iter().flat_map(topic_words))
}

fn topic_words<'a>(word: &'a Word<'_>) -> impl Iterator<Item = &'a str> {
    let word = word.lower();
    let compound = word
        .split('-')
        .all(|part| !part.is_empty() && part.chars().all(char::is_alphabetic));
    word.split(move |c| c == '-' && compound).map(spelling)
}

#[cfg(test)]
mod tests;
