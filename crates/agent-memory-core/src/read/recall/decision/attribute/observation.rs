//! Local evidence for a property and its value in one observation.

use std::ops::Range;

use super::units::{attached_unit, DISTANCE_UNITS, MASS_UNITS, MEASUREMENT_UNITS, MONEY_UNITS, TIME_UNITS, VOLUME_UNITS};
use super::units::{FREQUENCY_UNITS, POWER_UNITS, VOLTAGE_UNITS};
use super::{action, approximate, auxiliary, content, copula, fts, normalize, number, FtsToken, Question, Value};

mod facet;

struct Observation<'a> {
    text: &'a str,
    tokens: Vec<FtsToken>,
    words: Vec<String>,
}

impl<'a> Observation<'a> {
    fn raw(&self, i: usize) -> &str {
        &self.tokens[i].text
    }

    fn gap(&self, i: usize) -> &str {
        let end = self.tokens.get(i + 1).map_or(self.text.len(), |t| t.start);
        &self.text[self.tokens[i].end..end]
    }

    fn assertion(&self, q: &Question, names: &[String]) -> Option<&'a str> {
        let (head, descriptors) = q.property.split_last()?;
        for (i, term) in self.words.iter().enumerate() {
            let generic_count = |s: &str| matches!(s, "piec" | "item" | "unit");
            let equivalent_unit = q.value == Value::Count && generic_count(head) && generic_count(term) && !q.scope.is_empty();
            let equivalent_decision = q.value == Value::Completion
                && q.object.first().is_some_and(|word| word == "to")
                && self.tokens.get(i + 1).is_some_and(|t| t.text == "to")
                && [head.as_str(), term.as_str()]
                    .iter()
                    .all(|word| matches!(*word, "decid" | "choos" | "chose" | "chosen"));
            let price_of_purchase = head == "pay" && term == "buy" && q.value == Value::Money;
            let capacity = q.value == Value::Amount
                && head == "capac"
                && descriptors.is_empty()
                && matches!(term.as_str(), "hold" | "seat" | "accommod");
            let listed_volume = q.value == Value::Amount
                && head == "volum"
                && descriptors.is_empty()
                && matches!(term.as_str(), "list" | "rat" | "measur" | "show" | "specifi");
            // An agent noun can express both the action and its role.
            // Remove only the descriptor that is part of this noun.
            let derived = q.agentive
                && head == "agent"
                && descriptors.last().is_some_and(|stem| {
                    let raw = self.raw(i);
                    stem.len() >= 4
                        && raw
                            .strip_suffix("er")
                            .or_else(|| raw.strip_suffix("or"))
                            .is_some_and(|root| fts::stem(root) == *stem)
                });
            if term != head && !equivalent_unit && !price_of_purchase && !capacity && !listed_volume && !equivalent_decision && !derived {
                continue;
            }
            let descriptors = &descriptors[..descriptors.len() - usize::from(derived)];
            let mut clause = self.clause(i);
            // A name in a reporting clause cannot bind the assertion that
            // follows it. A question embedded in the report asserts nothing.
            if q.action || q.owner || !names.is_empty() {
                if let Some(at) = (clause.start..i).rev().find(|&j| {
                    matches!(self.raw(j), "whether" | "who")
                        || self.raw(j) == "that" && j > clause.start && (super::reporting(self.raw(j - 1)) || self.raw(j - 1) == "said")
                }) {
                    if self.raw(at) != "that" {
                        continue;
                    }
                    clause.start = at + 1;
                }
            }
            let local = i.saturating_sub(4).max(clause.start)..(i + 5).min(clause.end);
            if descriptors.iter().all(|term| self.words[local.clone()].contains(term))
                && q.scope.iter().all(|term| self.words[clause.clone()].contains(term))
                && self.bound(&clause, names)
                && (!q.owner || names.is_empty() || self.owner(i, &clause, q, names))
                && !self.question(&clause)
                && if q.action {
                    self.action(i, &clause, q)
                } else if capacity {
                    self.capacity(i, &clause, q)
                } else if listed_volume {
                    (i + 1..clause.end).any(|j| self.quantity(j, clause.end, VOLUME_UNITS) && self.affirmative(i..j))
                } else {
                    self.facet_bearer(i, &clause, q) && self.value(i, &clause, q)
                }
            {
                return Some(self.quotation(clause));
            }
        }
        self.predication(q, names)
    }

    fn quotation(&self, clause: Range<usize>) -> &'a str {
        let start = self.tokens[clause.start].start;
        let end = self.tokens[clause.end - 1].end;
        // Preserve paired currency markers and other punctuation after the reading.
        self.text[start..end + self.gap(clause.end - 1).trim_end().len()].trim()
    }

    fn clause(&self, property: usize) -> Range<usize> {
        let cut = |i: usize| {
            matches!(self.raw(i), "but" | "whereas" | "while" | "although")
                || self.raw(i) == "and"
                    && i > 0
                    && (self.gap(i - 1).contains(',')
                        || self.tokens[..i].iter().any(|t| auxiliary(&t.text))
                            && (i + 1..(i + 7).min(self.tokens.len())).any(|j| {
                                self.raw(j) == "s" && self.gap(j - 1).contains(['\'', '’'])
                                    || copula(self.raw(j)) && (i + 1..j).any(|k| matches!(self.raw(k), "the" | "a" | "an"))
                            }))
        };
        let start = (0..property).rev().find(|&i| cut(i)).map_or(0, |i| i + 1);
        let end = (property + 1..self.tokens.len()).find(|&i| cut(i)).unwrap_or(self.tokens.len());
        start..end
    }

    fn bound(&self, clause: &Range<usize>, names: &[String]) -> bool {
        names.is_empty()
            || names.iter().any(|name| {
                super::super::query_names_subject(&self.text[self.tokens[clause.start].start..self.tokens[clause.end - 1].end], name)
            })
    }

    fn owner(&self, property: usize, clause: &Range<usize>, q: &Question, names: &[String]) -> bool {
        !(clause.start..clause.end.saturating_sub(2)).any(|i| {
            if self.raw(i + 1) != "s" || !self.gap(i).contains(['\'', '’']) || !self.capitalized(i) {
                return false;
            }
            let object = &self.words[i + 2];
            if i.abs_diff(property) > q.scope.len() + q.property.len() + 4 || !q.scope.contains(object) && !q.property.contains(object) {
                return false;
            }
            !names.iter().any(|name| {
                let subject = fts::unicode61(name);
                let j = (i + 1).saturating_sub(subject.len());
                !subject.is_empty() && j >= clause.start && self.tokens[j..=i].iter().map(|t| &t.text).eq(subject.iter().map(|t| &t.text))
            })
        })
    }

    fn question(&self, clause: &Range<usize>) -> bool {
        let interrogative = |word| matches!(word, "what" | "which" | "who" | "how" | "where" | "when" | "why" | "whether" | "if");
        interrogative(self.raw(clause.start))
            || self.tokens[clause.clone()]
                .windows(2)
                .any(|p| matches!(p[0].text.as_str(), "asked" | "wondered" | "question") && interrogative(&p[1].text))
    }

    fn action(&self, property: usize, clause: &Range<usize>, q: &Question) -> bool {
        let raw = self.raw(property);
        let before = clause.start.max(property.saturating_sub(5))..property;
        let prospective = (clause.start..property).any(|i| {
            pending(self.raw(i))
                || matches!(self.raw(i), "for" | "to")
                    && (i + 1..property).all(|j| auxiliary(self.raw(j)) || copula(self.raw(j)) || action::adjunct(self.raw(j)))
        });
        if q.value == Value::Calendar && q.actor.is_empty() {
            return (!prospective || before.clone().any(|i| matches!(self.raw(i), "due" | "scheduled" | "set")))
                && self.affirmative(before.clone())
                && ((property + 1..clause.end).any(|i| {
                    (self.raw(i - 1) == "on" || self.gap(i - 1).contains([',', ':', '=']))
                        && self.calendar(i, clause.end)
                        && (property + 1..i).all(|j| !content(self.raw(j)) || q.scope.contains(&self.words[j]))
                }) || self.raw(clause.start) == "on" && self.calendar(clause.start + 1, property));
        }
        if prospective || raw.ends_with("ing") || property == clause.start {
            return false;
        }
        let nominal = matches!(self.raw(property - 1), "the" | "a" | "an" | "of");
        let passive = before.clone().any(|i| copula(self.raw(i))) && action::participle(raw);
        let after = property + 1..clause.end;
        if nominal || !self.action_subject(property, clause, q, passive) {
            return false;
        }
        if q.value == Value::Completion {
            let object = if passive != q.passive && passive {
                self.subject_start(property, clause)..property
            } else {
                after.clone()
            };
            let end = self.argument_end(object.clone());
            return (action::participle(raw) || before.clone().any(|i| self.raw(i) == "did") && !self.affirmative(before.clone()))
                && q.scope.iter().all(|term| self.words[object.start..end].contains(term))
                && (q.object.is_empty() || q.object == action::object_terms(&self.tokens[object.start..end]))
                && (before.clone().any(|i| auxiliary(self.raw(i)))
                    || self
                        .tokens
                        .get(property + 1)
                        .is_none_or(|t| !matches!(t.text.as_str(), "request" | "application" | "proposal")));
        }
        if !self.affirmative(before.clone()) {
            return false;
        }
        if q.value != Value::Person {
            return self.measured_action(property, after, q);
        }
        if passive {
            return (property + 1..(property + 4).min(clause.end)).any(|i| self.raw(i - 1) == "by" && self.person(i, q));
        }
        // In the active form the performer comes before the verb. A name or
        // named organization is stronger evidence than a generic role label.
        before.rev().any(|i| self.person(i, q))
    }

    fn action_subject(&self, property: usize, clause: &Range<usize>, q: &Question, passive: bool) -> bool {
        if q.actor.is_empty() {
            return true;
        }
        let actor = |i| action::actor_word(self.raw(i));
        if passive != q.passive {
            let mut start = property + 1;
            if passive {
                let Some(by) = (start..clause.end).find(|&i| self.raw(i) == "by") else {
                    return false;
                };
                start = by + 1;
            }
            let end = (start..clause.end)
                .find(|&i| action::object_boundary(self.raw(i)) || matches!(self.raw(i), "and" | "or"))
                .unwrap_or(clause.end);
            return (start..end).filter_map(actor).eq(q.actor.iter().map(String::as_str));
        }
        let start = self.subject_start(property, clause);
        let subject = start..property;
        subject.clone().filter_map(actor).eq(q.actor.iter().map(String::as_str))
            && !subject.into_iter().any(|i| matches!(self.raw(i), "with" | "by" | "to" | "from"))
    }

    fn subject_start(&self, property: usize, clause: &Range<usize>) -> usize {
        (clause.start..property)
            .rev()
            .find(|&i| self.gap(i).contains(','))
            .map_or(clause.start, |i| i + 1)
    }

    fn argument_end(&self, span: Range<usize>) -> usize {
        span.clone()
            .find(|&i| {
                matches!(
                    self.raw(i),
                    "and" | "or" | "that" | "which" | "when" | "while" | "because" | "where" | "if"
                ) || i > span.start
                    && (self.gap(i - 1).contains(['(', ')'])
                        || self.gap(i - 1).contains(',')
                            && !(self.gap(i - 1) == "," && number(self.raw(i - 1)) && self.raw(i).len() == 3 && number(self.raw(i))))
            })
            .unwrap_or(span.end)
    }

    fn measured_action(&self, property: usize, after: Range<usize>, q: &Question) -> bool {
        // A postverbal measure is an argument of the requested event, not
        // an arbitrary compatible number elsewhere in the sentence.
        let end = self.argument_end(after.clone()).min(property + 14);
        if !q.passive && !q.scope.iter().all(|term| self.words[after.start..end].contains(term)) {
            return false;
        }
        for i in after.start..end {
            let raw = self.raw(i);
            if matches!(
                raw,
                "when" | "while" | "before" | "after" | "until" | "because" | "where" | "if" | "but" | "and"
            ) || self.gap(i - 1).contains(['(', ')'])
                || !self.affirmative(i..i + 1)
            {
                break;
            }
            // A decimal's first token carries the currency symbol, while
            // a following unit can carry the value through both digit tokens.
            if self.candidate(i, end, q)
                && ((property + 1..i).all(|j| !content(self.raw(j)) || q.scope.contains(&self.words[j]) || approximate(self.raw(j)))
                    || i > property + 1 && matches!(self.raw(i - 1), "at" | "for" | "in" | "to") && q.scope.is_empty())
                && self.measured_object(property + 1..end, i, q)
            {
                return true;
            }
        }
        false
    }

    fn measured_object(&self, tail: Range<usize>, value: usize, q: &Question) -> bool {
        if q.object.is_empty() {
            return true;
        }
        let matches = |span: Range<usize>| {
            let tokens = &self.tokens[span];
            let skip = tokens.first().is_some_and(|t| {
                q.value == Value::Money && matches!(t.text.as_str(), "on" | "for") || q.value == Value::Amount && t.text == "of"
            });
            q.object == action::object_terms(&tokens[usize::from(skip)..])
        };
        let prefix_end = (tail.start..value).find(|&i| approximate(self.raw(i))).unwrap_or(value);
        matches(tail.start..prefix_end)
            || matches!(q.value, Value::Money | Value::Amount)
                && (value + 1..tail.end)
                    .find(|&i| super::preposition(self.raw(i)))
                    .is_some_and(|i| matches(i..tail.end))
    }

    fn capacity(&self, property: usize, clause: &Range<usize>, q: &Question) -> bool {
        let subject = self.subject_start(property, clause)..property;
        if subject.is_empty()
            || !q.scope.iter().all(|term| self.words[subject.clone()].contains(term))
            || subject.clone().any(|i| {
                let raw = self.raw(i);
                pending(raw) || denied(raw) || copula(raw) || matches!(raw, "that" | "which" | "whose")
            })
            || matches!(self.raw(property - 1), "the" | "a" | "an" | "of" | "to")
        {
            return false;
        }
        self.candidate(property + 1, clause.end, q)
    }

    fn person(&self, i: usize, q: &Question) -> bool {
        content(self.raw(i)) && !q.scope.contains(&self.words[i]) && !q.property.contains(&self.words[i]) && self.capitalized(i)
    }

    fn capitalized(&self, i: usize) -> bool {
        super::capitalized(self.text, &self.tokens[i])
    }

    fn candidate(&self, i: usize, end: usize, q: &Question) -> bool {
        if i >= end {
            return false;
        }
        if q.value == Value::Calendar {
            return self.calendar(i, end);
        }
        let raw = self.raw(i);
        if q.value == Value::Duration && matches!(raw, "a" | "an") {
            return self.units(i, end, TIME_UNITS);
        }
        if !content(raw) || q.scope.contains(&self.words[i]) || q.property.contains(&self.words[i]) {
            return false;
        }
        if q.exact && self.imprecise(i, end) {
            return false;
        }
        match q.value {
            Value::Open | Value::Material | Value::Person => !approximate(raw) && !missing_value(raw),
            Value::Count => {
                number(raw)
                    && !self.units(i, end, MEASUREMENT_UNITS)
                    && ![DISTANCE_UNITS, MASS_UNITS, VOLUME_UNITS, TIME_UNITS, MONEY_UNITS]
                        .iter()
                        .any(|units| self.units(i, end, units))
            }
            Value::Money if raw == "free" => true,
            Value::Money if number(raw) => {
                self.currency_marked(i)
                    || self.units(i, end, MONEY_UNITS)
                    || i + 1 == end && !q.action && q.property.as_slice() == ["price"]
            }
            Value::Duration => self.quantity(i, end, TIME_UNITS),
            Value::Distance => self.quantity(i, end, DISTANCE_UNITS),
            Value::Mass => self.quantity(i, end, MASS_UNITS),
            Value::Amount => {
                self.quantity(i, end, VOLUME_UNITS)
                    || self.quantity(i, end, MASS_UNITS)
                    || number(raw)
                        && (i + 1 == end || self.raw(i + 1).ends_with('s'))
                        && !self.currency_marked(i)
                        && ![DISTANCE_UNITS, TIME_UNITS, MONEY_UNITS, MEASUREMENT_UNITS]
                            .iter()
                            .any(|units| self.units(i, end, units))
            }
            Value::Temperature => {
                self.quantity(i, end, &["degre", "celsius", "fahrenheit", "kelvin"])
                    || number(raw) && i + 1 < end && self.gap(i).contains('°') && matches!(self.raw(i + 1), "c" | "f" | "k")
            }
            Value::Voltage => self.quantity(i, end, VOLTAGE_UNITS),
            Value::Frequency => self.quantity(i, end, FREQUENCY_UNITS),
            Value::Power => self.quantity(i, end, POWER_UNITS),
            Value::Year => {
                raw.len() == 4
                    && raw.parse::<u16>().is_ok_and(|n| (1000..=9999).contains(&n))
                    && !self.gap(i).contains(['-', '/', '.'])
                    && (i == 0 || !self.gap(i - 1).contains(['-', '/', '.']))
            }
            _ => false,
        }
    }

    fn calendar(&self, i: usize, end: usize) -> bool {
        if i >= end {
            return false;
        }
        let next = (i + 1 < end).then(|| self.raw(i + 1));
        let day = |word: &str| {
            let digits = ["st", "nd", "rd", "th"]
                .iter()
                .find_map(|suffix| word.strip_suffix(suffix))
                .unwrap_or(word);
            digits.parse::<u8>().is_ok_and(|n| (1..=31).contains(&n))
        };
        month(self.raw(i)) && next.is_some_and(day)
            || day(self.raw(i)) && next.is_some_and(month)
            || i + 2 < end
                && self.raw(i).len() == 4
                && number(self.raw(i))
                && self.gap(i) == "-"
                && self.gap(i + 1) == "-"
                && self.raw(i + 1).parse::<u8>().is_ok_and(|n| (1..=12).contains(&n))
                && day(self.raw(i + 2))
    }

    fn units(&self, i: usize, end: usize, units: &[&str]) -> bool {
        // Stop at punctuation that would detach the unit from the amount,
        // while allowing decimal numbers and compound number words.
        (i + 1..end)
            .take_while(|&j| !self.gap(j - 1).contains([',', ':', '=', '(', ')']))
            .find(|&j| !number(self.raw(j)))
            .is_some_and(|j| {
                units.contains(&self.words[j].as_str())
                    || units.contains(&self.raw(j))
                    || self.gap(j - 1) == "." && attached_unit(self.raw(j), units)
            })
    }

    fn currency_marked(&self, i: usize) -> bool {
        let signs = ['$', '£', '€', '¥'];
        let start = i.checked_sub(1).map_or(0, |j| self.tokens[j].end);
        self.text[start..self.tokens[i].start].trim_end().ends_with(signs) || self.gap(i).trim_start().starts_with(signs)
    }

    fn quantity(&self, i: usize, end: usize, units: &[&str]) -> bool {
        number(self.raw(i)) && self.units(i, end, units) || attached_unit(self.raw(i), units)
    }

    fn imprecise(&self, i: usize, end: usize) -> bool {
        let prefix = &self.tokens[i.saturating_sub(3)..i];
        let bound = prefix.iter().any(|t| approximate(&t.text))
            || prefix.windows(2).any(|p| {
                matches!(
                    (p[0].text.as_str(), p[1].text.as_str()),
                    ("at", "least" | "most") | ("up", "to") | ("more" | "less", "than")
                )
            });
        let range_after = i + 1 < end
            && (number(self.raw(i + 1)) && self.gap(i).contains(['-', '–', '—'])
                || i + 2 < end && matches!(self.raw(i + 1), "to" | "or") && number(self.raw(i + 2)));
        let range_before = i.checked_sub(1).is_some_and(|j| {
            number(self.raw(j)) && self.gap(j).contains(['-', '–', '—'])
                || j > 0 && matches!(self.raw(j), "to" | "or") && number(self.raw(j - 1))
        });
        bound || range_after || range_before
    }

    fn affirmative(&self, range: Range<usize>) -> bool {
        !self.tokens[range].iter().any(|t| denied(&t.text))
    }

    fn value(&self, property: usize, clause: &Range<usize>, q: &Question) -> bool {
        if let Some(predicate) = &q.count_action {
            if property + 1 >= clause.end || self.words[property + 1] != *predicate {
                return false;
            }
        }
        let start = clause.start.max(property.saturating_sub(8));
        let end = clause.end.min(property + 12);
        let before = clause.start.max(property.saturating_sub(4));
        if (before..property).any(|i| pending(self.raw(i))) {
            return false;
        }
        let raw_property = self.raw(property);
        let mut cue = self.gap(property).contains([':', '=']) || predicative(raw_property);
        let mut blocked = false;
        for i in property + 1..end {
            let raw = self.raw(i);
            let next = self.tokens.get(i + 1).map(|t| t.text.as_str());
            let assignment = (super::reporting(raw) || matches!(raw, "set" | "rated")) && matches!(next, Some("to" | "as" | "at"));
            if copula(raw)
                || raw == "of" && i == property + 1 && next.is_some_and(number)
                || matches!(raw, "equals" | "lasts" | "lasted" | "covers" | "requires" | "costs")
                || assignment
                || self.gap(i).contains([':', '='])
            {
                cue = true;
                continue;
            }
            if pending(raw) || raw == "whether" || missing_value(raw) || super::reporting(raw) {
                return false;
            }
            if !(content(raw) || q.value == Value::Calendar && month(raw) || q.value == Value::Duration && matches!(raw, "a" | "an"))
                || matches!(raw, "used" | "chosen" | "selected") && next.is_some_and(copula)
                || self.gap(i).contains(['\'', '’'])
                || approximate(raw)
                || i == property + 1
                    && matches!(
                        (q.value, raw_property, raw),
                        (Value::Calendar, "expiry" | "expiration", "date") | (Value::Duration, "warranty" | "guarantee", "period")
                    )
                || q.scope.contains(&self.words[i])
                || q.property.contains(&self.words[i])
            {
                continue;
            }
            if (cue || i == property + 1 && q.value == Value::Count)
                && self.candidate(i, end, q)
                && self.affirmative(before..i)
                && !(document(raw)
                    && (property..i)
                        .rev()
                        .find(|&j| !matches!(self.raw(j), "a" | "an" | "the" | "its"))
                        .is_some_and(|j| matches!(self.raw(j), "in" | "on")))
            {
                return true;
            }
            blocked = true;
            break;
        }
        if blocked && matches!(q.value, Value::Open | Value::Material) {
            return false;
        }
        if matches!(q.value, Value::Count | Value::Distance | Value::Mass | Value::Duration) {
            // A preceding number needs to modify the property or its unit.
            // This excludes dates, model numbers and counts of adjacent items.
            return (start..property).rev().any(|i| {
                self.candidate(i, property, q)
                    && self.affirmative(before.min(i)..property)
                    && match q.value {
                        Value::Count => (i + 1..property).all(|j| {
                            number(self.raw(j))
                                || q.property.contains(&self.words[j])
                                || j + 1 == property && q.scope.contains(&self.words[j]) && !number(self.raw(j))
                        }),
                        _ => i + 2 <= property && (i + 1..property - 1).all(|j| number(self.raw(j))),
                    }
            });
        }
        // An attributive value can precede its property ("a magnetic clasp").
        let previous = (start..property)
            .rev()
            .find(|&i| content(self.raw(i)) && !q.property.contains(&self.words[i]));
        previous.is_some_and(|i| {
            q.value == Value::Open
                && self.candidate(i, property, q)
                && self.affirmative(before.min(i)..property)
                && (start..i).rev().take(3).any(|j| {
                    matches!(
                        self.raw(j),
                        "has" | "had" | "have" | "with" | "uses" | "used" | "contains" | "includes"
                    )
                })
        })
    }
}

