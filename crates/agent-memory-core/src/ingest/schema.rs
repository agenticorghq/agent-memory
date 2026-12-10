//! The `episode-extraction/1` output schema (ingestion §7.4) and the small JSON-Schema checker
//! that applies it (validator rules V1 and V2). The same text goes to the extractors, so the
//! validator and the model's constrained output can never drift apart.

use std::sync::OnceLock;

use serde_json::Value;

/// The schema id negotiated at claim.
pub const EPISODE_EXTRACTION_1: &str = "episode-extraction/1";

/// The schema text, as ingestion §7.4 gives it.
pub const EPISODE_EXTRACTION_1_SCHEMA: &str = r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "episode-extraction/1",
  "type": "object", "additionalProperties": false,
  "required": ["entities", "memories", "rule_proposals", "feedback", "opinion_updates", "watchpoints"],
  "properties": {
    "entities": { "type": "array", "maxItems": 100, "items": {
      "type": "object", "additionalProperties": false, "required": ["name", "kind", "match", "aliases"],
      "properties": {
        "name":    { "type": "string", "minLength": 1, "maxLength": 128 },
        "kind":    { "type": "string", "enum": ["person", "agent", "team", "organization", "project", "repo", "file",
                                                "document", "service", "library", "tool", "runtime", "database",
                                                "protocol", "concept", "place"] },
        "match":   { "type": ["string", "null"], "pattern": "^n[0-9]{1,3}$" },
        "aliases": { "type": "array", "maxItems": 8, "items": { "type": "string", "maxLength": 128 } } } } },
    "memories": { "type": "array", "maxItems": 50, "items": {
      "type": "object", "additionalProperties": false,
      "required": ["text", "kind", "about", "subject", "predicate", "object", "confidence",
                   "valid_from", "valid_to", "time_bounded", "stack", "evidence", "supersedes"],
      "properties": {
        "text":         { "type": "string", "minLength": 8, "maxLength": 500 },
        "kind":         { "type": "string", "enum": ["fact", "event", "lesson", "preference"] },
        "about":        { "type": "array", "maxItems": 8, "items": { "type": "string", "maxLength": 128 } },
        "subject":      { "type": ["string", "null"], "maxLength": 128 },
        "predicate":    { "type": ["string", "null"], "pattern": "^[A-Z][A-Z0-9_]{1,47}$" },
        "object":       { "type": ["string", "null"], "maxLength": 128 },
        "confidence":   { "type": "number", "minimum": 0, "maximum": 1 },
        "valid_from":   { "type": ["string", "null"], "format": "date-time" },
        "valid_to":     { "type": ["string", "null"], "format": "date-time" },
        "time_bounded": { "type": "boolean" },
        "stack":        { "type": ["string", "null"], "maxLength": 64 },
        "evidence":     { "type": "array", "minItems": 1, "maxItems": 20, "items": { "type": "integer", "minimum": 0 } },
        "supersedes":   { "type": "array", "maxItems": 5, "items": {
          "type": "object", "additionalProperties": false, "required": ["ref", "valid_to"],
          "properties": { "ref": { "type": "string", "pattern": "^c[0-9]{1,3}$" },
                          "valid_to": { "type": "string", "format": "date-time" } } } } } } },
    "rule_proposals": { "type": "array", "maxItems": 10, "items": {
      "type": "object", "additionalProperties": false, "required": ["text", "polarity", "target", "applies_to", "evidence"],
      "properties": {
        "text":       { "type": "string", "minLength": 8, "maxLength": 500 },
        "polarity":   { "type": "string", "enum": ["forbid", "require"] },
        "target":     { "type": "string", "maxLength": 128 },
        "applies_to": { "type": ["string", "null"], "maxLength": 128 },
        "evidence":   { "type": "array", "minItems": 1, "maxItems": 20, "items": { "type": "integer", "minimum": 0 } } } } },
    "feedback": { "type": "array", "maxItems": 10, "items": {
      "type": "object", "additionalProperties": false, "required": ["author", "polarity", "strength", "about", "evidence"],
      "properties": {
        "author":   { "type": "string", "pattern": "^n[0-9]{1,3}$" },
        "polarity": { "type": "string", "enum": ["praise", "correction", "rebuke"] },
        "strength": { "type": "number", "minimum": 0, "maximum": 1 },
        "about":    { "type": ["string", "null"], "maxLength": 500 },
        "evidence": { "type": "array", "minItems": 1, "maxItems": 5, "items": { "type": "integer", "minimum": 0 } } } } },
    "opinion_updates": { "type": "array", "maxItems": 20, "items": {
      "type": "object", "additionalProperties": false, "required": ["ref", "direction", "weight", "evidence"],
      "properties": {
        "ref":       { "type": "string", "pattern": "^c[0-9]{1,3}$" },
        "direction": { "type": "string", "enum": ["support", "contradict"] },
        "weight":    { "type": "number", "minimum": 0.05, "maximum": 0.5 },
        "evidence":  { "type": "array", "minItems": 1, "maxItems": 20, "items": { "type": "integer", "minimum": 0 } } } } },
    "watchpoints": { "type": "array", "maxItems": 10, "items": {
      "type": "object", "additionalProperties": false,
      "required": ["text", "on_entity", "on_file_glob", "on_tool", "one_shot", "evidence"],
      "properties": {
        "text":         { "type": "string", "minLength": 8, "maxLength": 500 },
        "on_entity":    { "type": ["string", "null"], "maxLength": 128 },
        "on_file_glob": { "type": ["string", "null"], "maxLength": 256 },
        "on_tool":      { "type": ["string", "null"], "maxLength": 64 },
        "one_shot":     { "type": "boolean" },
        "evidence":     { "type": "array", "minItems": 1, "maxItems": 20, "items": { "type": "integer", "minimum": 0 } } } } }
  }
}"#;

