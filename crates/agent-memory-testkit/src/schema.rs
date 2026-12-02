//! A minimal JSON Schema (2020-12) validator for the keywords `trace.schema.json` uses: `type`,
//! `properties`, `required`, `additionalProperties`, `propertyNames`, `enum`, `const`, `pattern`,
//! `items`, `minItems`, `maxLength`, `minimum`, `maximum`, `anyOf`, `oneOf` and local `$ref`.
//! An unknown keyword that constrains values fails closed.

use serde_json::{Map, Value};

use crate::patterns;

/// Annotation keywords that do not constrain values.
const ANNOTATIONS: &[&str] = &["$schema", "$id", "title", "description", "$defs", "$comment", "examples", "default"];

/// A compiled schema with its `$defs`.
pub struct Schema {
    root: Value,
}

impl Schema {
    pub fn new(root: Value) -> Self {
        Self { root }
    }

    /// Loads `trace.schema.json`.
    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self::new(
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?,
        ))
    }

    /// The validation errors of `value` (empty = valid), each with its JSON path.
    pub fn errors(&self, value: &Value) -> Vec<String> {
        let mut out = Vec::new();
        self.check(&self.root, value, "$", &mut out);
        out
    }

    fn resolve<'a>(&'a self, r: &str) -> Option<&'a Value> {
        let path = r.strip_prefix("#/")?;
        let mut cur = &self.root;
        for part in path.split('/') {
            cur = cur.get(part)?;
        }
        Some(cur)
    }

    fn check(&self, schema: &Value, v: &Value, path: &str, out: &mut Vec<String>) {
        let Some(s) = schema.as_object() else {
            if schema == &Value::Bool(false) {
                out.push(format!("{path}: not allowed"));
            }
            return;
        };
        for (k, kv) in s {
            match k.as_str() {
                "$ref" => match kv.as_str().and_then(|r| self.resolve(r)) {
                    Some(target) => self.check(target, v, path, out),
                    None => out.push(format!("{path}: unresolved $ref {kv}")),
                },
                "type" => {
                    let ok = match kv {
                        Value::String(t) => type_ok(v, t),
                        Value::Array(ts) => ts.iter().filter_map(Value::as_str).any(|t| type_ok(v, t)),
                        _ => false,
                    };
                    if !ok {
                        out.push(format!("{path}: expected type {kv}"));
                    }
                }
                "enum" => {
                    if !kv.as_array().is_some_and(|a| a.iter().any(|x| json_eq(x, v))) {
                        out.push(format!("{path}: not one of {kv}"));
                    }
                }
                "const" => {
                    if !json_eq(kv, v) {
                        out.push(format!("{path}: expected {kv}"));
                    }
                }
                "pattern" => {
                    if let (Some(p), Some(sv)) = (kv.as_str(), v.as_str()) {
                        match patterns::matches(p, sv) {
                            Ok(true) => {}
                            Ok(false) => out.push(format!("{path}: {sv:?} does not match {p}")),
                            Err(e) => out.push(format!("{path}: {e}")),
                        }
                    }
                }
                "maxLength" => {
                    if let (Some(n), Some(sv)) = (kv.as_u64(), v.as_str()) {
                        if sv.chars().count() as u64 > n {
                            out.push(format!("{path}: longer than {n}"));
                        }
                    }
                }
                "minimum" | "maximum" => {
                    if let (Some(n), Some(x)) = (kv.as_f64(), v.as_f64()) {
                        if (k == "minimum" && x < n) || (k == "maximum" && x > n) {
                            out.push(format!("{path}: {k} {n}"));
                        }
                    }
                }
                "minItems" => {
                    if let (Some(n), Some(a)) = (kv.as_u64(), v.as_array()) {
                        if (a.len() as u64) < n {
                            out.push(format!("{path}: fewer than {n} items"));
                        }
                    }
                }
                "items" => {
                    if let Some(a) = v.as_array() {
                        for (i, x) in a.iter().enumerate() {
                            self.check(kv, x, &format!("{path}[{i}]"), out);
                        }
                    }
                }
                "required" => {
                    if let (Some(req), Some(o)) = (kv.as_array(), v.as_object()) {
                        for r in req.iter().filter_map(Value::as_str) {
                            if !o.contains_key(r) {
                                out.push(format!("{path}: missing {r}"));
                            }
                        }
                    }
                }
                "properties" => {
                    if let (Some(props), Some(o)) = (kv.as_object(), v.as_object()) {
                        for (name, sub) in props {
                            if let Some(x) = o.get(name) {
                                self.check(sub, x, &format!("{path}.{name}"), out);
                            }
                        }
                    }
                }
                "additionalProperties" => {
                    if let Some(o) = v.as_object() {
                        let props = s.get("properties").and_then(Value::as_object);
                        for (name, x) in o {
                            if props.is_some_and(|p| p.contains_key(name)) {
                                continue;
                            }
                            match kv {
                                Value::Bool(false) => out.push(format!("{path}: unknown property {name}")),
                                Value::Bool(true) => {}
                                sub => self.check(sub, x, &format!("{path}.{name}"), out),
                            }
                        }
                    }
                }
                "propertyNames" => {
                    if let Some(o) = v.as_object() {
                        for name in o.keys() {
                            self.check(kv, &Value::String(name.clone()), &format!("{path}.{name}(name)"), out);
                        }
                    }
                }
                "anyOf" | "oneOf" => {
                    let alts = kv.as_array().cloned().unwrap_or_default();
                    let mut best: Option<Vec<String>> = None;
                    let mut valid = 0;
                    for alt in &alts {
                        let mut e = Vec::new();
                        self.check(alt, v, path, &mut e);
                        if e.is_empty() {
                            valid += 1;
                        } else if best.as_ref().is_none_or(|b| e.len() < b.len()) {
                            best = Some(e);
                        }
                    }
                    if valid == 0 {
                        out.push(format!("{path}: matches none of {k}"));
                        out.extend(best.unwrap_or_default().into_iter().take(3).map(|e| format!("  (closest) {e}")));
                    } else if k == "oneOf" && valid > 1 {
                        out.push(format!("{path}: matches {valid} alternatives of oneOf"));
                    }
                }
                other if ANNOTATIONS.contains(&other) => {}
                other => out.push(format!("{path}: unsupported schema keyword {other}")),
            }
        }
    }
}

