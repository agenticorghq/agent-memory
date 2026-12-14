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

pub(super) struct Question {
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
        "weight" | "weights" | "heavy" | "weigh" | "weighs" | "weighed" => "weight",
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

fn reporting(word: &str) -> bool {
    matches!(
        fts::stem(word).as_str(),
        "record" | "report" | "list" | "note" | "state" | "specifi" | "document" | "mention" | "give" | "show"
    )
}

fn information_goal(word: &str) -> bool {
    matches!(
        fts::stem(word).as_str(),
        "know" | "learn" | "confirm" | "identifi" | "determin" | "find" | "check" | "look" | "seek"
    )
}

// A documentation verb can introduce a nominal property without supplying
// the property itself. Keep an explicit reporting actor as a constraint.
fn qualified_nominal(query: &str, phrase: &[FtsToken], mut scope: Vec<String>, topic: &HashSet<String>) -> Option<Question> {
    let first_link = phrase.iter().position(|t| preposition(&t.text)).unwrap_or(phrase.len());
    let possessive = phrase[..first_link]
        .windows(2)
        .rposition(|pair| pair[1].text == "s" && matches!(&query[pair[0].end..pair[1].start], "'" | "’"));
    let start = possessive.map_or(0, |i| i + 2);
    let head = phrase[start..].iter().position(|t| content(&t.text)).map(|i| i + start)?;
    if head > start
        && phrase[start..head].iter().any(|t| {
            !matches!(
                t.text.as_str(),
                "a" | "an" | "the" | "my" | "our" | "its" | "their" | "his" | "her" | "your"
            ) && !modifier(&t.text)
        })
    {
        return None;
    }
    let count = matches!(phrase[head].text.as_str(), "number" | "count") && phrase.get(head + 1).is_some_and(|t| t.text == "of");
    let slot_start = if count { head + 2 } else { head };
    let link = phrase
        .iter()
        .enumerate()
        .skip(slot_start + 1)
        .find(|(_, t)| preposition(&t.text))
        .map(|(i, _)| i);
    // A qualified request identifies the bearer of its property. Leave broad
    // actions and potentially chained relations on the ordinary path.
    if slot_start == phrase.len()
        || possessive.is_none() && link.is_none() && scope.is_empty()
        || phrase[slot_start..].iter().filter(|t| t.text == "of").count() > 1
        || phrase
            .iter()
            .any(|t| matches!(t.text.as_str(), "and" | "or" | "whose" | "which" | "where" | "when"))
    {
        return None;
    }
    scope.extend(query_terms(&phrase[..start], topic));
    if let Some(i) = link {
        scope.extend(query_terms(&phrase[i + 1..], topic));
    }
    let exact = phrase.iter().any(|t| matches!(t.text.as_str(), "exact" | "exactly"));
    let value = if count { Value::Count } else { Value::Open };
    finish(
        query_terms(&phrase[slot_start..link.unwrap_or(phrase.len())], topic),
        scope,
        value,
        exact,
    )
}

fn boundary(query: &str) -> Option<(usize, char)> {
    query.char_indices().rev().find(|&(i, mark)| {
        matches!(mark, '.' | '!' | '?' | '。' | '！' | '？') && query[i + mark.len_utf8()..].chars().next().is_some_and(char::is_whitespace)
    })
}

fn refers_back(tokens: &[FtsToken]) -> bool {
    let implicit = tokens.first().is_some_and(|t| t.text == "what") && tokens.iter().any(|t| reporting(&t.text));
    let pronoun = tokens.iter().any(|t| matches!(t.text.as_str(), "it" | "that" | "this"));
    (implicit || pronoun)
        && tokens.iter().any(|t| auxiliary(&t.text))
        && tokens
            .iter()
            .all(|t| STOP.contains(&t.text.as_str()) || modifier(&t.text) || reporting(&t.text) || information_goal(&t.text))
}

fn stated_property(statement: &[FtsToken]) -> Option<&[FtsToken]> {
    let first_person = |t: &FtsToken| matches!(t.text.as_str(), "i" | "we");
    if statement.first().is_some_and(first_person) {
        let prefix = statement.iter().take(6);
        let goal = prefix
            .clone()
            .position(|t| matches!(t.text.as_str(), "need" | "want") || information_goal(&t.text))?;
        if !statement[1..goal]
            .iter()
            .all(|t| STOP.contains(&t.text.as_str()) || matches!(t.text.as_str(), "m" | "re" | "d" | "trying"))
        {
            return None;
        }
        let mut phrase = &statement[goal + 1..];
        if phrase.first().is_some_and(|t| t.text == "to") {
            if !phrase.get(1).is_some_and(|t| information_goal(&t.text)) {
                return None;
            }
            phrase = &phrase[2..];
        }
        if phrase.first().is_some_and(|t| t.text == "for") && information_goal(&statement[goal].text) {
            phrase = &phrase[1..];
        }
        return Some(phrase);
    }
    let link = statement
        .windows(2)
        .position(|pair| copula(&pair[0].text) && pair[1].text == "what")?;
    let tail = &statement[link + 2..];
    (tail.first().is_some_and(first_person) && tail.iter().any(|t| information_goal(&t.text))).then_some(&statement[..link])
}

pub(super) fn parse(query: &str, topic: &HashSet<String>) -> Option<Question> {
    let query = query.trim_end();
    let end = query.strip_suffix(['?', '？', '.'])?.len();
    if let Some((i, mark)) = boundary(&query[..end]) {
        let question = query[i + mark.len_utf8()..].trim_start();
        if let Some(parsed) = parse_question(question, topic) {
            return Some(parsed);
        }
        let followup = fts::unicode61(question);
        if matches!(mark, '.' | '!' | '。' | '！') && refers_back(&followup) {
            let context = &query[..i];
            let start = boundary(context).map_or(0, |(j, mark)| j + mark.len_utf8());
            let statement = &context[start..];
            let tokens = fts::unicode61(statement);
            if tokens.len() <= 64 {
                let mut parsed = qualified_nominal(statement, stated_property(&tokens)?, Vec::new(), topic)?;
                parsed.exact |= followup.iter().any(|t| matches!(t.text.as_str(), "exact" | "exactly"));
                return Some(parsed);
            }
        }
    }
    parse_question(query, topic)
}

fn parse_question(query: &str, topic: &HashSet<String>) -> Option<Question> {
    let tokens = fts::unicode61(query);
    if tokens.len() > 64 {
        return None;
    }
    let wh = tokens
        .iter()
        .position(|t| matches!(t.text.as_str(), "what" | "which" | "who" | "how"));
    if wh.is_none() && tokens.first().is_some_and(|t| matches!(t.text.as_str(), "do" | "does" | "did")) {
        // A yes/no question about recorded information can still name a
        // property, for example "Do the records give the flask's capacity?"
        let verb = tokens[1..].iter().rposition(|t| reporting(&t.text))? + 1;
        if tokens[1..verb].iter().any(|t| matches!(t.text.as_str(), "not" | "never")) {
            return None;
        }
        let mut scope = query_terms(&tokens[1..verb], topic);
        scope.retain(|term| !reporting(term));
        return qualified_nominal(query, &tokens[verb + 1..], scope, topic);
    }
    let wh = wh?;
    if !tokens[..wh].iter().all(|t| STOP.contains(&t.text.as_str()))
        || tokens[wh + 1..]
            .iter()
            .any(|t| matches!(t.text.as_str(), "or" | "whose" | "where" | "which" | "who" | "when"))
    {
        return None;
    }
    if tokens[wh].text == "what" {
        let tail = &tokens[wh + 1..];
        if let Some(aux) = tail
            .iter()
            .take_while(|t| auxiliary(&t.text) || modifier(&t.text))
            .position(|t| auxiliary(&t.text))
        {
            if let Some(as_word) = tail[aux + 1..].iter().position(|t| t.text == "as").map(|i| aux + i + 1) {
                if as_word > aux + 1 && reporting(&tail[as_word - 1].text) {
                    let mut scope = query_terms(&tail[aux + 1..as_word - 1], topic);
                    scope.retain(|term| !reporting(term));
                    let mut parsed = qualified_nominal(query, &tail[as_word + 1..], scope, topic)?;
                    parsed.exact |= tail[..as_word].iter().any(|t| matches!(t.text.as_str(), "exact" | "exactly"));
                    return Some(parsed);
                }
            }
        }
    }
    if tokens.iter().filter(|t| t.text == "of").count() > 1 {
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
            "wide" | "tall" | "heavy" if aux == Some(1) => {
                value = Value::Count;
                (&body[..1], &body[2..])
            }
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

    fn fits(&self, q: &Question, names: &[String]) -> bool {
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
            is_head && descriptors.iter().all(|term| local.contains(term)) && self.scope_near(i, q, names) && self.value_near(i, q)
        })
    }

