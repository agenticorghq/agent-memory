//! Bind the bearer of a nominal attribute and recognize predicative values.

use super::super::{construction, preposition, reporting};
use super::*;

fn attachment(word: &str) -> bool {
    matches!(
        word,
        "has" | "have" | "had" | "uses" | "used" | "contains" | "includes" | "with" | "features"
    )
}

fn unrelated_link(word: &str) -> bool {
    matches!(word, "near" | "beside" | "behind" | "next" | "alongside" | "underneath")
}

impl<'a> Observation<'a> {
    pub(super) fn facet_bearer(&self, property: usize, clause: &Range<usize>, q: &Question) -> bool {
        if clause.clone().any(|i| matches!(self.raw(i), "if" | "unless" | "whether")) {
            return false;
        }
        if q.action || q.value == Value::Count || q.scope.is_empty() {
            return true;
        }
        // A preposed bearer supplies the subject of the predicate or
        // possesses the property noun. Match the intervening construction so
        // a second object mentioned in the same clause cannot take its place.
        if let Some(last) = (clause.start..property).rev().find(|&i| q.scope.contains(&self.words[i])) {
            let start = (clause.start..=last).find(|&i| q.scope.contains(&self.words[i])).unwrap_or(last);
            let prefix = self.subject_start(start, clause)..start;
            let nested = prefix.clone().any(|i| unrelated_link(self.raw(i)))
                || prefix.clone().any(|i| preposition(self.raw(i)))
                    && prefix.clone().any(|i| content(self.raw(i)))
                    && !self.gap(last).contains([',', ':']);
            let mut attached = false;
            let mut descriptive = false;
            let direct = (last + 1..property).all(|i| {
                let raw = self.raw(i);
                if attachment(raw) {
                    if attached {
                        return false;
                    }
                    attached = true;
                    return true;
                }
                if i == last + 1 && raw == "at" {
                    return true;
                }
                if matches!(raw, "and" | "or") || preposition(raw) {
                    return false;
                }
                if copula(raw) || super::super::modifier(raw) || q.property.contains(&self.words[i]) || !content(raw) {
                    return !pending(raw) && !denied(raw) && !unrelated_link(raw);
                }
                if matches!(q.value, Value::Distance | Value::Mass | Value::Duration)
                    && (number(raw) || super::super::units::measure_unit(raw) == Some(q.value))
                {
                    return true;
                }
                if attached && !descriptive && !reporting(raw) && !pending(raw) {
                    descriptive = true;
                    return true;
                }
                false
            });
            if !nested && direct && q.scope.iter().all(|term| self.words[clause.start..property].contains(term)) {
                return true;
            }
        }
        // A postposed bearer is the complement of the property noun:
        // "width of the desk" and "price for the desk". A name mentioned
        // after a copula does not attach it to the property's bearer.
        if !self.tokens.get(property + 1).is_some_and(|t| preposition(&t.text)) {
            return false;
        }
        let end = (property + 2..clause.end)
            .find(|&i| copula(self.raw(i)) || pending(self.raw(i)) || denied(self.raw(i)) || self.gap(i - 1).contains([':', '=']))
            .unwrap_or(clause.end);
        q.scope.iter().all(|term| self.words[property + 2..end].contains(term))
    }

    pub(super) fn predication(&self, q: &Question, names: &[String]) -> Option<&'a str> {
        // A bare measurement only identifies a facet with an unambiguous
        // unit dimension. A length alone cannot establish width versus depth,
        // and a volume cannot distinguish contents from maximum capacity.
        let units = match (q.property.as_slice(), q.value) {
            ([_], Value::Mass) => MASS_UNITS,
            ([_], Value::Voltage) => VOLTAGE_UNITS,
            ([_], Value::Frequency) => FREQUENCY_UNITS,
            ([_], Value::Power) => POWER_UNITS,
            ([_], Value::Material) => &[],
            _ => return None,
        };
        if q.action || q.scope.is_empty() && names.is_empty() {
            return None;
        }
        for (i, t) in self.tokens.iter().enumerate() {
            if i == 0 || !matches!(t.text.as_str(), "is" | "are" | "was" | "were") {
                continue;
            }
            let mut clause = self.clause(i);
            if let Some(at) = (clause.start + 1..i)
                .find(|&j| self.raw(j) == "that" && (reporting(self.raw(j - 1)) || matches!(self.raw(j - 1), "said" | "says")))
            {
                clause.start = at + 1;
            }
            if self.question(&clause)
                || clause.clone().any(|j| pending(self.raw(j)) || denied(self.raw(j)))
                || !self.predicative_subject(clause.start..i, q, names)
            {
                continue;
            }
            let end = clause.end;
            let tail = i + 1..end;
            let first = (tail.clone()).find(|&j| !approximate(self.raw(j)));
            let reading = if q.value == Value::Material {
                tail.len() >= 3
                    && construction(self.raw(tail.start), self.raw(tail.start + 1))
                    && (tail.start + 2..end)
                        .any(|j| content(self.raw(j)) && !missing_value(self.raw(j)) && !q.scope.contains(&self.words[j]))
                    && (tail.start + 2..end).all(|j| {
                        !reporting(self.raw(j))
                            && !copula(self.raw(j))
                            && !missing_value(self.raw(j))
                            && !action::object_boundary(self.raw(j))
                    })
            } else {
                first.is_some_and(|j| {
                    self.candidate(j, end, q)
                        && (j..end).all(|k| {
                            let raw = self.raw(k);
                            // "Pounds" in a bare predication may specify
                            // either currency or mass.
                            !MONEY_UNITS.contains(&self.words[k].as_str())
                                && (number(raw)
                                    || attached_unit(raw, units) && !attached_unit(raw, MONEY_UNITS)
                                    || units.contains(&raw)
                                    || units.contains(&self.words[k].as_str()))
                        })
                })
            };
            if reading {
                return Some(self.quotation(clause));
            }
        }
        None
    }

    fn predicative_subject(&self, subject: Range<usize>, q: &Question, names: &[String]) -> bool {
        if subject.is_empty() || q.owner && !self.bound(&subject, names) {
            return false;
        }
        let start = (subject.start..subject.end)
            .find(|&j| !matches!(self.raw(j), "a" | "an" | "the" | "my" | "our"))
            .unwrap_or(subject.end);
        let named_end = names.iter().find_map(|name| {
            let tokens = fts::unicode61(name);
            let end = start + tokens.len();
            (end <= subject.end && self.tokens[start..end].iter().map(|t| &t.text).eq(tokens.iter().map(|t| &t.text))).then_some(end)
        });
        if !names.is_empty() && named_end.is_none() {
            return false;
        }
        q.scope.iter().all(|term| self.words[subject.clone()].contains(term))
            && (named_end.unwrap_or(start)..subject.end)
                .all(|i| q.scope.contains(&self.words[i]) || self.raw(i) == "s" && i > 0 && self.gap(i - 1).contains(['\'', '’']))
    }
}