/// The parsed schema.
pub fn schema() -> &'static Value {
    static S: OnceLock<Value> = OnceLock::new();
    S.get_or_init(|| serde_json::from_str(EPISODE_EXTRACTION_1_SCHEMA).unwrap_or(Value::Null))
}

/// The sub-schema of a top-level array's items (`entities`, `memories`, ...).
pub fn items_schema(array: &str) -> Option<&'static Value> {
    schema().get("properties")?.get(array)?.get("items")
}

/// The sub-schema of a top-level property.
pub fn property(name: &str) -> Option<&'static Value> {
    schema().get("properties")?.get(name)
}

/// C4c: the `projection/1` output schema (ingestion §9.3). The validator is V17 in
/// `projection.rs` and `projection_rules.rs`; this text is what an extractor constrains its output to.
pub const PROJECTION_1_SCHEMA: &str = r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "projection/1",
  "type": "object", "additionalProperties": false,
  "required": ["memories"],
  "properties": {
    "document": { "type": "object", "additionalProperties": false, "required": ["text"],
      "properties": { "text": { "type": "string", "minLength": 8, "maxLength": 2000 } } },
    "memories": { "type": "array", "maxItems": 8, "items": {
      "type": "object", "additionalProperties": false, "required": ["text"],
      "properties": {
        "anchor": { "type": "string" },
        "kind": { "enum": ["fact", "event", "lesson", "preference"] },
        "text": { "type": "string", "minLength": 8, "maxLength": 2000 },
        "about": { "type": "array", "maxItems": 8, "items": { "type": "string", "maxLength": 128 } },
        "quote": { "type": "string", "maxLength": 4096 },
        "detail_excerpt": { "type": "string", "maxLength": 4096 },
        "supersedes": { "type": "array", "maxItems": 8, "items": { "type": "string" } },
        "importance": { "type": "number", "minimum": 0, "maximum": 1 } } } },
    "rules": { "type": "array", "maxItems": 8, "items": {
      "type": "object", "additionalProperties": false, "required": ["text", "polarity", "target", "quote"],
      "properties": {
        "anchor": { "type": "string" },
        "text": { "type": "string", "minLength": 1, "maxLength": 500 },
        "polarity": { "enum": ["forbid", "require"] },
        "target": { "type": "string", "minLength": 1, "maxLength": 128 },
        "applies_to": { "type": "string", "maxLength": 128 },
        "quote": { "type": "string", "minLength": 12, "maxLength": 4096 } } } }
  }
}"#;

