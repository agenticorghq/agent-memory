//! Compare quantities in the same asserted slot and preserve the surrounding scope.

use super::{cardinal, document, fts, normalized, proposition, FtsToken, Words};

pub(super) fn scalar_noun(stem: &str) -> bool {
    matches!(
        stem,
        "score"
            | "rate"
            | "total"
            | "read"
            | "count"
            | "talli"
            | "balanc"
            | "price"
            | "fee"
            | "cost"
            | "grade"
            | "rank"
            | "index"
            | "figur"
            | "number"
            | "valu"
            | "amount"
            | "weight"
            | "length"
            | "height"
            | "distanc"
            | "temperatur"
            | "ratio"
            | "dilut"
    )
}

fn measured_unit(unit: &str) -> Option<(&'static str, u128)> {
    // Integer scales permit exact comparison of finite decimals.
    Some(match unit {
        "mm" | "millimet" | "millimetr" => ("length", 1),
        "cm" | "centimet" | "centimetr" => ("length", 10),
        "m" | "meter" | "metr" => ("length", 1_000),
        "km" | "kilomet" | "kilometr" => ("length", 1_000_000),
        "mg" | "milligram" => ("mass", 1),
        "g" | "gram" => ("mass", 1_000),
        "kg" | "kilogram" => ("mass", 1_000_000),
        "ml" | "millilit" | "millilitr" => ("volume", 1),
        "l" | "liter" | "litr" => ("volume", 1_000),
        "second" | "sec" => ("duration", 1),
        "minut" | "min" => ("duration", 60),
        "hour" | "hr" => ("duration", 3_600),
        "day" => ("duration", 86_400),
        "week" => ("duration", 604_800),
        "usd" | "dollar" => ("dollar", 1),
        "eur" | "euro" => ("euro", 1),
        "gbp" | "sterl" => ("sterling", 1),
        "jpy" | "yen" => ("yen", 1),
        "percent" => ("percent", 1),
        "degre" | "celsiu" => ("celsius", 1),
        "fahrenheit" => ("fahrenheit", 1),
        "kelvin" => ("kelvin", 1),
        _ => return None,
    })
}

#[derive(Clone, PartialEq, Eq)]
struct Decimal {
    coefficient: u128,
    places: usize,
}

impl Decimal {
    fn new(whole: u64, fraction: &str, scale: u128) -> Option<Self> {
        let places = fraction.len();
        let base = 10u128.checked_pow(places.try_into().ok()?)?;
        let fractional = if fraction.is_empty() { 0 } else { fraction.parse::<u128>().ok()? };
        let mut coefficient = u128::from(whole).checked_mul(base)?.checked_add(fractional)?.checked_mul(scale)?;
        let mut places = places;
        while places > 0 && coefficient % 10 == 0 {
            coefficient /= 10;
            places -= 1;
        }
        Some(Self { coefficient, places })
    }
}

pub(super) struct Quantity {
    pub(super) from: usize,
    pub(super) to: usize,
    pub(super) unit: String,
    value: Decimal,
}

impl Quantity {
    pub(super) fn differs(&self, other: &Self) -> bool {
        let clocks = [self.unit.as_str(), other.unit.as_str()]
            .iter()
            .all(|w| matches!(*w, "clock" | "ambiguous clock"));
        self.value != other.value
            && (self.unit == other.unit || clocks)
            && (!clocks || self.unit == "clock" && other.unit == "clock" || self.value.coefficient % 720 != other.value.coefficient % 720)
    }

    pub(super) fn monetary(&self) -> bool {
        matches!(self.unit.as_str(), "dollar" | "euro" | "sterling" | "yen" | "yen sign")
    }
}

fn is_day(word: &str) -> bool {
    matches!(
        word,
        "january" | "february" | "march" | "april" | "may" | "june" | "july" | "august" | "september" | "october" | "november" | "december"
    )
}

