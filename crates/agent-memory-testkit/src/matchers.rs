//! Subset matching of expectations against responses (fixtures/README.md): objects key by key,
//! arrays element by element, scalars by equality, `null` matches null; matchers `$ref`, `$len`,
//! `$le`, `$ge`, `$ne`, `$in`, `$contains`, and on strings `$has` (contains the text) and `$lacks`
//! (an absent or null value, or a string without the text).

use std::collections::HashMap;

use serde_json::Value;

use crate::schema::json_eq;

/// Bound labels: label → the string it stands for.
pub type Labels = HashMap<String, String>;

/// Why an expected value did not match (empty = matched).
pub fn mismatch(expected: &Value, actual: &Value, labels: &Labels, path: &str) -> Option<String> {
    if let Some(m) = matcher(expected) {
        return m.check(actual, labels, path);
    }
    match (expected, actual) {
        (Value::Object(e), Value::Object(a)) => {
            for (k, ev) in e {
                let av = a.get(k).unwrap_or(&Value::Null);
                if let Some(why) = mismatch(ev, av, labels, &format!("{path}.{k}")) {
                    return Some(why);
                }
            }
            None
        }
        (Value::Array(e), Value::Array(a)) => {
            if e.len() != a.len() {
                return Some(format!("{path}: expected {} elements, got {}", e.len(), a.len()));
            }
            e.iter()
                .zip(a)
                .enumerate()
                .find_map(|(i, (ev, av))| mismatch(ev, av, labels, &format!("{path}[{i}]")))
        }
        (e, a) if json_eq(e, a) => None,
        (e, a) => Some(format!("{path}: expected {e}, got {}", short(a))),
    }
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.len() > 120 {
        format!("{}...", &s[..s.char_indices().nth(117).map(|(i, _)| i).unwrap_or(s.len())])
    } else {
        s
    }
}

enum Matcher<'a> {
    Ref(&'a str),
    Len(u64),
    Le(f64),
    Ge(f64),
    Ne(&'a Value),
    In(&'a Vec<Value>),
    Contains(&'a Value),
    Has(&'a str),
    Lacks(&'a str),
}

fn matcher(v: &Value) -> Option<Matcher<'_>> {
    let o = v.as_object()?;
    if o.len() != 1 {
        return None;
    }
    let (k, x) = o.iter().next()?;
    Some(match k.as_str() {
        "$ref" => Matcher::Ref(x.as_str()?),
        "$len" => Matcher::Len(x.as_u64()?),
        "$le" => Matcher::Le(x.as_f64()?),
        "$ge" => Matcher::Ge(x.as_f64()?),
        "$ne" => Matcher::Ne(x),
        "$in" => Matcher::In(x.as_array()?),
        "$contains" => Matcher::Contains(x),
        "$has" => Matcher::Has(x.as_str()?),
        "$lacks" => Matcher::Lacks(x.as_str()?),
        _ => return None,
    })
}

impl Matcher<'_> {
    fn check(&self, a: &Value, labels: &Labels, path: &str) -> Option<String> {
        let fail = |what: String| Some(format!("{path}: {what}, got {}", short(a)));
        match self {
            Matcher::Ref(l) => match labels.get(*l) {
                Some(s) if a.as_str() == Some(s.as_str()) => None,
                Some(s) => fail(format!("expected {l} ({s})")),
                None => Some(format!("{path}: label {l} is not bound")),
            },
            Matcher::Len(n) => match a {
                Value::Array(x) if x.len() as u64 == *n => None,
                Value::String(x) if x.chars().count() as u64 == *n => None,
                Value::Object(x) if x.len() as u64 == *n => None,
                _ => fail(format!("expected length {n}")),
            },
            Matcher::Le(n) => {
                if a.as_f64().is_some_and(|x| x <= *n) {
                    None
                } else {
                    fail(format!("expected <= {n}"))
                }
            }
            Matcher::Ge(n) => {
                if a.as_f64().is_some_and(|x| x >= *n) {
                    None
                } else {
                    fail(format!("expected >= {n}"))
                }
            }
            Matcher::Ne(v) => {
                if mismatch(v, a, labels, path).is_some() {
                    None
                } else {
                    fail(format!("expected not {v}"))
                }
            }
            Matcher::In(vs) => {
                if vs.iter().any(|v| mismatch(v, a, labels, path).is_none()) {
                    None
                } else {
                    fail("expected one of the listed values".into())
                }
            }
            Matcher::Has(t) => match a {
                Value::String(x) if x.contains(t) => None,
                _ => fail(format!("expected a string containing {t:?}")),
            },
            Matcher::Lacks(t) => match a {
                Value::Null => None,
                Value::String(x) if !x.contains(t) => None,
                _ => fail(format!("expected no {t:?}")),
            },
            Matcher::Contains(v) => match a {
                Value::Array(items) if items.iter().any(|x| mismatch(v, x, labels, path).is_none()) => None,
                _ => fail(format!("expected an element matching {v}")),
            },
        }
    }
}

/// Replaces every `{"$ref": label}` with the bound string; the unbound labels it met.
pub fn substitute(v: &Value, labels: &Labels, missing: &mut Vec<String>) -> Value {
    if let Some(Matcher::Ref(l)) = matcher(v) {
        return match labels.get(l) {
            Some(s) => Value::String(s.clone()),
            None => {
                missing.push(l.to_string());
                v.clone()
            }
        };
    }
    match v {
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), substitute(x, labels, missing))).collect()),
        Value::Array(a) => Value::Array(a.iter().map(|x| substitute(x, labels, missing)).collect()),
        _ => v.clone(),
    }
}

