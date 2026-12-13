//! Recognize bounded, single-observation property questions in English.
//! Subject resolution and the eligibility of each observation belong to the caller.

use super::{fts, HashSet};
use crate::model::feedback::STOP;
use fts::FtsToken;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Value {
    Open,
    Person,
    Count,
    Money,
    Duration,
}

struct Question {
    property: Vec<String>,
    scope: Vec<String>,
    value: Value,
    exact: bool,
}

fn auxiliary(word: &str) -> bool {
    matches!(
        word,
        "is" | "was" | "are" | "were" | "do" | "does" | "did" | "has" | "have" | "had" | "can" | "could" | "will" | "would" | "should"
    )
}

fn preposition(word: &str) -> bool {
    matches!(
        word,
        "of" | "at" | "on" | "in" | "for" | "from" | "by" | "about" | "under" | "with" | "to" | "per"
    )
}

fn copula(word: &str) -> bool {
    matches!(word, "is" | "are" | "am" | "was" | "were" | "be" | "been" | "being")
}

fn modifier(word: &str) -> bool {
    matches!(
        word,
        "actual" | "actually" | "exact" | "exactly" | "specific" | "specifically" | "currently" | "current" | "now"
    )
}

// Common lexical equivalents for property names and their predicative forms. Match
// whole tokens, so that a property alias cannot satisfy a different compound slot.
fn normalize(word: &str, stem: String) -> String {
    let equivalent = match word {
        "price" | "prices" | "cost" | "costs" | "costing" => "price",
        "colour" | "colours" | "color" | "colors" | "hue" | "hues" => "color",
        "length" | "lengths" | "long" => "length",
        "width" | "widths" | "wide" => "width",
        "height" | "heights" | "tall" => "height",
        "weight" | "weights" | "weigh" | "weighs" | "weighed" => "weight",
        "duration" | "durations" | "last" | "lasts" | "lasted" | "take" | "takes" | "took" => "duration",
        "pay" | "pays" | "paid" | "paying" | "spend" | "spends" | "spent" => "pay",
        "buy" | "buys" | "bought" | "purchase" | "purchased" | "purchases" => "buy",
        "author" | "authors" | "authored" | "write" | "writes" | "written" | "wrote" => "author",
        "name" | "names" | "named" | "called" => "name",
        "warranty" | "warranties" | "guarantee" | "guarantees" | "guaranteed" => "warranti",
        _ => return stem,
    };
    equivalent.into()
}

fn content(word: &str) -> bool {
    (word.len() > 1 || number(word)) && !STOP.contains(&word) && !preposition(word) && !auxiliary(word) && !modifier(word)
}

fn query_terms(tokens: &[FtsToken], topic: &HashSet<String>) -> Vec<String> {
    let mut terms = Vec::new();
    for t in tokens.iter().filter(|t| content(&t.text)) {
        let stem = fts::stem(&t.text);
        if topic.contains(&stem) || (t.text.len() == 1 && number(&t.text)) {
            let word = normalize(&t.text, stem);
            if !terms.contains(&word) {
                terms.push(word);
            }
        }
    }
    terms
}