pub(super) fn quantity(text: &str, tokens: &[FtsToken], i: usize) -> Option<Quantity> {
    let first = tokens.get(i)?;
    let mut fraction = "";
    let mut end = i + 1;
    let number = if let Ok(mut n) = first.text.parse::<u64>() {
        while let Some(t) = tokens.get(end) {
            if &text[tokens[end - 1].end..t.start] != "," || t.text.len() != 3 || !t.text.bytes().all(|b| b.is_ascii_digit()) {
                break;
            }
            n = n.checked_mul(1000)?.checked_add(t.text.parse::<u64>().ok()?)?;
            end += 1;
        }
        if let Some(t) = tokens.get(end).filter(|t| t.text.bytes().all(|b| b.is_ascii_digit())) {
            match &text[tokens[end - 1].end..t.start] {
                ":" if t.text.len() == 2 && n < 24 && t.text.parse::<u64>().ok()? < 60 => {
                    let minute = t.text.parse::<u64>().ok()?;
                    let suffix = tokens.get(end + 1).map(|t| t.text.as_str());
                    let (hour, width) = match suffix {
                        Some("am" | "pm") if (1..=12).contains(&n) => (n % 12 + if suffix == Some("pm") { 12 } else { 0 }, 2),
                        Some("am" | "pm") => return None,
                        _ => (n, 1),
                    };
                    return Some(Quantity {
                        from: i,
                        to: end + width,
                        unit: if width == 1 && (1..=12).contains(&n) && !first.text.starts_with('0') {
                            "ambiguous clock"
                        } else {
                            "clock"
                        }
                        .into(),
                        value: Decimal::new(hour * 60 + minute, "", 1)?,
                    });
                }
                "." => {
                    fraction = &t.text;
                    end += 1;
                }
                _ => {}
            }
        }
        n
    } else {
        let mut n = cardinal(&first.text)?;
        // Numbered names, e.g. "Platform Eight", stay in the proposition.
        if i > 0
            && [&tokens[i - 1], first]
                .iter()
                .all(|t| text[t.start..t.end].starts_with(char::is_uppercase))
        {
            return None;
        }
        if n >= 20 {
            if let Some(part) = tokens.get(end).and_then(|t| cardinal(&t.text)).filter(|n| *n < 10) {
                n += part;
                end += 1;
            }
        }
        if tokens.get(end).is_some_and(|t| t.text == "hundred") {
            n *= 100;
            end += 1;
        }
        n
    };
    let previous = i.checked_sub(1).map(|j| tokens[j].text.as_str());
    let next = tokens.get(end).map(|t| t.text.as_str());
    // Calendar dates, bounded quantities, signs and ranges are qualifiers.
    if previous.is_some_and(is_day)
        || next.is_some_and(is_day)
        || previous.is_some_and(|w| {
            matches!(
                w,
                "approximately" | "around" | "about" | "roughly" | "nearly" | "than" | "least" | "most" | "between" | "on"
            )
        })
        || text[..first.start].ends_with(['-', '−', '+', '/'])
        || text[tokens[end - 1].end..].starts_with(['-', '–', '—', '/'])
        || next == Some("to")
            && tokens
                .get(end + 1)
                .is_some_and(|t| t.text.parse::<u64>().is_ok() || cardinal(&t.text).is_some())
    {
        return None;
    }
    let prefix = text[..first.start].trim_end().chars().next_back();
    let symbol_unit = match prefix {
        Some('$') => Some("dollar"),
        Some('€') => Some("euro"),
        Some('£') => Some("sterling"),
        Some('¥') => Some("yen sign"),
        _ if text[tokens[end - 1].end..].trim_start().starts_with('%') => Some("percent"),
        _ => None,
    };
    if symbol_unit.is_some()
        && text[..first.start]
            .trim_end()
            .trim_end_matches(['$', '€', '£', '¥'])
            .ends_with(['-', '−', '+'])
    {
        return None;
    }
    let unit = next.map(fts::stem).unwrap_or_default();
    let (unit, scale) = match (symbol_unit, measured_unit(&unit)) {
        (Some(symbol), Some((measure, scale))) if symbol == measure => {
            end += 1;
            (symbol.to_owned(), scale)
        }
        (Some(symbol), _) => (symbol.to_owned(), 1),
        (None, Some((measure, scale))) => {
            end += 1;
            let measure = if unit == "degre" {
                match tokens.get(end).map(|t| t.text.as_str()) {
                    Some("celsius" | "centigrade") => {
                        end += 1;
                        "celsius"
                    }
                    Some("fahrenheit") => {
                        end += 1;
                        "fahrenheit"
                    }
                    Some("kelvin") => {
                        end += 1;
                        "kelvin"
                    }
                    _ => "degree",
                }
            } else {
                measure
            };
            (measure.to_owned(), scale)
        }
        (None, None) => {
            if unit.is_empty() {
                if previous.is_some_and(|w| matches!(w, "of" | "as" | "is" | "was" | "are" | "were" | "at")) {
                    let label = i.checked_sub(2).map(|j| fts::stem(&tokens[j].text)).filter(|w| scalar_noun(w));
                    if let Some(label) = label {
                        (label, 1)
                    } else if previous.is_some_and(|w| matches!(w, "is" | "was" | "are" | "were" | "exactly")) {
                        (unit, 1)
                    } else {
                        return None;
                    }
                } else if previous == Some("exactly") {
                    (unit, 1)
                } else {
                    return None;
                }
            } else {
                (unit, 1)
            }
        }
    };
    Some(Quantity {
        from: i,
        to: end,
        unit,
        value: Decimal::new(number, fraction, scale)?,
    })
}