/// The `$ref` labels an expectation uses.
pub fn refs_in(v: &Value, out: &mut Vec<String>) {
    if let Some(Matcher::Ref(l)) = matcher(v) {
        out.push(l.to_string());
        return;
    }
    match v {
        Value::Object(o) => o.values().for_each(|x| refs_in(x, out)),
        Value::Array(a) => a.iter().for_each(|x| refs_in(x, out)),
        _ => {}
    }
}

/// The value at a dotted path (`data.entity.ref`, `error.candidates.0.ref`).
pub fn at_path<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = v;
    for part in path.split('.') {
        cur = match cur {
            Value::Array(a) => a.get(part.parse::<usize>().ok()?)?,
            Value::Object(o) => o.get(part)?,
            _ => return None,
        };
    }
    Some(cur)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn subset_and_matchers() {
        let mut labels = Labels::new();
        labels.insert("a".into(), "m-1".into());
        let actual = json!({"written": [{"ref": "m-1", "stage": "received"}], "superseded": [], "n": 3, "tags": ["x", "y"]});
        assert_eq!(
            mismatch(&json!({"written": [{"ref": {"$ref": "a"}}]}), &actual, &labels, "data"),
            None
        );
        assert!(mismatch(&json!({"superseded": [{"$ref": "a"}]}), &actual, &labels, "data").is_some());
        assert_eq!(
            mismatch(&json!({"n": {"$ge": 1}, "tags": {"$len": 2}}), &actual, &labels, "d"),
            None
        );
        assert_eq!(
            mismatch(&json!({"tags": {"$contains": "y"}, "missing": null}), &actual, &labels, "d"),
            None
        );
        assert!(mismatch(&json!({"n": {"$ne": 3}}), &actual, &labels, "d").is_some());
        let mut missing = vec![];
        assert_eq!(
            substitute(&json!({"refs": [{"$ref": "a"}, {"$ref": "b"}]}), &labels, &mut missing),
            json!({"refs": ["m-1", {"$ref": "b"}]})
        );
        assert_eq!(missing, vec!["b".to_string()]);
        assert_eq!(
            at_path(&json!({"error": {"candidates": [{"ref": "n-1"}]}}), "error.candidates.0.ref"),
            Some(&json!("n-1"))
        );
    }
}