    fn scope_near(&self, property: usize, q: &Question, names: &[String]) -> bool {
        if q.scope.is_empty() && names.is_empty() {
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
        let clause = &self.text[self.tokens[start].start..self.tokens[end - 1].end];
        (names.is_empty() || names.iter().any(|name| super::query_names_subject(clause, name)))
            && q.scope.iter().all(|term| self.words[start..end].contains(term))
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
        // Measurements are often postpositive ("three metres wide").
        // Accept an amount right before the unit but never infer it from
        // another number elsewhere in the record.
        if q.value == Value::Count && matches!(raw_property, "wide" | "tall" | "heavy") && property >= 2 {
            let at = property - 2;
            if number(self.raw(at))
                && self.candidate(at, q)
                && self.affirmative(at, property)
                && self.units(
                    at,
                    &[
                        "metre", "meter", "metr", "cm", "mm", "km", "inch", "feet", "foot", "yard", "pound", "lb", "kg", "gram", "kilogram",
                    ],
                )
            {
                return true;
            }
        }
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

impl Question {
    pub(super) fn support<'a>(&self, row: &'a str, names: &[String], linked: bool) -> Option<&'a str> {
        // A single, directly linked assertion can omit its subject. Neither
        // another sentence in a gist nor the author of a quote can confer
        // ownership on an otherwise unrelated observation.
        let implicit = linked && observations(row).take(2).count() == 1;
        observations(row).find(|text| {
            let tokens = fts::unicode61(text);
            let words = tokens.iter().map(|t| normalize(&t.text, fts::stem(&t.text))).collect();
            let mentioned = names.iter().any(|name| super::query_names_subject(text, name));
            let bound = if names.is_empty() || mentioned {
                true
            } else {
                (implicit || tokens.first().is_some_and(|t| matches!(t.text.as_str(), "i" | "my" | "our")))
                    && !tokens
                        .windows(2)
                        .any(|p| p[1].text == "s" && matches!(&text[p[0].end..p[1].start], "'" | "’"))
            };
            bound && Observation { text, tokens, words }.fits(self, if mentioned { names } else { &[] })
        })
    }
}

#[cfg(test)]
pub(super) fn supported<'a>(query: &str, topic: &HashSet<String>, rows: impl Iterator<Item = &'a str>) -> Option<Vec<usize>> {
    let question = parse(query, topic)?;
    Some(
        rows.enumerate()
            .filter_map(|(i, row)| question.support(row, &[], true).map(|_| i))
            .collect(),
    )
}

#[cfg(test)]
fn missing<'a>(query: &str, topic: &HashSet<String>, rows: impl Iterator<Item = &'a str>) -> bool {
    supported(query, topic, rows).is_some_and(|rows| rows.is_empty())
}

#[cfg(test)]
mod tests;