fn quantities(text: &str, tokens: &[FtsToken]) -> Vec<Quantity> {
    let mut values = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if let Some(value) = quantity(text, tokens, i) {
            i = value.to;
            values.push(value);
        } else {
            i += 1;
        }
    }
    values
}

pub(super) fn single_reading(a: &str, at: &[FtsToken], b: &str, bt: &[FtsToken], topic: &Words) -> bool {
    let (left, right) = (quantities(a, at), quantities(b, bt));
    let (x, y) = match (&left[..], &right[..]) {
        ([x], [y]) => (x, y),
        (xs, ys) if xs.len() >= 2 && xs.len() == ys.len() => {
            // Multi-part ratios ("one part stock to two/four parts water"):
            // require all other quantity pairs to agree and exactly one pair to differ.
            let mut diff = None;
            for (x, y) in xs.iter().zip(ys) {
                if x.value == y.value && x.unit == y.unit {
                    continue;
                }
                if diff.is_some() || !x.differs(y) {
                    return false;
                }
                diff = Some((x, y));
            }
            let Some(pair) = diff else { return false };
            pair
        }
        _ => return false,
    };
    if x.unit.is_empty() || !x.differs(y) {
        return false;
    }
    let clocks = matches!(x.unit.as_str(), "clock" | "ambiguous clock");
    let labels = |tokens: &[FtsToken], q: &Quantity| {
        tokens[..q.from]
            .iter()
            .chain(tokens[q.to..].iter().take(5))
            .filter(|t| {
                !matches!(
                    t.text.as_str(),
                    "a" | "at" | "as" | "of" | "in" | "to" | "on" | "the" | "same" | "for"
                )
            })
            .map(|w| fts::stem(&w.text))
            .collect::<Words>()
    };
    let (a, b) = (labels(at, x), labels(bt, y));
    if !a.intersection(&b).any(|w| topic.contains(w)) {
        return false;
    }
    let anchors = [
        "start", "end", "finish", "begin", "arriv", "depart", "open", "close", "minimum", "maximum", "peak", "low", "high",
    ];
    if anchors.iter().any(|w| a.contains(*w) != b.contains(*w)) {
        return false;
    }
    if x.monetary() {
        // Amount-first and label-first statements must name the same
        // monetary facet next to the reading, including its modifiers.
        let facet = |tokens: &[FtsToken], amount: &Quantity| {
            let at = &tokens[..amount.from];
            let after = &tokens[amount.to..];
            let words = if after.first().is_some_and(|t| t.text == "as") {
                &after[1..]
            } else {
                at
            };
            let mut labels: Vec<_> = words
                .iter()
                .filter(|t| !matches!(t.text.as_str(), "a" | "an" | "the" | "of" | "as" | "is" | "was"))
                .map(|w| fts::stem(&w.text))
                .collect();
            let index = labels
                .iter()
                .position(|w| matches!(w.as_str(), "total" | "balanc" | "price" | "fee" | "cost" | "deposit"))?;
            labels.truncate(index + 1);
            Some(labels)
        };
        return facet(at, x)
            .zip(facet(bt, y))
            .is_some_and(|(a, b)| a == b && a.last().is_some_and(|w| topic.contains(w)));
    }
    clocks && topic.contains("time")
        || matches!(x.unit.as_str(), "celsius" | "fahrenheit" | "kelvin" | "degree") && topic.contains("temperatur")
        || x.unit == "part" && (topic.contains("ratio") || topic.contains("dilut"))
        || topic.contains(&x.unit)
        || topic.contains("count") && a.intersection(&b).count() >= 4
        || a.intersection(&b).count() >= 2 && at.get(x.to).map(|w| &w.text) == bt.get(y.to).map(|w| &w.text)
}