fn parse(query: &str, topic: &HashSet<String>) -> Option<Question> {
    let query = query.trim_end();
    if !query.ends_with(['?', '？', '.']) {
        return None;
    }
    let tokens = fts::unicode61(query);
    let wh = tokens
        .iter()
        .position(|t| matches!(t.text.as_str(), "what" | "which" | "who" | "how"))?;
    if tokens.len() > 64
        || !tokens[..wh].iter().all(|t| STOP.contains(&t.text.as_str()))
        || tokens[wh + 1..]
            .iter()
            .any(|t| matches!(t.text.as_str(), "or" | "whose" | "where" | "which" | "who" | "when"))
        || tokens.iter().filter(|t| t.text == "of").count() > 1
    {
        return None;
    }
    let exact = tokens.iter().any(|t| matches!(t.text.as_str(), "exact" | "exactly"));
    let wh_word = tokens[wh].text.as_str();
    let body = &tokens[wh + 1..];
    let (first, rest) = body.split_first()?;
    let aux = body.iter().position(|t| auxiliary(&t.text));
    let mut value = Value::Open;

    let (slot, scope) = match wh_word {
        "how" => match first.text.as_str() {
            "many" => {
                let aux = aux.filter(|i| *i > 1)?;
                value = Value::Count;
                (&body[1..aux], &body[aux + 1..])
            }
            "much" | "long" if aux == Some(1) => {
                // The event describes what is being measured. The value is supplied
                // by a unit or currency, even when the question has no slot noun.
                value = if first.text == "long" { Value::Duration } else { Value::Money };
                let event = &body[2..];
                let relation = event
                    .iter()
                    .position(|t| match (value, normalize(&t.text, fts::stem(&t.text)).as_str()) {
                        (Value::Duration, "duration") | (Value::Money, "pay" | "price") => true,
                        _ => false,
                    })?;
                let mut scope = query_terms(&event[..relation], topic);
                scope.extend(query_terms(&event[relation + 1..], topic));
                return finish(query_terms(&event[relation..relation + 1], topic), scope, value, exact);
            }
            _ => return None,
        },
        "who" if normalize(&first.text, fts::stem(&first.text)) == "author" => {
            value = Value::Person;
            (&body[..1], rest)
        }
        "what" | "which" => {
            let aux = aux?;
            if aux == 0 || body[..aux].iter().all(|t| modifier(&t.text)) {
                let tail = &body[aux + 1..];
                // The last possessive divides "Tess's camera's color" into a
                // referent and a property. Apostrophes are available in offsets.
                let first_link = tail.iter().position(|t| preposition(&t.text));
                let nominal = first_link.map_or(tail, |i| &tail[..i]);
                let possessive = nominal
                    .windows(2)
                    .rposition(|pair| pair[1].text == "s" && matches!(&query[pair[0].end..pair[1].start], "'" | "’"));
                let start = possessive.map_or(0, |i| i + 2);
                let link = tail
                    .iter()
                    .enumerate()
                    .skip(start + 1)
                    .find(|(_, t)| preposition(&t.text))
                    .map(|(i, _)| i);
                let end = link.unwrap_or(tail.len());
                if possessive.is_none() && !copula(&body[aux].text) {
                    // A small class of verbal properties can supply their own
                    // requested slot. An arbitrary action question stays on the
                    // ordinary path because its object type is unknown here.
                    let relation = tail
                        .iter()
                        .position(|t| matches!(normalize(&t.text, fts::stem(&t.text)).as_str(), "pay" | "price" | "author"))?;
                    (&tail[relation..relation + 1], &tail[relation + 1..])
                } else if start > 0 {
                    if let Some(i) = link {
                        // Both the possessive and the trailing phrase constrain
                        // the observation, for example camera's warranty in winter.
                        let mut scope = query_terms(&tail[..start], topic);
                        scope.extend(query_terms(&tail[i + 1..], topic));
                        return finish(query_terms(&tail[start..end], topic), scope, value, exact);
                    }
                    (&tail[start..end], &tail[..start])
                } else {
                    if link.is_none()
                        && (!tail
                            .first()
                            .is_some_and(|t| matches!(t.text.as_str(), "the" | "its" | "his" | "her" | "their" | "your" | "our" | "my"))
                            || tail.iter().any(|t| matches!(t.text.as_str(), "that" | "and")))
                    {
                        return None;
                    }
                    (&tail[..end], tail.get(end + 1..).unwrap_or_default())
                }
            } else {
                // Bare class choices such as "which route did we take" need
                // no literal mention of the requested answer class in the fact.
                let slot = &body[..aux];
                let tail = &body[aux + 1..];
                let scoped = wh_word == "what"
                    && tail
                        .iter()
                        .any(|t| matches!(t.text.as_str(), "for" | "of" | "per" | "under" | "with"));
                let typed = copula(&body[aux].text) && slot.first().is_some_and(|t| matches!(t.text.as_str(), "kind" | "type" | "sort"));
                if !scoped
                    && !typed
                    && !query_terms(slot, topic).iter().any(|t| {
                        matches!(
                            t.as_str(),
                            "price" | "color" | "length" | "width" | "height" | "weight" | "duration"
                        )
                    })
                {
                    return None;
                }
                (slot, tail)
            }
        }
        _ => return None,
    };
    let mut slot = query_terms(slot, topic);
    if slot.first().is_some_and(|word| matches!(word.as_str(), "type" | "kind" | "sort")) {
        slot.remove(0);
    }
    let mut scope = query_terms(scope, topic);
    scope.retain(|word| {
        !matches!(
            word.as_str(),
            "get" | "receiv" | "record" | "list" | "specifi" | "document" | "state" | "say"
        )
    });
    finish(slot, scope, value, exact)
}

