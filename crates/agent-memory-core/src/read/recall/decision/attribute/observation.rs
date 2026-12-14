//! Local evidence for a property and its value in one observation.

use std::ops::Range;

use super::{action, approximate, auxiliary, content, copula, fts, normalize, number, FtsToken, Question, Value};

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

    fn fits(&self, q: &Question, names: &[String]) -> bool {
        let Some((head, descriptors)) = q.property.split_last() else {
            return false;
        };
        for (i, term) in self.words.iter().enumerate() {
            let generic_count = |s: &str| matches!(s, "piec" | "item" | "unit");
            let equivalent_unit = q.value == Value::Count && generic_count(head) && generic_count(term) && !q.scope.is_empty();
            if term != head && !equivalent_unit && !(head == "pay" && term == "buy" && !q.action) {
                continue;
            }
            let mut clause = self.clause(i);
            if q.action {
                // In "A reported that B approved X", only B is the
                // local actor of approval. Rebind the scope and owner.
                if let Some(at) = (clause.start..i).rev().find(|&j| matches!(self.raw(j), "that" | "whether" | "who")) {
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
                } else {
                    self.value(i, &clause, q)
                }
            {
                return true;
            }
        }
        false
    }

    fn clause(&self, property: usize) -> Range<usize> {
        let cut = |i: usize| {
            matches!(self.raw(i), "but" | "whereas")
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
        let prospective = before.clone().any(|i| pending(self.raw(i)) || matches!(self.raw(i), "for" | "to"));
        if q.value == Value::Calendar {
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
        if q.value == Value::Completion {
            if !q.actor.is_empty() {
                let subject = &self.tokens[clause.start..property];
                if !subject.iter().map(|t| &t.text).rev().take(q.actor.len()).eq(q.actor.iter().rev()) {
                    return false;
                }
            }
            return action::participle(raw)
                && !nominal
                && (before.clone().any(|i| auxiliary(self.raw(i)))
                    || self
                        .tokens
                        .get(property + 1)
                        .is_none_or(|t| !matches!(t.text.as_str(), "request" | "application" | "proposal")));
        }
        if nominal || !self.affirmative(before.clone()) {
            return false;
        }
        if before.clone().any(|i| copula(self.raw(i))) && action::participle(raw) {
            return (property + 1..(property + 4).min(clause.end)).any(|i| self.raw(i - 1) == "by" && self.person(i, q));
        }
        // In the active form the performer comes before the verb. A name or
        // named organization is stronger evidence than a generic role label.
        before.rev().any(|i| self.person(i, q))
    }

    fn person(&self, i: usize, q: &Question) -> bool {
        content(self.raw(i)) && !q.scope.contains(&self.words[i]) && !q.property.contains(&self.words[i]) && self.capitalized(i)
    }

    fn capitalized(&self, i: usize) -> bool {
        self.text[self.tokens[i].start..self.tokens[i].end]
            .chars()
            .next()
            .is_some_and(char::is_uppercase)
    }

    fn candidate(&self, i: usize, end: usize, q: &Question) -> bool {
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
        if q.exact && number(raw) && self.imprecise(i, end) {
            return false;
        }
        match q.value {
            Value::Open | Value::Person => !approximate(raw) && !missing_value(raw),
            Value::Count => number(raw),
            Value::Money if raw == "free" => true,
            Value::Money if number(raw) => {
                let start = i.checked_sub(1).map_or(0, |i| self.tokens[i].end);
                let end_byte = self.tokens.get(i + 1).map_or(self.text.len(), |t| t.start);
                self.text[start..end_byte].contains(['$', '£', '€', '¥'])
                    || self.units(i, end, &["dollar", "pound", "euro", "yen", "cent", "usd", "eur", "gbp", "jpy"])
                    || i + 1 == end && q.property.last().is_some_and(|word| word == "price")
            }
            Value::Duration if number(raw) => self.units(i, end, TIME_UNITS),
            Value::Distance if number(raw) => self.units(
                i,
                end,
                &[
                    "metre", "meter", "metr", "cm", "mm", "km", "inch", "feet", "foot", "yard", "mile", "ft",
                ],
            ),
            Value::Mass if number(raw) => self.units(i, end, &["pound", "lb", "kg", "gram", "kilogram", "ounc", "oz", "ton"]),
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
            .is_some_and(|j| units.contains(&self.words[j].as_str()))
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
        !self.tokens[range].iter().any(|t| {
            matches!(
                t.text.as_str(),
                "not" | "no" | "never" | "without" | "neither" | "cannot" | "isn" | "wasn" | "didn" | "doesn" | "don"
            )
        })
    }

    fn value(&self, property: usize, clause: &Range<usize>, q: &Question) -> bool {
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
            if pending(raw) || missing_value(raw) && !matches!(raw, "listed" | "recorded" | "reported" | "given") {
                return false;
            }
            if copula(raw)
                || raw == "of" && i == property + 1 && next.is_some_and(number)
                || matches!(raw, "equals" | "lasts" | "lasted" | "covers" | "requires" | "costs" | "as")
                || matches!(raw, "set" | "listed" | "recorded" | "reported" | "given" | "rated") && matches!(next, Some("to" | "as" | "at"))
                || self.gap(i).contains([':', '='])
            {
                cue = true;
                continue;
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
        if blocked && q.value == Value::Open {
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

const TIME_UNITS: &[&str] = &["second", "minute", "hour", "day", "week", "month", "year", "decad"];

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

fn pending(word: &str) -> bool {
    matches!(
        word,
        "plan" | "plans" | "planned" | "hopes" | "hoped" | "wants" | "wanted" | "would" | "might" | "could" | "will" | "should" | "must"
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
        // A single, directly linked assertion can omit its subject. Neither
        // another sentence in a gist nor the author of a quote can confer
        // ownership on an otherwise unrelated observation.
        let implicit = linked && observations(row).take(2).count() == 1;
        observations(row).find(|text| {
            let tokens = fts::unicode61(text);
            let words = tokens.iter().map(|t| normalize(&t.text, fts::stem(&t.text))).collect();
            let mentioned = names.iter().any(|name| super::super::query_names_subject(text, name));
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
