//! JSON Schemas (2020-12) of every operation, generated from the committed descriptor set
//! (interfaces §2.3; `agent-memoryd schema <op>`, MCP tool definitions, the HTTP API's discovery).
//!
//! The schemas describe AMP-JSON (§3.3): proto field names, enum words, 64-bit integers as JSON
//! numbers, timestamps as RFC 3339 text (or Unix milliseconds on input), every declared field
//! present on output (`null` when unset), unknown input fields refused (`additionalProperties:
//! false`). A message type is defined once under `$defs` and referenced.

use serde_json::{json, Map, Value};

use crate::catalogue::{MethodSpec, METHODS};
use crate::descriptor::{index, Kind};

const DRAFT: &str = "https://json-schema.org/draft/2020-12/schema";

fn def_key(full_name: &str) -> String {
    full_name.strip_prefix("agentmemory.v1.").unwrap_or(full_name).to_string()
}

fn nullable(inner: Value) -> Value {
    json!({"anyOf": [inner, {"type": "null"}]})
}

fn scalar(kind: &Kind, defs: &mut Map<String, Value>) -> Value {
    match kind {
        Kind::Double | Kind::Float => json!({"type": "number"}),
        Kind::Int64 | Kind::Int32 | Kind::Sint32 | Kind::Sint64 | Kind::Sfixed32 | Kind::Sfixed64 => json!({"type": "integer"}),
        Kind::Uint64 | Kind::Uint32 | Kind::Fixed32 | Kind::Fixed64 => json!({"type": "integer", "minimum": 0}),
        Kind::Bool => json!({"type": "boolean"}),
        Kind::String => json!({"type": "string"}),
        Kind::Bytes => json!({"type": "string", "contentEncoding": "base64"}),
        Kind::Enum(name) => {
            let words: Vec<&str> = index()
                .enumeration(name)
                .map(|e| e.values.iter().filter(|(n, _)| *n != 0).map(|(_, w)| w.as_str()).collect())
                .unwrap_or_default();
            nullable(json!({"enum": words}))
        }
        Kind::Message(name) if name == super::TIMESTAMP => json!({"type": ["string", "integer"]}),
        Kind::Message(name) => {
            message(name, defs);
            json!({"$ref": format!("#/$defs/{}", def_key(name))})
        }
    }
}

/// Defines a message under `$defs` (once) and returns nothing; refer to it by `#/$defs/<key>`.
fn message(full_name: &str, defs: &mut Map<String, Value>) {
    let key = def_key(full_name);
    if defs.contains_key(&key) {
        return;
    }
    // Reserve the key first, so a recursive message terminates.
    defs.insert(key.clone(), Value::Null);
    let Some(msg) = index().message(full_name) else {
        defs.insert(key, json!({}));
        return;
    };
    let mut props = Map::new();
    for f in &msg.fields {
        let schema = if let Some(entry) = &f.map_entry {
            let value = index()
                .message(entry)
                .and_then(|e| e.fields.get(1))
                .map(|v| scalar(&v.kind, defs))
                .unwrap_or(json!({}));
            json!({"type": "object", "additionalProperties": value})
        } else if f.repeated {
            json!({"type": "array", "items": scalar(&f.kind, defs)})
        } else {
            let s = scalar(&f.kind, defs);
            if f.presence {
                nullable(s)
            } else {
                s
            }
        };
        props.insert(f.name.clone(), schema);
    }
    defs.insert(key, json!({"type": "object", "properties": props, "additionalProperties": false}));
}

fn reference(full_name: &str, defs: &mut Map<String, Value>) -> Value {
    message(full_name, defs);
    json!({"$ref": format!("#/$defs/{}", def_key(full_name))})
}

/// The schemas of one operation: the request (`{meta, input}`), the response envelope
/// (`{ok, data, meta, error}`), and the input and output alone.
pub fn operation(spec: &MethodSpec) -> Value {
    let mut defs = Map::new();
    let request = reference(spec.request, &mut defs);
    // The response envelope adds the synthesized `ok` (interfaces §3.2).
    let response = reference(spec.response, &mut defs);
    if let Some(Value::Object(r)) = defs.get_mut(&def_key(spec.response)) {
        if let Some(Value::Object(props)) = r.get_mut("properties") {
            props.insert("ok".into(), json!({"type": "boolean"}));
        }
    }
    let input = reference(spec.input, &mut defs);
    let output = if spec.output.is_empty() {
        Value::Null
    } else {
        reference(spec.output, &mut defs)
    };
    json!({
        "$schema": DRAFT,
        "operation": spec.cli,
        "method": spec.path(),
        "path": spec.route(),
        "role": spec.role.as_str_name().trim_start_matches("ROLE_").to_ascii_lowercase(),
        "phase": spec.phase,
        "writes": spec.writes,
        "streaming": spec.streaming,
        "request": request,
        "response": response,
        "input": input,
        "output": output,
        "$defs": defs,
    })
}

/// Every operation, in catalogue order (`schema all`).
pub fn all() -> Value {
    json!({
        "$schema": DRAFT,
        "protocol": "agentmemory.v1",
        "operations": METHODS.iter().map(operation).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::by_cli;

    #[test]
    fn remember_schema_names_its_fields_and_enum_words() {
        let s = operation(by_cli("remember").unwrap());
        assert_eq!(s["path"], "/v1/remember");
        assert_eq!(s["role"], "agent");
        let input = &s["$defs"]["RememberInput"];
        assert_eq!(input["additionalProperties"], false);
        assert!(input["properties"]["text"].is_object());
        let kinds = &input["properties"]["kind"]["anyOf"][0]["anyOf"][0]["enum"];
        assert!(kinds.as_array().unwrap().iter().any(|w| w == "fact"));
        assert!(!kinds
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().is_some_and(|w| w.contains("unspecified"))));
        assert!(s["$defs"]["RememberResponse"]["properties"]["ok"].is_object());
    }

    #[test]
    fn every_operation_has_a_schema() {
        let v = all();
        assert_eq!(v["operations"].as_array().unwrap().len(), METHODS.len());
        for op in v["operations"].as_array().unwrap() {
            assert!(op["$defs"].as_object().is_some_and(|d| !d.is_empty()), "{}", op["operation"]);
            assert!(op["$defs"].as_object().unwrap().values().all(|d| !d.is_null()));
        }
    }
}