fn finish(property: Vec<String>, mut scope: Vec<String>, mut value: Value, exact: bool) -> Option<Question> {
    if property.is_empty() && (value == Value::Open || scope.is_empty()) || property.len() > 4 || scope.len() > 6 {
        return None;
    }
    if value == Value::Open {
        value = match property.last().map(String::as_str) {
            Some("price" | "pay") => Value::Money,
            Some("duration") => Value::Duration,
            _ => Value::Open,
        };
    }
    scope.retain(|word| !property.contains(word));
    Some(Question {
        property,
        scope,
        value,
        exact,
    })
}

struct Observation<'a> {
    text: &'a str,
    tokens: Vec<FtsToken>,
    words: Vec<String>,
}

impl Observation<'_> {
    fn raw(&self, i: usize) -> &str {
        &self.tokens[i].text
    }

    fn gap(&self, i: usize) -> &str {
        let end = self.tokens.get(i + 1).map_or(self.text.len(), |t| t.start);
        &self.text[self.tokens[i].end..end]
    }

    fn candidate(&self, i: usize, q: &Question) -> bool {
        let raw = self.raw(i);
        if !content(raw) || q.scope.contains(&self.words[i]) || q.property.contains(&self.words[i]) {
            return false;
        }
        if q.exact && number(raw) && self.imprecise(i) {
            return false;
        }
        match q.value {
            Value::Open | Value::Person => {
                (q.value != Value::Person || !number(raw))
                    && !approximate(raw)
                    && !matches!(
                        raw,
                        "unknown"
                            | "undetermined"
                            | "unavailable"
                            | "pending"
                            | "missing"
                            | "unspecified"
                            | "unconfirmed"
                            | "none"
                            | "available"
                            | "mentioned"
                            | "discussed"
                            | "reported"
                            | "recorded"
                            | "listed"
                            | "asked"
                            | "requested"
                            | "required"
                    )
            }
            Value::Count | Value::Money | Value::Duration => {
                if !number(raw) {
                    return raw == "free" && q.value == Value::Money;
                }
                match q.value {
                    Value::Count => true,
                    Value::Money => {
                        let start = i.checked_sub(1).map_or(0, |i| self.tokens[i].end);
                        let end = self.tokens.get(i + 1).map_or(self.text.len(), |t| t.start);
                        let amount_only = q.property.last().is_some_and(|word| word == "price")
                            && (self.gap(i).contains(',') || self.tokens.get(i + 1).is_none_or(|t| !content(&t.text) || number(&t.text)));
                        amount_only
                            || self.text[start..end].contains(['$', '£', '€', '¥'])
                            || self.units(i, &["dollar", "pound", "euro", "yen", "cent", "usd", "eur", "gbp", "jpy"])
                    }
                    Value::Duration => self.units(i, &["second", "minute", "hour", "day", "week", "month", "year", "decad"]),
                    Value::Open | Value::Person => unreachable!(),
                }
            }
        }
    }

    fn units(&self, i: usize, units: &[&str]) -> bool {
        // Compound amounts such as "one hundred dollars" and decimal amounts
        // may put more than one numeric token before the unit.
        self.tokens[i + 1..]
            .iter()
            .find(|t| !number(&t.text))
            .is_some_and(|t| units.contains(&fts::stem(&t.text).as_str()))
    }

    fn imprecise(&self, i: usize) -> bool {
        let prefix = &self.tokens[i.saturating_sub(3)..i];
        let bound = prefix.iter().any(|t| approximate(&t.text))
            || prefix.windows(2).any(|p| {
                matches!(
                    (p[0].text.as_str(), p[1].text.as_str()),
                    ("at", "least" | "most") | ("up", "to") | ("more" | "less", "than")
                )
            });
        let range_after = self.tokens.get(i + 1).is_some_and(|t| {
            number(&t.text) && self.gap(i).contains(['-', '–', '—'])
                || matches!(t.text.as_str(), "to" | "or") && self.tokens.get(i + 2).is_some_and(|t| number(&t.text))
        });
        let range_before = i.checked_sub(1).is_some_and(|j| {
            number(self.raw(j)) && self.gap(j).contains(['-', '–', '—'])
                || j > 0 && matches!(self.raw(j), "to" | "or") && number(self.raw(j - 1))
        });
        bound || range_after || range_before
    }

    fn fits(&self, q: &Question) -> bool {
        if self.tokens.first().is_none_or(|t| {
            matches!(
                t.text.as_str(),
                "what" | "which" | "who" | "how" | "where" | "when" | "why" | "whether" | "if"
            )
        }) || self.tokens.windows(2).any(|pair| {
            matches!(pair[0].text.as_str(), "asked" | "wondered" | "question")
                && matches!(pair[1].text.as_str(), "what" | "which" | "who" | "how" | "where" | "when")
        }) || !q.scope.iter().all(|term| self.words.contains(term))
        {
            return false;
        }
        let Some((head, descriptors)) = q.property.split_last() else {
            return false;
        };
        self.words.iter().enumerate().any(|(i, term)| {
            let is_head = term == head || (head == "pay" && term == "buy");
            // Compounds such as "account name" and "preferred contact" keep
            // their modifiers local to the head rather than pooling row words.
            let local = &self.words[i.saturating_sub(3)..(i + 4).min(self.words.len())];
            is_head && descriptors.iter().all(|term| local.contains(term)) && self.scope_near(i, q) && self.value_near(i, q)
        })
    }

    fn scope_near(&self, property: usize, q: &Question) -> bool {
        if q.scope.is_empty() {
            return true;
        }
        let cut = |i: usize| {
            let raw = self.raw(i);
            raw == "but"
                || raw == "and"
                    && i > 0
                    && (self.gap(i - 1).contains(',')
                        || (self.tokens[..i].iter().any(|t| auxiliary(&t.text))
                            && (i + 1..(i + 5).min(self.tokens.len()))
                                .any(|j| self.raw(j) == "s" && self.gap(j - 1).contains(['\'', '’']))))
        };
        let start = (0..property).rev().find(|&i| cut(i)).map_or(0, |i| i + 1);
        let end = (property + 1..self.tokens.len()).find(|&i| cut(i)).unwrap_or(self.tokens.len());
        q.scope.iter().all(|term| self.words[start..end].contains(term))
    }

    fn affirmative(&self, before: usize, after: usize) -> bool {
        !self.tokens[before.saturating_sub(4)..after].iter().any(|t| {
            matches!(
                t.text.as_str(),
                "not" | "no" | "never" | "without" | "neither" | "cannot" | "isn" | "wasn" | "didn" | "doesn" | "don"
            )
        })
    }

    fn value_near(&self, property: usize, q: &Question) -> bool {
        let raw_property = self.raw(property);
        let mut cue = q.value != Value::Person && (self.gap(property).contains([':', '=']) || predicative(raw_property));
        let mut seen_extra = false;
        for i in property + 1..(property + 9).min(self.tokens.len()) {
            let raw = self.raw(i);
            let next = self.tokens.get(i + 1).map(|t| t.text.as_str());
            if q.value == Value::Person && raw == "by" {
                cue = true;
                continue;
            }
            if q.value != Value::Person
                && (copula(raw)
                    || matches!(raw, "equals" | "lasts" | "lasted" | "covers" | "requires" | "costs" | "at" | "as")
                    || matches!(raw, "set" | "listed" | "recorded" | "reported" | "given") && matches!(next, Some("to" | "as" | "at"))
                    || self.gap(i).contains([':', '=']))
            {
                cue = true;
                continue;
            }
            if !content(raw)
                || self.gap(i).contains(['\'', '’'])
                || approximate(raw)
                || q.scope.contains(&self.words[i])
                || q.property.contains(&self.words[i])
            {
                continue;
            }
            if (cue || !seen_extra && number(raw) && q.value != Value::Person) && self.candidate(i, q) && self.affirmative(property, i) {
                return true;
            }
            seen_extra = true;
            if q.value == Value::Open || cue {
                break;
            }
        }
        if seen_extra && q.value == Value::Open {
            return false;
        }
        let start = property.saturating_sub(8);
        let previous = (start..property)
            .rev()
            .find(|&i| content(self.raw(i)) && !q.property.contains(&self.words[i]));
        previous.is_some_and(|i| {
            self.candidate(i, q)
                && self.affirmative(i, property)
                && (number(self.raw(i))
                    || matches!(raw_property, "wrote" | "writes" | "authored")
                    || (i + 1..property).any(|j| copula(self.raw(j)))
                    || (start..i).rev().take(3).any(|j| {
                        matches!(
                            self.raw(j),
                            "has" | "had" | "have" | "with" | "uses" | "used" | "contains" | "includes"
                        )
                    }))
        })
    }
}

