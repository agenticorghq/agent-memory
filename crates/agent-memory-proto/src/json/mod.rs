//! AMP-JSON (interfaces §3.3): the proto3 JSON mapping with a fixed profile, driven by the
//! committed descriptor set rather than hand-written per message.
//!
//! 1. Field names are the proto names (`snake_case`).
//! 2. Enum values print lower case without the enum prefix; `*_UNSPECIFIED` is never printed
//!    (`null`) and is refused on input.
//! 3. Every declared field is printed, in declaration order; unset fields with presence print
//!    `null`, empty repeated fields `[]`, empty maps `{}`.
//! 4. 64-bit integers print as JSON numbers.
//! 5. Timestamps print as RFC 3339 UTC with milliseconds; inputs take RFC 3339 or Unix ms.
//! 6. Unknown input fields are refused with the field's path.
//!
//! Encoding works on the protobuf bytes of a message (`prost` encodes, the descriptor names the
//! fields); decoding writes protobuf bytes that `prost` then decodes, so the two directions share
//! the type definitions and cannot drift from the IDL.

mod decode;
mod encode;
pub mod schema;
mod value;
pub mod wire;

pub use value::Json;

/// The full name of the timestamp type, printed and parsed as a string.
pub const TIMESTAMP: &str = "google.protobuf.Timestamp";

/// A refused input (or an internal encoding failure).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonError {
    /// The path of the offending field (`input.triple.subject`, `meta.act_as`, `about[2]`).
    pub field: Option<String>,
    /// One line, no stored content.
    pub message: String,
}

impl std::fmt::Display for JsonError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.field {
            Some(field) => write!(f, "{field}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for JsonError {}

/// AMP-JSON of the encoded message `bytes` of type `full_name`.
pub fn encode(full_name: &str, bytes: &[u8]) -> Result<Json, JsonError> {
    encode::message(full_name, bytes).map_err(|message| JsonError { field: None, message })
}

/// Protobuf bytes of the message of type `full_name` written in AMP-JSON.
pub fn decode(full_name: &str, value: &serde_json::Value) -> Result<Vec<u8>, JsonError> {
    decode::message(full_name, value, "")
}

/// AMP-JSON of a typed message.
pub fn to_json<M: prost::Message + prost::Name>(m: &M) -> Json {
    encode(&M::full_name(), &m.encode_to_vec()).expect("a prost message encodes to AMP-JSON")
}

/// A typed message from AMP-JSON.
pub fn from_json<M: prost::Message + prost::Name + Default>(v: &serde_json::Value) -> Result<M, JsonError> {
    let bytes = decode(&M::full_name(), v)?;
    M::decode(bytes.as_slice()).map_err(|e| JsonError {
        field: None,
        message: format!("decode: {e}"),
    })
}

/// A typed message from AMP-JSON text.
pub fn from_str<M: prost::Message + prost::Name + Default>(s: &str) -> Result<M, JsonError> {
    let v: serde_json::Value = serde_json::from_str(s).map_err(|e| JsonError {
        field: None,
        message: format!("not JSON: {e}"),
    })?;
    from_json(&v)
}

fn index() -> &'static crate::descriptor::Index {
    crate::descriptor::index()
}
