//! Recognize bounded, single-observation property questions in English.
//! Subject resolution and the eligibility of each observation belong to the caller.

use super::{fts, HashSet};
use crate::model::feedback::STOP;
use fts::FtsToken;

mod action;
mod field;
mod observation;
mod units;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Value {
    Open,
    Material,
    Person,
    Count,
    Money,
    Duration,
    Distance,
    Mass,
    Amount,
    Temperature,
    Voltage,
    Frequency,
    Power,
    Year,
    Calendar,
    Completion,
}

pub(super) struct Question {
    property: Vec<String>,
    scope: Vec<String>,
    count_action: Option<String>,
    value: Value,
    exact: bool,
    action: bool,
    actor: Vec<String>,
    object: Vec<String>,
    passive: bool,
    owner: bool,
    agentive: bool,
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
        "charge" | "charges" | "charged" | "charging" => "charge",
        "quote" | "quotes" | "quoted" | "quoting" => "quote",
        "colour" | "colours" | "color" | "colors" | "hue" | "hues" => "color",
        "length" | "lengths" | "long" => "length",
        "width" | "widths" | "wide" => "width",
        "height" | "heights" | "tall" | "high" => "height",
        "depth" | "depths" | "deep" => "depth",
        "weight" | "weights" | "heavy" | "weigh" | "weighs" | "weighed" => "weight",
        "duration" | "durations" | "runtime" | "last" | "lasts" | "lasted" | "take" | "takes" | "took" => "duration",
        "pay" | "pays" | "paid" | "paying" | "spend" | "spends" | "spent" => "pay",
        "buy" | "buys" | "bought" | "purchase" | "purchased" | "purchases" => "buy",
        "sell" | "sells" | "sold" => "sell",
        "lend" | "lends" | "lent" => "lend",
        "author" | "authors" | "authored" | "write" | "writes" | "written" | "wrote" => "author",
        "name" | "names" | "named" | "called" => "name",
        "build" | "builds" | "built" => "build",
        "make" | "makes" | "made" => "make",
        "send" | "sends" | "sent" => "send",
        "hold" | "holds" | "held" => "hold",
        "went" | "go" => "go",
        "happen" | "happened" | "occur" | "occurred" => "occur",
        "give" | "gives" | "gave" | "given" => "give",
        "warranty" | "warranties" | "guarantee" | "guarantees" | "guaranteed" => "warranti",
        "expiry" | "expiration" | "expire" | "expires" | "expired" => "expir",
        _ => return stem,
    };
    equivalent.into()
}

fn content(word: &str) -> bool {
    (word.len() > 1 || number(word)) && !STOP.contains(&word) && !preposition(word) && !auxiliary(word) && !modifier(word)
}

fn capitalized(text: &str, token: &FtsToken) -> bool {
    text[token.start..token.end].chars().next().is_some_and(char::is_uppercase)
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
    let mut parsed = parse_request(query, topic).or_else(|| field::parse(query, topic))?;
    let tokens = fts::unicode61(query);
    parsed.agentive = !parsed.action && tokens.windows(2).any(|p| p[0].text.ends_with("ing") && p[1].text == "agent");
    parsed.owner = tokens.windows(2).any(|p| {
        p[1].text == "s"
            && matches!(&query[p[0].end..p[1].start], "'" | "’")
            && content(&p[0].text)
            && !topic.contains(&fts::stem(&p[0].text))
    });
    Some(parsed)
}

