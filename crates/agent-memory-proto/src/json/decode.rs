//! AMP-JSON → protobuf bytes, strictly: unknown fields, wrong JSON types, out-of-range numbers,
//! unknown or `unspecified` enum words, two members of one oneof are refused, naming the field.

use serde_json::Value;

use super::wire::{self, put_len, put_tag, put_varint};
use super::{index, JsonError, TIMESTAMP};
use crate::descriptor::{Field, Kind};

fn err(path: &str, message: impl Into<String>) -> JsonError {
    JsonError {
        field: if path.is_empty() { None } else { Some(path.to_string()) },
        message: message.into(),
    }
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

/// Short, printable form of a word from the input for an error message.
fn shown(s: &str) -> String {
    let t: String = s.chars().filter(|c| !c.is_control()).take(48).collect();
    format!("{t:?}")
}

/// Encodes the JSON object `v` as the message `full_name`.
pub fn message(full_name: &str, v: &Value, path: &str) -> Result<Vec<u8>, JsonError> {
    let msg = index()
        .message(full_name)
        .ok_or_else(|| err(path, format!("unknown message {full_name}")))?;
    let Value::Object(obj) = v else {
        return Err(err(path, "expected an object"));
    };
    let mut out = Vec::new();
    let mut oneofs_set: Vec<i32> = Vec::new();
    for (key, value) in obj {
        let fpath = join(path, key);
        let field = msg
            .fields
            .iter()
            .find(|f| f.name == *key)
            .ok_or_else(|| err(&fpath, "unknown field"))?;
        if value.is_null() {
            continue;
        }
        if let Some(o) = field.oneof {
            if oneofs_set.contains(&o) {
                let name = msg.oneofs.get(o as usize).map(String::as_str).unwrap_or("oneof");
                return Err(err(&fpath, format!("only one field of {name} may be set")));
            }
            oneofs_set.push(o);
        }
        put_field(field, value, &fpath, &mut out)?;
    }
    Ok(out)
}

fn put_field(field: &Field, value: &Value, path: &str, out: &mut Vec<u8>) -> Result<(), JsonError> {
    if let Some(entry) = &field.map_entry {
        let Value::Object(map) = value else {
            return Err(err(path, "expected an object (map)"));
        };
        let msg = index().message(entry).ok_or_else(|| err(path, "unknown map entry"))?;
        let (kf, vf) = (&msg.fields[0], &msg.fields[1]);
        for (k, v) in map {
            let epath = join(path, k);
            if v.is_null() {
                return Err(err(&epath, "null map value"));
            }
            let mut entry_bytes = Vec::new();
            put_map_key(kf, k, &epath, &mut entry_bytes)?;
            put_single(&vf.kind, vf.number, v, &epath, &mut entry_bytes)?;
            put_len(out, field.number, &entry_bytes);
        }
        return Ok(());
    }
    if field.repeated {
        let Value::Array(items) = value else {
            return Err(err(path, "expected an array"));
        };
        for (i, item) in items.iter().enumerate() {
            let ipath = format!("{path}[{i}]");
            if item.is_null() {
                return Err(err(&ipath, "null list element"));
            }
            put_single(&field.kind, field.number, item, &ipath, out)?;
        }
        return Ok(());
    }
    put_single(&field.kind, field.number, value, path, out)
}

fn put_map_key(kf: &Field, key: &str, path: &str, out: &mut Vec<u8>) -> Result<(), JsonError> {
    match kf.kind {
        Kind::String => put_len(out, 1, key.as_bytes()),
        Kind::Bool => {
            let b = match key {
                "true" => true,
                "false" => false,
                _ => return Err(err(path, "map key must be true or false")),
            };
            put_tag(out, 1, 0);
            put_varint(out, u64::from(b));
        }
        _ => {
            let n: Value = key
                .parse::<i64>()
                .map(Value::from)
                .or_else(|_| key.parse::<u64>().map(Value::from))
                .map_err(|_| err(path, "map key must be an integer"))?;
            put_single(&kf.kind, 1, &n, path, out)?;
        }
    }
    Ok(())
}

// Decided in round 13 (was a SPEC note of E0): interfaces §3.3 — the strict profile takes integers only as JSON numbers (64-bit ones
// included, rule 4: no quoted integers) and enum values only as their AMP-JSON word.
fn int(v: &Value, path: &str, min: i128, max: i128) -> Result<i128, JsonError> {
    let n = v
        .as_i64()
        .map(i128::from)
        .or_else(|| v.as_u64().map(i128::from))
        .ok_or_else(|| err(path, "expected an integer"))?;
    if n < min || n > max {
        return Err(err(path, "integer out of range"));
    }
    Ok(n)
}

fn put_single(kind: &Kind, number: u32, v: &Value, path: &str, out: &mut Vec<u8>) -> Result<(), JsonError> {
    match kind {
        Kind::Message(name) if name == TIMESTAMP => {
            let (secs, nanos) = match v {
                Value::String(s) => {
                    crate::time::parse_rfc3339(s).map_err(|_| err(path, "expected an RFC 3339 time or Unix milliseconds"))?
                }
                Value::Number(_) => {
                    let ms = int(v, path, i128::from(crate::time::MIN_MS), i128::from(crate::time::MAX_MS) - 1)? as i64;
                    (ms.div_euclid(1000), (ms.rem_euclid(1000) * 1_000_000) as i32)
                }
                _ => return Err(err(path, "expected an RFC 3339 time or Unix milliseconds")),
            };
            let ms = secs * 1000 + i64::from(nanos / 1_000_000);
            if !(crate::time::MIN_MS..crate::time::MAX_MS).contains(&ms) {
                return Err(err(path, "time out of range"));
            }
            let mut ts = Vec::new();
            if secs != 0 {
                put_tag(&mut ts, 1, 0);
                put_varint(&mut ts, secs as u64);
            }
            if nanos != 0 {
                put_tag(&mut ts, 2, 0);
                put_varint(&mut ts, nanos as i64 as u64);
            }
            put_len(out, number, &ts);
        }
        Kind::Message(name) => {
            let bytes = message(name, v, path)?;
            put_len(out, number, &bytes);
        }
        Kind::Enum(name) => {
            let Value::String(word) = v else {
                return Err(err(path, "expected an enum word"));
            };
            let e = index().enumeration(name).ok_or_else(|| err(path, "unknown enum"))?;
            match e.number(word) {
                Some(n) if n != 0 => {
                    put_tag(out, number, 0);
                    put_varint(out, n as i64 as u64);
                }
                _ => return Err(err(path, format!("unknown value {}", shown(word)))),
            }
        }
        Kind::String => {
            let Value::String(s) = v else {
                return Err(err(path, "expected a string"));
            };
            put_len(out, number, s.as_bytes());
        }
        Kind::Bytes => {
            let Value::String(s) = v else {
                return Err(err(path, "expected base64"));
            };
            let b = wire::base64_decode(s).map_err(|e| err(path, e))?;
            put_len(out, number, &b);
        }
        Kind::Bool => {
            let Value::Bool(b) = v else {
                return Err(err(path, "expected true or false"));
            };
            put_tag(out, number, 0);
            put_varint(out, u64::from(*b));
        }
        Kind::Double | Kind::Float => {
            let f = match v {
                Value::Number(n) => n.as_f64().ok_or_else(|| err(path, "expected a number"))?,
                _ => return Err(err(path, "expected a number")),
            };
            if matches!(kind, Kind::Double) {
                put_tag(out, number, 1);
                out.extend_from_slice(&f.to_bits().to_le_bytes());
            } else {
                if f.abs() > f64::from(f32::MAX) {
                    return Err(err(path, "number out of range"));
                }
                put_tag(out, number, 5);
                out.extend_from_slice(&(f as f32).to_bits().to_le_bytes());
            }
        }
        _ => put_integer(kind, number, v, path, out)?,
    }
    Ok(())
}

fn put_integer(kind: &Kind, number: u32, v: &Value, path: &str, out: &mut Vec<u8>) -> Result<(), JsonError> {
    let (i32min, i32max) = (i128::from(i32::MIN), i128::from(i32::MAX));
    let (i64min, i64max) = (i128::from(i64::MIN), i128::from(i64::MAX));
    match kind {
        Kind::Int32 | Kind::Int64 | Kind::Uint32 | Kind::Uint64 | Kind::Sint32 | Kind::Sint64 => {
            let encoded = match kind {
                Kind::Int32 => int(v, path, i32min, i32max)? as i64 as u64,
                Kind::Int64 => int(v, path, i64min, i64max)? as i64 as u64,
                Kind::Uint32 => int(v, path, 0, i128::from(u32::MAX))? as u64,
                Kind::Uint64 => int(v, path, 0, i128::from(u64::MAX))? as u64,
                Kind::Sint32 => wire::zigzag32(int(v, path, i32min, i32max)? as i32),
                _ => wire::zigzag64(int(v, path, i64min, i64max)? as i64),
            };
            put_tag(out, number, 0);
            put_varint(out, encoded);
        }
        Kind::Fixed32 | Kind::Sfixed32 => {
            let n = match kind {
                Kind::Fixed32 => int(v, path, 0, i128::from(u32::MAX))? as u32,
                _ => int(v, path, i32min, i32max)? as i32 as u32,
            };
            put_tag(out, number, 5);
            out.extend_from_slice(&n.to_le_bytes());
        }
        _ => {
            let n = match kind {
                Kind::Fixed64 => int(v, path, 0, i128::from(u64::MAX))? as u64,
                _ => int(v, path, i64min, i64max)? as i64 as u64,
            };
            put_tag(out, number, 1);
            out.extend_from_slice(&n.to_le_bytes());
        }
    }
    Ok(())
}