fn predicative(word: &str) -> bool {
    matches!(
        word,
        "cost"
            | "costs"
            | "costing"
            | "paid"
            | "pay"
            | "pays"
            | "spent"
            | "spend"
            | "spends"
            | "weighs"
            | "weighed"
            | "named"
            | "called"
            | "authored"
            | "written"
            | "lasts"
            | "lasted"
            | "takes"
            | "took"
            | "take"
            | "bought"
            | "purchased"
    )
}

fn approximate(word: &str) -> bool {
    matches!(word, "about" | "approximately" | "roughly" | "around" | "nearly" | "between")
}

fn number(word: &str) -> bool {
    (!word.is_empty() && word.as_bytes().iter().all(u8::is_ascii_digit))
        || matches!(
            word,
            "zero"
                | "one"
                | "two"
                | "three"
                | "four"
                | "five"
                | "six"
                | "seven"
                | "eight"
                | "nine"
                | "ten"
                | "eleven"
                | "twelve"
                | "thirteen"
                | "fourteen"
                | "fifteen"
                | "sixteen"
                | "seventeen"
                | "eighteen"
                | "nineteen"
                | "twenty"
                | "thirty"
                | "forty"
                | "fifty"
                | "sixty"
                | "seventy"
                | "eighty"
                | "ninety"
                | "hundred"
                | "thousand"
                | "million"
                | "billion"
        )
}