fn quantity_context(text: &str, tokens: &[FtsToken], q: &Quantity) -> (Vec<String>, Vec<String>) {
    (normalized(text, &tokens[..q.from]), normalized(text, &tokens[q.to..]))
}

// A scoring source can record an action as a credited count. The nominal
// count must derive from the same predicate, with the same actor and scope.
fn credited_count(a: &str, at: &[FtsToken], x: &Quantity, b: &str, bt: &[FtsToken], y: &Quantity, asked: &str) -> bool {
    let pivot = |tokens: &[FtsToken], end| tokens[..end].iter().rposition(|t| t.text != "exactly");
    let (Some(verb), Some(with), Some(object)) = (pivot(at, x.from), pivot(bt, y.from), at.get(x.to)) else {
        return false;
    };
    bt[with].text == "with"
        && object.text.ends_with('s')
        && fts::stem(&at[verb].text) == asked
        && y.unit == asked
        && bt.get(y.to).is_some_and(|t| fts::stem(&t.text) == asked)
        && b[..bt[0].start]
            .split_whitespace()
            .next_back()
            .is_some_and(|w| matches!(w, "credits" | "credited"))
        && normalized(a, &at[..verb]) == normalized(b, &bt[..with])
        && normalized(a, &at[x.to + 1..]) == normalized(b, &bt[y.to + 1..])
}

pub(super) fn quantities_disagree(a: &str, at: &[FtsToken], b: &str, bt: &[FtsToken], count: Option<&str>) -> Option<Words> {
    let right = quantities(b, bt);
    for x in quantities(a, at) {
        for y in &right {
            if x.value == y.value {
                continue;
            }
            if let Some(asked) = count {
                if credited_count(a, at, &x, b, bt, y, asked) || credited_count(b, bt, y, a, at, &x, asked) {
                    return Some([asked.to_owned()].into_iter().collect());
                }
            }
            if !x.differs(y) {
                continue;
            }
            let (before, after) = quantity_context(a, at, &x);
            let (other_before, other_after) = quantity_context(b, bt, y);
            let bound_before = |words: &[String]| words.iter().position(|w| matches!(w.as_str(), "count" | "talli"));
            let aligned = before == other_before
                || after.iter().any(|w| matches!(w.as_str(), "at" | "in" | "on" | "dure"))
                    && (at[..x.from].iter().any(|t| document(&t.text)) || bt[..y.from].iter().any(|t| document(&t.text)))
                    && bound_before(&before)
                        .zip(bound_before(&other_before))
                        .is_some_and(|(i, j)| before[i..] == other_before[j..]);
            if before.is_empty() || !aligned || after != other_after {
                continue;
            }
            if [&before, &after, &other_before, &other_after]
                .iter()
                .any(|words| !proposition(words).is_some_and(|(_, neg)| neg.is_none()))
            {
                continue;
            }
            let mut heads = Words::new();
            let link = |w: &str| matches!(w, "at" | "on" | "in" | "for" | "as" | "dure" | "of" | "with" | "and" | "but");
            heads.extend(
                before
                    .iter()
                    .rev()
                    .take_while(|w| !matches!(w.as_str(), "and" | "but"))
                    .find(|w| !link(w))
                    .cloned(),
            );
            heads.extend(after.iter().take_while(|w| !link(w)).take(2).cloned());
            heads.insert(x.unit.clone());
            if x.monetary() {
                heads.insert("money".into());
            }
            return Some(heads);
        }
    }
    None
}
