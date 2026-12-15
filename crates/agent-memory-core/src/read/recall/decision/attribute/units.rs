//! Units recognized in questions and in their supporting observations.

use super::{fts, Value};

pub(super) const TIME_UNITS: &[&str] = &[
    "second", "sec", "minut", "min", "hour", "hr", "day", "week", "month", "year", "decad",
];
pub(super) const DISTANCE_UNITS: &[&str] = &[
    "metr",
    "meter",
    "m",
    "centimetr",
    "centimet",
    "cm",
    "millimetr",
    "millimet",
    "mm",
    "kilometr",
    "kilomet",
    "km",
    "inch",
    "feet",
    "foot",
    "yard",
    "mile",
    "ft",
];
pub(super) const MASS_UNITS: &[&str] = &[
    "pound",
    "lb",
    "kg",
    "g",
    "mg",
    "gram",
    "kilogram",
    "milligram",
    "ounc",
    "oz",
    "ton",
    "tonn",
];
pub(super) const VOLUME_UNITS: &[&str] = &[
    "litr",
    "liter",
    "l",
    "millilitr",
    "millilit",
    "ml",
    "gallon",
    "gal",
    "quart",
    "qt",
    "pint",
    "cup",
];
pub(super) const MONEY_UNITS: &[&str] = &["dollar", "pound", "euro", "yen", "cent", "usd", "eur", "gbp", "jpy"];
pub(super) const VOLTAGE_UNITS: &[&str] = &["volt", "v", "kv", "kilovolt", "mv", "millivolt"];
pub(super) const FREQUENCY_UNITS: &[&str] = &["hertz", "hz", "khz", "kilohertz", "mhz", "megahertz", "ghz", "gigahertz"];
pub(super) const POWER_UNITS: &[&str] = &["watt", "w", "kilowatt", "kw", "megawatt", "mw"];
pub(super) const MEASUREMENT_UNITS: &[&str] = &["degre", "volt", "watt", "hertz"];

pub(super) fn measure_unit(word: &str) -> Option<Value> {
    let stem = fts::stem(word);
    [
        (DISTANCE_UNITS, Value::Distance),
        (MASS_UNITS, Value::Mass),
        (VOLUME_UNITS, Value::Amount),
        (TIME_UNITS, Value::Duration),
    ]
    .into_iter()
    .find(|(units, _)| units.contains(&word) || units.contains(&stem.as_str()))
    .map(|(_, measure)| measure)
}

pub(super) fn attached_unit(raw: &str, units: &[&str]) -> bool {
    raw.find(|c: char| !c.is_ascii_digit())
        .is_some_and(|i| i > 0 && units.contains(&&raw[i..]))
}