fn observations(mut row: &str) -> impl Iterator<Item = &str> {
    // Keep decimal values and version strings together. A question fragment
    // cannot supply its own answer, even when it repeats the requested slot.
    std::iter::from_fn(move || {
        while !row.is_empty() {
            let boundary = row.char_indices().find(|&(i, c)| {
                matches!(c, '?' | '？' | '!' | '！' | '。' | ';' | '\n')
                    || c == '.' && row[i + 1..].chars().next().is_none_or(char::is_whitespace)
            });
            let Some((i, mark)) = boundary else {
                return Some(std::mem::take(&mut row));
            };
            let fragment = &row[..i];
            row = &row[i + mark.len_utf8()..];
            if !matches!(mark, '?' | '？') {
                return Some(fragment);
            }
        }
        None
    })
}

/// Returns the positions of observations supporting a recognized property, or
/// `None` when the query should stay on the ordinary retrieval path.
pub(super) fn supported<'a>(query: &str, topic: &HashSet<String>, rows: impl Iterator<Item = &'a str>) -> Option<Vec<usize>> {
    let question = parse(query, topic)?;
    Some(
        rows.enumerate()
            .filter_map(|(i, row)| {
                let supported = observations(row).any(|text| {
                    let tokens = fts::unicode61(text);
                    let words = tokens.iter().map(|t| normalize(&t.text, fts::stem(&t.text))).collect();
                    Observation { text, tokens, words }.fits(&question)
                });
                supported.then_some(i)
            })
            .collect(),
    )
}