/// C5: the `reflection/1` output schema (ingestion §8); V18 is `reflection.rs`.
pub const REFLECTION_1_SCHEMA: &str = r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "reflection/1",
  "type": "object", "additionalProperties": false,
  "required": ["insights"],
  "properties": {
    "insights": { "type": "array", "maxItems": 5, "items": {
      "type": "object", "additionalProperties": false, "required": ["text", "kind", "evidence"],
      "properties": {
        "text": { "type": "string", "minLength": 8, "maxLength": 2000 },
        "kind": { "enum": ["lesson", "fact", "preference"] },
        "about": { "type": "array", "maxItems": 8, "items": { "type": "string", "maxLength": 128 } },
        "evidence": { "type": "array", "minItems": 2, "maxItems": 30, "items": { "type": "string" } },
        "confidence": { "type": "number", "minimum": 0, "maximum": 1 },
        "core_candidate": { "type": "boolean" },
        "facet": { "enum": [null, "lesson", "style", "self_knowledge", "relationship"] },
        "counterpart": { "type": ["string", "null"] } } } }
  }
}"#;

/// The schema text for the `schema` operation and the extractors; `None` for an unknown id.
pub fn text_of(id: &str) -> Option<&'static str> {
    match id {
        EPISODE_EXTRACTION_1 => Some(EPISODE_EXTRACTION_1_SCHEMA),
        super::projection::PROJECTION_1 => Some(PROJECTION_1_SCHEMA),
        super::reflection::REFLECTION_1 => Some(REFLECTION_1_SCHEMA),
        _ => None,
    }
}

/// The three patterns of the schema, matched without a regex engine (no regex in the shipped
/// closure): `^n[0-9]{1,3}$`, `^c[0-9]{1,3}$` and `^[A-Z][A-Z0-9_]{1,47}$`.
fn pattern_ok(pattern: &str, s: &str) -> bool {
    let local = |prefix: char| {
        s.strip_prefix(prefix)
            .is_some_and(|d| (1..=3).contains(&d.len()) && d.bytes().all(|b| b.is_ascii_digit()))
    };
    match pattern {
        "^n[0-9]{1,3}$" => local('n'),
        "^c[0-9]{1,3}$" => local('c'),
        "^[A-Z][A-Z0-9_]{1,47}$" => {
            let b = s.as_bytes();
            (2..=48).contains(&b.len())
                && b[0].is_ascii_uppercase()
                && b.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
        }
        _ => true,
    }
}

fn type_ok(t: &str, v: &Value) -> bool {
    match t {
        "string" => v.is_string(),
        "number" => v.is_number(),
        "integer" => v.as_i64().is_some() || v.as_u64().is_some() || v.as_f64().is_some_and(|f| f.fract() == 0.0),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        _ => false,
    }
}

