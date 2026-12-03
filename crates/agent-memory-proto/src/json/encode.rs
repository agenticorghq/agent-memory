//! Protobuf bytes → AMP-JSON.

use super::wire::{self, Raw};
use super::{index, Json, TIMESTAMP};
use crate::descriptor::{Field, Kind};

/// The AMP-JSON object of a message.
pub fn message(full_name: &str, bytes: &[u8]) -> Result<Json, String> {
    let msg = index().message(full_name).ok_or_else(|| format!("unknown message {full_name}"))?;
    let raws = wire::parse(bytes)?;
    let mut out = Vec::with_capacity(msg.fields.len());
    for field in &msg.fields {
        let values: Vec<Raw<'_>> = raws.iter().filter(|(n, _)| *n == field.number).map(|(_, r)| *r).collect();
        out.push((field.name.clone(), field_value(field, &values)?));
    }
    Ok(Json::Object(out))
}

fn field_value(field: &Field, values: &[Raw<'_>]) -> Result<Json, String> {
    if let Some(entry) = &field.map_entry {
        return map_value(entry, values);
    }
    if field.repeated {
        let mut items = Vec::new();
        for raw in values {
            match (raw, packed_wire(&field.kind)) {
                (Raw::Len(b), Some(w)) => {
                    for r in wire::unpack(b, w)? {
                        items.push(single(&field.kind, r)?);
                    }
                }
                _ => items.push(single(&field.kind, *raw)?),
            }
        }
        return Ok(Json::Array(items));
    }
    match values.last() {
        Some(raw) => single(&field.kind, *raw),
        None if field.presence => Ok(Json::Null),
        None => Ok(default(&field.kind)),
    }
}

fn map_value(entry: &str, values: &[Raw<'_>]) -> Result<Json, String> {
    let msg = index().message(entry).ok_or("unknown map entry")?;
    let (kf, vf) = (&msg.fields[0], &msg.fields[1]);
    let mut out: Vec<(String, Json)> = Vec::new();
    for raw in values {
        let Raw::Len(b) = raw else {
            return Err("map entry is not length-delimited".into());
        };
        let parts = wire::parse(b)?;
        let key: Vec<Raw<'_>> = parts.iter().filter(|(n, _)| *n == 1).map(|(_, r)| *r).collect();
        let val: Vec<Raw<'_>> = parts.iter().filter(|(n, _)| *n == 2).map(|(_, r)| *r).collect();
        let key = match field_value(kf, &key)? {
            Json::String(s) => s,
            Json::Number(n) => n,
            Json::Bool(b) => b.to_string(),
            _ => return Err("bad map key".into()),
        };
        let mut value = field_value(vf, &val)?;
        if value == Json::Null {
            value = default(&vf.kind);
        }
        out.retain(|(k, _)| *k != key);
        out.push((key, value));
    }
    Ok(Json::Object(out))
}

fn packed_wire(kind: &Kind) -> Option<u8> {
    match kind {
        Kind::String | Kind::Bytes | Kind::Message(_) => None,
        Kind::Double | Kind::Fixed64 | Kind::Sfixed64 => Some(1),
        Kind::Float | Kind::Fixed32 | Kind::Sfixed32 => Some(5),
        _ => Some(0),
    }
}

// Decided in round 13 (was a SPEC note of E0): interfaces §3.3 rules 2-3 — a non-optional enum field left at its zero value prints
// `null` (its `*_UNSPECIFIED` is never printed); an empty map prints `{}`; every member of a
// oneof is printed, `null` when not the one set.
fn default(kind: &Kind) -> Json {
    match kind {
        Kind::Bool => Json::Bool(false),
        Kind::String | Kind::Bytes => Json::String(String::new()),
        // An enum's zero value is *_UNSPECIFIED, which is never printed.
        Kind::Enum(_) | Kind::Message(_) => Json::Null,
        _ => Json::Number("0".into()),
    }
}

fn num(v: impl ToString) -> Json {
    Json::Number(v.to_string())
}

fn float(v: f64, text: String) -> Json {
    if v.is_finite() {
        Json::Number(text)
    } else if v.is_nan() {
        Json::String("NaN".into())
    } else if v > 0.0 {
        Json::String("Infinity".into())
    } else {
        Json::String("-Infinity".into())
    }
}

fn single(kind: &Kind, raw: Raw<'_>) -> Result<Json, String> {
    Ok(match (kind, raw) {
        (Kind::Int32, Raw::Varint(v)) => num(v as i64 as i32),
        (Kind::Int64, Raw::Varint(v)) => num(v as i64),
        (Kind::Uint32, Raw::Varint(v)) => num(v as u32),
        (Kind::Uint64, Raw::Varint(v)) => num(v),
        (Kind::Sint32, Raw::Varint(v)) => num(wire::unzigzag(v) as i32),
        (Kind::Sint64, Raw::Varint(v)) => num(wire::unzigzag(v)),
        (Kind::Bool, Raw::Varint(v)) => Json::Bool(v != 0),
        (Kind::Enum(name), Raw::Varint(v)) => {
            let n = v as i64 as i32;
            let e = index().enumeration(name).ok_or_else(|| format!("unknown enum {name}"))?;
            match e.word(n) {
                _ if n == 0 => Json::Null,
                Some(word) => Json::String(word.to_string()),
                None => num(n),
            }
        }
        (Kind::Double, Raw::I64(v)) => {
            let f = f64::from_bits(v);
            float(f, f.to_string())
        }
        (Kind::Fixed64, Raw::I64(v)) => num(v),
        (Kind::Sfixed64, Raw::I64(v)) => num(v as i64),
        (Kind::Float, Raw::I32(v)) => {
            let f = f32::from_bits(v);
            float(f64::from(f), f.to_string())
        }
        (Kind::Fixed32, Raw::I32(v)) => num(v),
        (Kind::Sfixed32, Raw::I32(v)) => num(v as i32),
        (Kind::String, Raw::Len(b)) => Json::String(String::from_utf8(b.to_vec()).map_err(|_| "invalid UTF-8")?),
        (Kind::Bytes, Raw::Len(b)) => Json::String(wire::base64_encode(b)),
        (Kind::Message(name), Raw::Len(b)) if name == TIMESTAMP => timestamp(b)?,
        (Kind::Message(name), Raw::Len(b)) => message(name, b)?,
        (k, r) => return Err(format!("wire type mismatch for {k:?}: {r:?}")),
    })
}

fn timestamp(b: &[u8]) -> Result<Json, String> {
    let (mut seconds, mut nanos) = (0i64, 0i64);
    for (n, raw) in wire::parse(b)? {
        match (n, raw) {
            (1, Raw::Varint(v)) => seconds = v as i64,
            (2, Raw::Varint(v)) => nanos = i64::from(v as i64 as i32),
            _ => {}
        }
    }
    let ms = seconds
        .checked_mul(1000)
        .and_then(|s| s.checked_add(nanos.div_euclid(1_000_000)))
        .ok_or("timestamp out of range")?;
    if !(crate::time::MIN_MS..crate::time::MAX_MS).contains(&ms) {
        return Err("timestamp out of range".into());
    }
    Ok(Json::String(crate::time::format_ms(ms)))
}
