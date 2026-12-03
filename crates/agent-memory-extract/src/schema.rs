//! The schema as a provider accepts it. Structured-output endpoints take a subset of JSON Schema;
//! the constraints they reject are removed here and enforced by the engine's validator (V1, V2)
//! instead, so nothing is lost: an out-of-range value is rejected at submit.

use serde_json::Value;

/// What the Messages API's constrained decoding does not take (bounds on strings, numbers and
/// arrays); Chat Completions strict mode takes the whole schema (probed live).
pub const ANTHROPIC_DROP: &[&str] = &[
    "$schema",
    "$id",
    "minLength",
    "maxLength",
    "minimum",
    "maximum",
    "minItems",
    "maxItems",
];
/// Chat Completions needs nothing removed.
pub const OPENAI_DROP: &[&str] = &[];

/// `schema` without the keywords in `drop`, recursively.
pub fn without(schema: &Value, drop: &[&str]) -> Value {
    match schema {
        Value::Object(o) => Value::Object(
            o.iter()
                .filter(|(k, _)| !drop.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), without(v, drop)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(|v| without(v, drop)).collect()),
        v => v.clone(),
    }
}

/// The schema for a provider, without the keywords in `drop`.
pub fn for_provider(schema_json: &str, drop: &[&str]) -> Result<Value, crate::Error> {
    let v: Value = serde_json::from_str(schema_json).map_err(|_| crate::Error::new("the schema is not JSON", false))?;
    Ok(without(&v, drop))
}
