//! I-1 (second half): every catalogue example of interfaces §3.2 and §8 validates against the JSON
//! Schema of its operation (requests against `request`, responses against `response`). The
//! validator is the small subset of JSON Schema 2020-12 the generator emits.
#![cfg(feature = "json")]
#![forbid(unsafe_code)]

use agent_memory_proto::catalogue::{by_cli, METHODS};
use agent_memory_proto::json::schema;
use serde_json::Value;

/// Validates `v` against `s` (with `root` for `$ref`s); the errors, with paths.
fn validate(s: &Value, v: &Value, root: &Value, path: &str, errs: &mut Vec<String>) {
    if let Some(r) = s.get("$ref").and_then(Value::as_str) {
        let target = r.strip_prefix("#/$defs/").and_then(|k| root["$defs"].get(k));
        match target {
            Some(t) => validate(t, v, root, path, errs),
            None => errs.push(format!("{path}: unresolved {r}")),
        }
        return;
    }
    if let Some(any) = s.get("anyOf").and_then(Value::as_array) {
        let ok = any.iter().any(|alt| {
            let mut e = vec![];
            validate(alt, v, root, path, &mut e);
            e.is_empty()
        });
        if !ok {
            errs.push(format!("{path}: matches none of the alternatives ({v})"));
        }
        return;
    }
    if let Some(words) = s.get("enum").and_then(Value::as_array) {
        if !words.contains(v) {
            errs.push(format!("{path}: {v} is not one of {words:?}"));
        }
        return;
    }
    if let Some(t) = s.get("type") {
        let types: Vec<&str> = match t {
            Value::String(t) => vec![t.as_str()],
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
            _ => vec![],
        };
        let ok = types.iter().any(|t| match *t {
            "object" => v.is_object(),
            "array" => v.is_array(),
            "string" => v.is_string(),
            "boolean" => v.is_boolean(),
            "null" => v.is_null(),
            "integer" => v.is_i64() || v.is_u64() || v.as_f64().is_some_and(|f| f.fract() == 0.0),
            "number" => v.is_number(),
            _ => false,
        });
        if !ok {
            errs.push(format!("{path}: {v} is not of type {types:?}"));
            return;
        }
    }
    if let (Some(props), Some(obj)) = (s.get("properties").and_then(Value::as_object), v.as_object()) {
        for (k, val) in obj {
            match props.get(k) {
                Some(ps) => validate(ps, val, root, &format!("{path}.{k}"), errs),
                None => match s.get("additionalProperties") {
                    Some(Value::Bool(false)) => errs.push(format!("{path}: unknown field {k}")),
                    Some(ap) if ap.is_object() => validate(ap, val, root, &format!("{path}.{k}"), errs),
                    _ => {}
                },
            }
        }
    } else if let (Some(ap), Some(obj)) = (s.get("additionalProperties").filter(|a| a.is_object()), v.as_object()) {
        for (k, val) in obj {
            validate(ap, val, root, &format!("{path}.{k}"), errs);
        }
    }
    if let (Some(items), Some(arr)) = (s.get("items"), v.as_array()) {
        for (i, x) in arr.iter().enumerate() {
            validate(items, x, root, &format!("{path}[{i}]"), errs);
        }
    }
}

/// The `→` and `←` examples of the interfaces document, as in `doc_examples.rs`.
fn examples(doc: &str) -> Vec<(String, char, String)> {
    let mut out = Vec::new();
    let mut op = String::new();
    let mut in_block = false;
    let mut chunk: Option<(char, String)> = None;
    for line in doc.lines() {
        if line.starts_with("### 3.2 Response") {
            op = "remember".into();
        } else if let Some(rest) = line.strip_prefix("### 8.") {
            op = rest.split('`').nth(1).unwrap_or_default().to_string();
        } else if line.starts_with("## 9.") {
            break;
        }
        if line.trim() == "```json" {
            in_block = true;
            continue;
        }
        if in_block && line.trim() == "```" {
            in_block = false;
            if let Some((dir, text)) = chunk.take() {
                out.push((op.clone(), dir, text));
            }
            continue;
        }
        if !in_block || op.is_empty() {
            continue;
        }
        let t = line.trim_start();
        match t.chars().next().filter(|c| *c == '→' || *c == '←') {
            Some(a) => {
                if let Some((dir, text)) = chunk.take() {
                    out.push((op.clone(), dir, text));
                }
                chunk = Some((a, t[a.len_utf8()..].to_string()));
            }
            None => match chunk.as_mut() {
                Some((_, text)) => {
                    text.push('\n');
                    text.push_str(line);
                }
                None => chunk = Some(('←', line.to_string())),
            },
        }
    }
    out
}

#[test]
fn every_catalogue_example_validates_against_its_schema() {
    let doc = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/agent-memory-interfaces.md")).unwrap();
    let all = examples(&doc);
    assert!(all.len() >= 12, "found {} examples", all.len());
    let mut failures = Vec::new();
    for (op, dir, text) in &all {
        let spec = by_cli(op).unwrap_or_else(|| panic!("unknown operation {op}"));
        let s = schema::operation(spec);
        let v: Value = serde_json::from_str(text).unwrap_or_else(|e| panic!("{op}: {e}"));
        let which = if *dir == '→' { &s["request"] } else { &s["response"] };
        let mut errs = vec![];
        validate(which, &v, &s, "$", &mut errs);
        if !errs.is_empty() {
            failures.push(format!("{op} {dir}: {errs:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn the_schemas_refuse_what_the_codec_refuses() {
    let s = schema::operation(by_cli("remember").unwrap());
    let ok: Value = serde_json::json!({"meta": {"agent": "a"}, "input": {"text": "Billing tests fail on macOS", "kind": "fact"}});
    let mut e = vec![];
    validate(&s["request"], &ok, &s, "$", &mut e);
    assert!(e.is_empty(), "{e:?}");
    for bad in [
        serde_json::json!({"input": {"text": "x", "unknown_flag": 1}}),
        serde_json::json!({"input": {"text": 5}}),
        serde_json::json!({"input": {"text": "x", "kind": "unspecified"}}),
        serde_json::json!({"input": {"text": "x", "about": "not a list"}}),
        serde_json::json!({"meta": {"render": "xml"}, "input": {}}),
    ] {
        let mut e = vec![];
        validate(&s["request"], &bad, &s, "$", &mut e);
        assert!(!e.is_empty(), "{bad} should be refused");
    }
    // Every operation's own schema compiles to a closed set of defs with no dangling reference.
    for m in METHODS {
        let s = schema::operation(m);
        let text = s.to_string();
        for part in text.split("\"$ref\":\"#/$defs/").skip(1) {
            let key = part.split('"').next().unwrap();
            assert!(s["$defs"].get(key).is_some(), "{}: dangling {key}", m.cli);
        }
    }
}