/// Checks `v` against `schema`; every violation is appended as `(path, reason)`.
pub fn check(schema: &Value, v: &Value, path: &str, out: &mut Vec<(String, String)>) {
    let mut bad = |reason: String| out.push((path.to_string(), reason));
    if let Some(t) = schema.get("type") {
        let ok = match t {
            Value::String(s) => type_ok(s, v),
            Value::Array(a) => a.iter().filter_map(Value::as_str).any(|s| type_ok(s, v)),
            _ => true,
        };
        if !ok {
            bad(format!("expected {}", t.to_string().replace('"', "")));
            return;
        }
    }
    if let Some(e) = schema.get("enum").and_then(Value::as_array) {
        if !e.contains(v) {
            bad("not one of the allowed values".into());
            return;
        }
    }
    if let Some(s) = v.as_str() {
        let n = s.chars().count() as u64;
        if schema.get("minLength").and_then(Value::as_u64).is_some_and(|m| n < m) {
            bad("too short".into());
        }
        if schema.get("maxLength").and_then(Value::as_u64).is_some_and(|m| n > m) {
            bad("too long".into());
        }
        if schema.get("pattern").and_then(Value::as_str).is_some_and(|p| !pattern_ok(p, s)) {
            bad("does not match the pattern".into());
        }
        if schema.get("format").and_then(Value::as_str) == Some("date-time") && agent_memory_proto::time::parse_rfc3339(s).is_err() {
            bad("not an RFC 3339 date-time".into());
        }
    }
    if let Some(x) = v.as_f64() {
        if schema.get("minimum").and_then(Value::as_f64).is_some_and(|m| x < m) {
            bad("below the minimum".into());
        }
        if schema.get("maximum").and_then(Value::as_f64).is_some_and(|m| x > m) {
            bad("above the maximum".into());
        }
    }
    if let Some(a) = v.as_array() {
        if schema.get("minItems").and_then(Value::as_u64).is_some_and(|m| (a.len() as u64) < m) {
            bad("too few items".into());
        }
        if schema.get("maxItems").and_then(Value::as_u64).is_some_and(|m| (a.len() as u64) > m) {
            bad("too many items".into());
        }
        if let Some(items) = schema.get("items") {
            for (i, x) in a.iter().enumerate() {
                check(items, x, &format!("{path}[{i}]"), out);
            }
        }
    }
    if let Some(o) = v.as_object() {
        if let Some(req) = schema.get("required").and_then(Value::as_array) {
            for k in req.iter().filter_map(Value::as_str) {
                if !o.contains_key(k) {
                    out.push((format!("{path}.{k}"), "missing".into()));
                }
            }
        }
        let props = schema.get("properties").and_then(Value::as_object);
        if schema.get("additionalProperties") == Some(&Value::Bool(false)) {
            for k in o.keys() {
                if !props.is_some_and(|p| p.contains_key(k)) {
                    out.push((format!("{path}.{k}"), "not allowed".into()));
                }
            }
        }
        if let Some(props) = props {
            for (k, sub) in props {
                if let Some(x) = o.get(k) {
                    check(sub, x, &format!("{path}.{k}"), out);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_projection_schema_parses() {
        let v: Value = serde_json::from_str(PROJECTION_1_SCHEMA).unwrap();
        assert_eq!(v["$id"], "projection/1");
        let v: Value = serde_json::from_str(REFLECTION_1_SCHEMA).unwrap();
        assert_eq!(v["$id"], "reflection/1");
    }

    #[test]
    fn the_schema_parses_and_checks() {
        assert!(schema().is_object());
        let ok: Value = serde_json::from_str(
            r#"{"entities":[],"memories":[],"rule_proposals":[],"feedback":[],"opinion_updates":[],"watchpoints":[]}"#,
        )
        .unwrap();
        let mut out = vec![];
        check(schema(), &ok, "$", &mut out);
        assert!(out.is_empty(), "{out:?}");
        let bad: Value = serde_json::from_str(r#"{"entities":[{"name":"","kind":"x","match":"n1000","aliases":[]}],"extra":1}"#).unwrap();
        let mut out = vec![];
        check(schema(), &bad, "$", &mut out);
        let paths: Vec<&str> = out.iter().map(|x| x.0.as_str()).collect();
        for want in [
            "$.entities[0].name",
            "$.entities[0].kind",
            "$.entities[0].match",
            "$.extra",
            "$.memories",
        ] {
            assert!(paths.contains(&want), "{want} in {paths:?}");
        }
    }

    #[test]
    fn patterns_without_a_regex_engine() {
        assert!(pattern_ok("^n[0-9]{1,3}$", "n12") && !pattern_ok("^n[0-9]{1,3}$", "n1234") && !pattern_ok("^n[0-9]{1,3}$", "n"));
        assert!(pattern_ok("^[A-Z][A-Z0-9_]{1,47}$", "USES_ALGORITHM") && !pattern_ok("^[A-Z][A-Z0-9_]{1,47}$", "Uses"));
    }
}