fn month(word: &str) -> bool {
    matches!(
        word,
        "january"
            | "february"
            | "march"
            | "april"
            | "may"
            | "june"
            | "july"
            | "august"
            | "september"
            | "october"
            | "november"
            | "december"
            | "jan"
            | "feb"
            | "mar"
            | "apr"
            | "jun"
            | "jul"
            | "aug"
            | "sep"
            | "sept"
            | "oct"
            | "nov"
            | "dec"
    )
}

fn document(word: &str) -> bool {
    matches!(
        word,
        "manual"
            | "sheet"
            | "file"
            | "report"
            | "record"
            | "paperwork"
            | "appendix"
            | "guide"
            | "document"
            | "photo"
            | "plate"
            | "label"
            | "sticker"
    )
}

fn missing_value(word: &str) -> bool {
    matches!(
        word,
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
            | "given"
            | "see"
            | "consult"
            | "added"
            | "included"
            | "provided"
            | "shown"
            | "omitted"
            | "supplied"
    )
}

pub(super) fn denied(word: &str) -> bool {
    matches!(
        word,
        "not" | "no" | "never" | "without" | "neither" | "cannot" | "isn" | "wasn" | "didn" | "doesn" | "don"
    )
}

pub(super) fn pending(word: &str) -> bool {
    matches!(
        word,
        "plan"
            | "plans"
            | "planned"
            | "hope"
            | "hopes"
            | "hoped"
            | "want"
            | "wants"
            | "wanted"
            | "would"
            | "might"
            | "could"
            | "will"
            | "should"
            | "must"
            | "may"
            | "unless"
            | "if"
            | "intend"
            | "intends"
            | "intended"
            | "expected"
            | "scheduled"
            | "proposed"
    )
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
            | "weigh"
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
            | "charge"
            | "charges"
            | "charged"
            | "quoted"
            | "quotes"
            | "guaranteed"
            | "expires"
            | "expire"
            | "expired"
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
    pub(in super::super) fn support<'a>(&self, row: &'a str, names: &[String], linked: bool) -> Option<&'a str> {
        self.support_in(row, names, linked, linked)
    }

    pub(in super::super) fn support_snippet<'a>(&self, row: &'a str, names: &[String], authored: bool) -> Option<&'a str> {
        self.support_in(row, names, false, authored)
    }

    fn support_in<'a>(&self, row: &'a str, names: &[String], linked: bool, authored: bool) -> Option<&'a str> {
        // A single, directly linked assertion can omit its subject. Neither
        // another sentence in a gist nor the author of a quote can confer
        // ownership on an otherwise unrelated observation.
        let implicit = linked && observations(row).take(2).count() == 1;
        observations(row).find_map(|text| {
            let tokens = fts::unicode61(text);
            let words = tokens.iter().map(|t| normalize(&t.text, fts::stem(&t.text))).collect();
            let mentioned = names.iter().any(|name| super::super::query_names_subject(text, name));
            let bound = if names.is_empty() || mentioned {
                true
            } else {
                (implicit || authored && tokens.first().is_some_and(|t| matches!(t.text.as_str(), "i" | "my" | "our")))
                    && !(self.owner
                        && tokens.first().is_some_and(|t| {
                            content(&t.text)
                                && super::capitalized(text, t)
                                && !self.property.contains(&normalize(&t.text, fts::stem(&t.text)))
                                && !self.scope.contains(&normalize(&t.text, fts::stem(&t.text)))
                        }))
                    && !tokens
                        .windows(2)
                        .any(|p| p[1].text == "s" && matches!(&text[p[0].end..p[1].start], "'" | "’"))
            };
            if !bound {
                return None;
            }
            Observation { text, tokens, words }.assertion(self, if mentioned { names } else { &[] })
        })
    }
}