fn parse_request(query: &str, topic: &HashSet<String>) -> Option<Question> {
    let query = query.trim_end();
    let end = query.strip_suffix(['?', '？', '.']).unwrap_or(query).len();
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
    let mut tokens = fts::unicode61(query);
    if tokens.len() > 64 {
        return None;
    }
    if let Some(i) = tokens.windows(2).position(|pair| {
        matches!(pair[0].text.as_str(), "what" | "which" | "who" | "how")
            && pair[1].text == "s"
            && matches!(&query[pair[0].end..pair[1].start], "'" | "’")
    }) {
        tokens[i + 1].text = "is".into();
    }
    if tokens.iter().any(|t| t.text == "and")
        && tokens
            .iter()
            .filter(|t| matches!(t.text.as_str(), "what" | "which" | "who" | "whose" | "where" | "when" | "how"))
            .count()
            > 1
    {
        return None;
    }
    // Let the chronology path evaluate relative positions and elapsed time.
    if tokens
        .windows(3)
        .any(|p| p[0].text == "how" && matches!(p[1].text.as_str(), "long" | "soon") && matches!(p[2].text.as_str(), "before" | "after"))
    {
        return None;
    }
    if let Some(question) = material_question(&tokens, topic) {
        return Some(question);
    }
    if let Some(question) = action::parse(query, &tokens, topic) {
        return Some(question);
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
    // Fronted measures ("at what rate did ...") and partitives
    // ("what ratio of ...") ask for a value even without a copula.
    if wh == 1 && matches!(tokens[0].text.as_str(), "at" | "with" | "to" | "under") && tokens[wh].text == "what" {
        let body = &tokens[wh + 1..];
        let aux = body.iter().position(|t| auxiliary(&t.text))?;
        if aux == 0
            || aux > 4
            || body[..aux]
                .iter()
                .any(|t| matches!(t.text.as_str(), "time" | "date" | "hour" | "point" | "age" | "place"))
            || body[aux + 1..]
                .iter()
                .any(|t| matches!(t.text.as_str(), "where" | "who" | "which" | "what"))
        {
            return None;
        }
        let tail = &body[aux + 1..];
        let end = tail
            .iter()
            .position(|t| matches!(t.text.as_str(), "when" | "while" | "before" | "after"))
            .unwrap_or(tail.len());
        let property = query_terms(&body[..aux], topic);
        if property.last().is_some_and(|word| word == "temperatur") {
            if let Some(question) = action::measure(query, &tail[..end], topic, Value::Temperature, false, false) {
                return Some(question);
            }
        }
        return finish(property, query_terms(&tail[..end], topic), Value::Open, false);
    }
    if wh == 0 && matches!(tokens[0].text.as_str(), "which" | "what") && tokens.get(2).is_some_and(|t| t.text == "of") {
        let slot = &tokens[1];
        if matches!(
            slot.text.as_str(),
            "pair" | "set" | "ratio" | "ratios" | "proportion" | "proportions" | "percentage" | "fraction"
        ) {
            let tail = &tokens[3..];
            let value = if matches!(slot.text.as_str(), "pair" | "set") {
                Value::Open
            } else {
                Value::Count
            };
            return finish(query_terms(&tokens[1..2], topic), query_terms(tail, topic), value, false);
        }
    }
    if !tokens[..wh]
        .iter()
        .all(|t| STOP.contains(&t.text.as_str()) || information_goal(&t.text))
        || tokens[wh + 1..]
            .iter()
            .any(|t| matches!(t.text.as_str(), "or" | "whose" | "where" | "which" | "who"))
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
    if tokens.iter().filter(|t| t.text == "of").count() > 1
        && !tokens
            .iter()
            .any(|t| matches!(t.text.as_str(), "price" | "cost" | "duration" | "warranty"))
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
            "wide" | "tall" | "high" | "deep" | "heavy" if aux == Some(1) => {
                value = if first.text == "heavy" { Value::Mass } else { Value::Distance };
                (&body[..1], &body[2..])
            }
            "many" => {
                // In a subject question the past-tense verb follows the
                // counted noun directly. Require the same local attachment
                // in the source, without counting another actor's objects.
                if let Some(verb) = (2..body.len().min(6))
                    .find(|&i| aux.is_none_or(|a| i < a) && body[i - 1].text.ends_with('s') && action::participle(&body[i].text))
                {
                    let tail = &body[verb + 1..];
                    let end = tail
                        .iter()
                        .position(|t| matches!(t.text.as_str(), "that" | "which" | "who"))
                        .unwrap_or(tail.len());
                    let mut q = finish(
                        query_terms(&body[1..verb], topic),
                        query_terms(&tail[..end], topic),
                        Value::Count,
                        exact,
                    )?;
                    q.count_action = Some(normalize(&body[verb].text, fts::stem(&body[verb].text)));
                    return Some(q);
                }
                let aux = aux.filter(|i| *i > 1)?;
                if let Some(measure) = units::measure_unit(&body[1].text) {
                    if body[aux + 1..].iter().any(|t| t.text == "between") {
                        return None;
                    }
                    return if aux == 2 && !copula(&body[aux].text) {
                        action::measure(query, &body[aux + 1..], topic, measure, exact, false)
                    } else if aux == 3 && copula(&body[aux].text) {
                        finish(
                            query_terms(&body[2..aux], topic),
                            query_terms(&body[aux + 1..], topic),
                            measure,
                            exact,
                        )
                    } else {
                        None
                    };
                }
                value = Value::Count;
                // In "how many chairs in the hall were empty", only the
                // chairs are being counted. The location still has to match.
                if let Some(at) = (2..aux).find(|&i| preposition(&body[i].text)) {
                    let mut scope = query_terms(&body[at + 1..aux], topic);
                    scope.extend(query_terms(&body[aux + 1..], topic));
                    return finish(query_terms(&body[1..at], topic), scope, value, exact);
                }
                (&body[1..aux], &body[aux + 1..])
            }
            "much" if aux.is_some_and(|i| (2..=5).contains(&i)) => {
                let i = aux?;
                let amount = query_terms(&body[1..i], topic);
                let mut question = action::measure(query, &body[i + 1..], topic, Value::Amount, exact, false)?;
                if amount.is_empty() || !question.object.is_empty() {
                    return None;
                }
                question.object = amount.clone();
                question.scope.extend(amount);
                return Some(question);
            }
            "much" | "long" if aux == Some(1) => {
                // The event describes what is being measured. The value is supplied
                // by a unit or currency, even when the question has no slot noun.
                value = if first.text == "long" { Value::Duration } else { Value::Money };
                let event = &body[2..];
                let relation = event.iter().position(|t| {
                    matches!(
                        (value, normalize(&t.text, fts::stem(&t.text)).as_str()),
                        (Value::Duration, "duration" | "warranti")
                            | (
                                Value::Money,
                                "pay" | "price" | "charge" | "quote" | "weight" | "buy" | "sell" | "hold"
                            )
                    )
                });
                let Some(relation) = relation else {
                    return if value == Value::Duration && copula(&body[1].text) {
                        finish(vec!["length".into()], query_terms(event, topic), Value::Distance, exact)
                    } else if value == Value::Duration {
                        action::measure(query, event, topic, value, exact, false)
                    } else {
                        None
                    };
                };
                let relation_word = normalize(&event[relation].text, fts::stem(&event[relation].text));
                value = match relation_word.as_str() {
                    "weight" => Value::Mass,
                    "hold" => Value::Amount,
                    _ => value,
                };
                if value == Value::Amount || value == Value::Money && matches!(body[1].text.as_str(), "do" | "does" | "did") {
                    return action::measured_relation(event, relation, topic, value, exact, false);
                }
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
                if copula(&body[aux].text)
                    && tail
                        .windows(2)
                        .any(|p| matches!(p[0].text.as_str(), "number" | "count") && p[1].text == "of")
                {
                    if let Some(mut count) = qualified_nominal(query, tail, Vec::new(), topic) {
                        if count.value == Value::Count {
                            count.exact |= exact;
                            return Some(count);
                        }
                    }
                }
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
                    let relation = tail.iter().enumerate().position(|(i, t)| {
                        let norm = normalize(&t.text, fts::stem(&t.text));
                        matches!(norm.as_str(), "pay" | "price" | "charge" | "quote")
                            || norm == "author" && !tail.get(i + 1).is_some_and(|n| n.text == "down")
                    })?;
                    let relation_word = normalize(&tail[relation].text, fts::stem(&tail[relation].text));
                    if relation_word != "author" {
                        return action::measured_relation(tail, relation, topic, Value::Money, exact, false);
                    }
                    return finish(vec![relation_word], query_terms(tail, topic), value, exact);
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
                let slot_terms = query_terms(slot, topic);
                let kind = slot_terms.last().map(String::as_str);
                // A measurement may be requested as the missing argument of
                // a verb: "What temperature did they fire the glaze at?"
                let measure = match kind {
                    Some("temperatur") => Some(Value::Temperature),
                    Some("year") => Some(Value::Year),
                    Some("denomin" | "price") => Some(Value::Money),
                    _ => None,
                };
                if let Some(value) = measure {
                    // A copula needs a participle to introduce a passive
                    // action. The last word of a name is not a verb.
                    let passive = copula(&body[aux].text);
                    if let Some(question) = action::measure(query, tail, topic, value, exact, passive) {
                        return Some(question);
                    }
                    if copula(&body[aux].text) {
                        return finish(slot_terms, query_terms(tail, topic), value, exact);
                    }
                }
                let scoped = wh_word == "what"
                    && tail
                        .iter()
                        .any(|t| matches!(t.text.as_str(), "for" | "of" | "per" | "under" | "with"));
                let typed = copula(&body[aux].text)
                    && (slot.first().is_some_and(|t| matches!(t.text.as_str(), "kind" | "type" | "sort"))
                        || slot.last().is_some_and(|t| {
                            matches!(
                                t.text.as_str(),
                                "kind" | "type" | "sort" | "category" | "variety" | "species" | "class" | "grade"
                            )
                        }));
                if !scoped
                    && !typed
                    && !slot_terms.iter().any(|t| {
                        matches!(
                            t.as_str(),
                            "price"
                                | "color"
                                | "length"
                                | "width"
                                | "height"
                                | "weight"
                                | "duration"
                                | "voltag"
                                | "frequenc"
                                | "power"
                                | "materi"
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
    if slot.as_slice() == ["price"] {
        if let Some(position) = scope.iter().position(|word| matches!(word.as_str(), "quote" | "charge" | "pay")) {
            slot[0] = scope.remove(position);
        }
    }
    scope.retain(|word| {
        !matches!(
            word.as_str(),
            "get" | "receiv" | "record" | "list" | "specifi" | "document" | "state" | "say"
        )
    });
    finish(slot, scope, value, exact)
}

// A stranded construction can identify the facet even though its noun
// is absent. Its subject is still required in the observed construction.
fn material_question(tokens: &[FtsToken], topic: &HashSet<String>) -> Option<Question> {
    let (what, body) = tokens.split_first()?;
    if what.text != "what" {
        return None;
    }
    let body = match body {
        [f, rest @ ..] if copula(&f.text) => rest,
        [kind, f, rest @ ..] if fts::stem(&kind.text) == "materi" && copula(&f.text) => rest,
        _ => return None,
    };
    let [subject @ .., made, link] = body else { return None };
    if !construction(&made.text, &link.text) || !subject.iter().any(|t| content(&t.text)) {
        return None;
    }
    finish(vec!["materi".into()], query_terms(subject, topic), Value::Material, false)
}

fn construction(verb: &str, link: &str) -> bool {
    matches!((verb, link), ("made" | "constructed", "of" | "from") | ("composed", "of"))
}

fn finish(mut property: Vec<String>, mut scope: Vec<String>, mut value: Value, exact: bool) -> Option<Question> {
    if property.is_empty() {
        return None;
    }
    if matches!(property.as_slice(), [name, label] if name == "expir" && label == "date" || name == "warranti" && label == "period") {
        property.pop();
    }
    if value == Value::Open {
        value = match property.last().map(String::as_str) {
            Some("price" | "pay" | "charge" | "quote") => Value::Money,
            Some("duration" | "warranti") => Value::Duration,
            Some("length" | "width" | "height" | "depth") => Value::Distance,
            Some("weight") => Value::Mass,
            Some("capac" | "volum") => Value::Amount,
            Some("temperatur") => Value::Temperature,
            Some("voltag") => Value::Voltage,
            Some("frequenc") => Value::Frequency,
            Some("power") => Value::Power,
            Some("materi") => Value::Material,
            Some("year") => Value::Year,
            Some("date" | "expir") => Value::Calendar,
            _ => Value::Open,
        };
    }
    scope.retain(|word| !property.contains(word));
    Some(Question {
        property,
        scope,
        count_action: None,
        value,
        exact,
        action: false,
        actor: Vec::new(),
        object: Vec::new(),
        passive: false,
        owner: false,
        agentive: false,
    })
}

impl Question {
    pub(super) fn qualifiers(&self, observation: &str) -> HashSet<(String, String)> {
        let tokens = fts::unicode61(observation);
        let mut qualifiers = HashSet::new();
        for (i, marker) in tokens.iter().enumerate() {
            if !matches!(
                marker.text.as_str(),
                "for" | "in" | "on" | "during" | "at" | "under" | "before" | "after" | "when"
            ) {
                continue;
            }
            for token in &tokens[i + 1..] {
                if preposition(&token.text) || auxiliary(&token.text) || matches!(token.text.as_str(), "but" | "and" | "during") {
                    break;
                }
                let term = normalize(&token.text, fts::stem(&token.text));
                if content(&token.text) && !self.scope.contains(&term) && !self.property.contains(&term) {
                    qualifiers.insert((marker.text.clone(), term));
                }
            }
        }
        qualifiers
    }
}

fn approximate(word: &str) -> bool {
    matches!(word, "about" | "approximately" | "roughly" | "around" | "nearly" | "between")
}

impl Question {
    pub(super) fn is_open(&self) -> bool {
        self.value == Value::Open
    }
    pub(super) fn is_passive_completion(&self) -> bool {
        self.value == Value::Completion && self.passive
    }
    pub(super) fn is_status_lookup(&self) -> bool {
        self.value == Value::Open && self.property.as_slice() == ["statu"]
    }
}

pub(super) fn is_prospective_or_denied(tokens: &[FtsToken]) -> bool {
    tokens.iter().any(|t| observation::pending(&t.text) || observation::denied(&t.text))
}

fn number(word: &str) -> bool {
    (!word.is_empty() && word.as_bytes().iter().all(u8::is_ascii_digit))
        || super::reports::cardinal(word).is_some()
        || matches!(word, "hundred" | "thousand" | "million" | "billion")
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
