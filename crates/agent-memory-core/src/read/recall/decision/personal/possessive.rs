//! Bind a first-person bearer before applying the existing attribute proof.

use super::{attribute, negative, nonfactual, noun, phrase_key, same, terms, words, Answer, Word};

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
            || !matches!(field.lower(), "brand" | "material")
            || !matches!(copula.lower(), "is" | "are" | "was" | "were")
            || !bearer.first().is_some_and(|w| matches!(w.lower(), "my" | "our"))
            || !noun(bearer)
            || bearer
                .iter()
                .any(|w| nonfactual(w.lower()) || negative(w.lower()) || super::preposition(w.lower()))
        {
            return None;
        }
        let bearer_text = bearer.iter().map(Word::lower).collect::<Vec<_>>().join(" ");
        let query = format!("What is the {} of {bearer_text}?", field.lower());
        Some(Self {
            field: field.lower(),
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
        let at = tokens.iter().position(|w| matches!(w.lower(), "is" | "are" | "was" | "were"))?;
        let (subject, state) = tokens.split_at(at);
        let [copula, reading @ ..] = state else {
            return None;
        };
        let direct = same(self.bearer, subject);
        let property_of = matches!(super::without_article(subject), [field, link, bearer @ ..]
            if field.lower() == self.field && link.lower() == "of" && same(self.bearer, bearer));
        let property_owned = matches!(subject, [prefix @ .., head, field]
            if field.lower() == self.field
                && prefix.iter().map(Word::lower).eq(self.bearer[..self.bearer.len() - 1].iter().map(Word::lower))
                && ["'s", "’s", "'", "’"].iter().any(|suffix| head.lower().strip_suffix(suffix).is_some_and(|h| h == self.bearer.last().unwrap().lower())));
        if !(property_of || property_owned || direct && self.field == "material") {
            return None;
        }
        let copula_matches = if direct {
            self.copula == copula.lower()
        } else {
            matches!((self.copula, copula.lower()), ("is" | "are", "is") | ("was" | "were", "was"))
        };
        if !copula_matches {
            return None;
        }
        if reading.first().is_some_and(|w| negative(w.lower())) {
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
        (noun(value) && !value.iter().any(|w| negative(w.lower()))).then(|| Answer::Value(phrase_key("", value)))
    }
}