#[cfg(test)]
fn missing<'a>(query: &str, topic: &HashSet<String>, rows: impl Iterator<Item = &'a str>) -> bool {
    supported(query, topic, rows).is_some_and(|rows| rows.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(query: &str, topic_without: &[&str], rows: &[&str]) -> Option<Vec<usize>> {
        let mut topic = super::super::terms(query);
        for name in topic_without {
            for stem in fts::terms(name) {
                topic.remove(&stem);
            }
        }
        supported(query, &topic, rows.iter().copied())
    }

    #[test]
    fn same_observation_must_supply_the_slot_and_its_referent() {
        let query = "What is the operating voltage of Nora’s desk lamp?";
        let rows = [
            "Nora's desk lamp has an adjustable arm.",
            "The sound mixer has an operating voltage of 24 volts.",
            "Nora's desk lamp is adjustable. The ceiling light's operating voltage is 120 volts.",
            "Nora's desk lamp is adjustable, and the ceiling light's operating voltage is 120 volts.",
            "Operating voltage for Nora's desk lamp: 12 volts.",
        ];
        assert_eq!(ask(query, &["Nora"], &rows), Some(vec![4]));
        assert_eq!(ask(query, &["Nora"], &rows[..4]), Some(vec![]));
    }

    #[test]
    fn recognizes_possessives_lexical_equivalents_and_intervening_words() {
        assert_eq!(
            ask(
                "Can you tell me what exactly was Vera’s bike frame color?",
                &["Vera"],
                &["Vera's bike frame colour was listed as indigo."],
            ),
            Some(vec![0])
        );
        assert_eq!(
            ask(
                "What is the seal material on Hazel's flask?",
                &["Hazel"],
                &["Hazel's flask seal material is silicone.", "The flask is steel."],
            ),
            Some(vec![0])
        );
        assert_eq!(
            ask(
                "What kind of clasp is on the satchel?",
                &[],
                &["The satchel uses a magnetic clasp."],
            ),
            Some(vec![0])
        );
    }

    #[test]
    fn requires_a_value_even_when_the_property_is_repeated() {
        let query = "What is the finish of the display cabinet?";
        let rows = [
            "What is the finish of the display cabinet?",
            "Lina asked what the finish of the display cabinet is",
            "The finish of the display cabinet was recorded.",
            "The display cabinet's finish is not matte.",
            "The display cabinet's finish is matte, not gloss.",
            "The doors close smoothly. The finish of the display cabinet is satin.",
        ];
        assert_eq!(ask(query, &[], &rows), Some(vec![4, 5]));
        assert!(missing(query, &super::super::terms(query), rows[..4].iter().copied()));
    }

    #[test]
    fn counts_require_a_number_on_the_requested_items() {
        let query = "How many trays does Hilda's kiln hold?";
        let rows = [
            "Hilda's kiln holds trays on several shelves.",
            "Hilda's kiln was built in 2024 and holds trays on shelves.",
            "Hilda's kiln holds 4 trays.",
            "Hilda's kiln holds seven trays.",
        ];
        assert_eq!(ask(query, &["Hilda"], &rows), Some(vec![2, 3]));
        assert_eq!(
            ask(
                "How many trays exactly does the kiln hold?",
                &[],
                &["The kiln holds around 10 trays.", "The kiln holds 8–12 trays."]
            ),
            Some(vec![])
        );
    }

    #[test]
    fn binds_verbal_price_and_duration_to_the_event() {
        let query = "How much did Reed spend on the stapler?";
        let rows = [
            "Reed bought the stapler on June 17.",
            "Reed paid for the stapler with the same card as the $8 charger.",
            "Reed purchased the stapler for $8.50.",
            "Reed paid nine dollars for the stapler.",
        ];
        assert_eq!(ask(query, &["Reed"], &rows), Some(vec![2, 3]));
        let query = "How long did the gasket installation take?";
        let rows = [
            "Gasket installation took place at noon.",
            "Gasket installation began at 2; 3 hours later the testing was over.",
            "Gasket installation took roughly 2 hours.",
        ];
        assert_eq!(ask(query, &[], &rows), Some(vec![2]));
    }

    #[test]
    fn binds_person_answers_to_active_or_passive_author_relations() {
        assert_eq!(
            ask(
                "Who authored the hiking leaflet?",
                &[],
                &[
                    "The hiking leaflet was written in 2018.",
                    "Yvonne wrote the hiking leaflet.",
                    "The hiking leaflet was written by Yvonne.",
                ],
            ),
            Some(vec![1, 2])
        );
    }

    #[test]
    fn lets_other_retrieval_paths_handle_broad_choices_and_multi_hop_questions() {
        for query in [
            "Which station did we visit on Monday?",
            "What is the name of the owner of Sophia's guesthouse?",
            "What neighborhood is the library where Ruth works in?",
            "¿Cuál es la dirección de la tienda?",
            "List everything about the equipment.",
        ] {
            assert_eq!(ask(query, &[], &["The excursion ended in Bath"]), None, "{query}");
        }
    }
}