fn type_ok(v: &Value, t: &str) -> bool {
    match t {
        "null" => v.is_null(),
        "boolean" => v.is_boolean(),
        "object" => v.is_object(),
        "array" => v.is_array(),
        "string" => v.is_string(),
        "number" => v.is_number(),
        "integer" => v.is_i64() || v.is_u64() || v.as_f64().is_some_and(|f| f.fract() == 0.0),
        _ => false,
    }
}

/// JSON equality with numbers compared by value (1 == 1.0).
pub fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| json_eq(p, q)),
        (Value::Object(x), Value::Object(y)) => obj_eq(x, y),
        _ => a == b,
    }
}

fn obj_eq(x: &Map<String, Value>, y: &Map<String, Value>) -> bool {
    x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| json_eq(v, w)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_the_keywords() {
        let s = Schema::new(json!({
            "$defs": {"label": {"type": "string", "pattern": "^[a-z][a-z0-9_]*$"}},
            "oneOf": [
                {"type": "object", "required": ["t"], "additionalProperties": false,
                 "properties": {"t": {"const": "clock"}, "at": {"type": "string"}}},
                {"type": "object", "required": ["t", "label"], "additionalProperties": false,
                 "properties": {"t": {"const": "remember"}, "label": {"$ref": "#/$defs/label"}, "n": {"type": "integer", "minimum": 1}}}
            ]
        }));
        assert!(s.errors(&json!({"t": "clock", "at": "x"})).is_empty());
        assert!(s.errors(&json!({"t": "remember", "label": "a_b", "n": 2})).is_empty());
        assert!(!s.errors(&json!({"t": "remember", "label": "A"})).is_empty());
        assert!(!s.errors(&json!({"t": "clock", "extra": 1})).is_empty());
        assert!(!s.errors(&json!({"t": "remember", "label": "a", "n": 0})).is_empty());
    }
}
