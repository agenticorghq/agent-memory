//! The protobuf wire format, as far as the AMP-JSON codec needs it, and base64.

/// One field value as it appears on the wire.
#[derive(Debug, Clone, Copy)]
pub enum Raw<'a> {
    Varint(u64),
    I64(u64),
    I32(u32),
    Len(&'a [u8]),
}

fn get_varint(b: &[u8], at: &mut usize) -> Result<u64, String> {
    let mut v: u64 = 0;
    for shift in (0..64).step_by(7) {
        let byte = *b.get(*at).ok_or("truncated varint")?;
        *at += 1;
        v |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Ok(v);
        }
    }
    Err("varint too long".into())
}

/// Parses a message's bytes into `(field number, value)` pairs, in wire order.
pub fn parse(b: &[u8]) -> Result<Vec<(u32, Raw<'_>)>, String> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < b.len() {
        let key = get_varint(b, &mut at)?;
        let number = u32::try_from(key >> 3).map_err(|_| "bad field number")?;
        let raw = match key & 7 {
            0 => Raw::Varint(get_varint(b, &mut at)?),
            1 => {
                let s = b.get(at..at + 8).ok_or("truncated fixed64")?;
                at += 8;
                Raw::I64(u64::from_le_bytes(s.try_into().map_err(|_| "fixed64")?))
            }
            2 => {
                let n = usize::try_from(get_varint(b, &mut at)?).map_err(|_| "length")?;
                let s = b.get(at..at.checked_add(n).ok_or("length")?).ok_or("truncated bytes")?;
                at += n;
                Raw::Len(s)
            }
            5 => {
                let s = b.get(at..at + 4).ok_or("truncated fixed32")?;
                at += 4;
                Raw::I32(u32::from_le_bytes(s.try_into().map_err(|_| "fixed32")?))
            }
            w => return Err(format!("unsupported wire type {w}")),
        };
        out.push((number, raw));
    }
    Ok(out)
}

/// Splits a packed repeated scalar into its values.
pub fn unpack(b: &[u8], wire: u8) -> Result<Vec<Raw<'_>>, String> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < b.len() {
        out.push(match wire {
            0 => Raw::Varint(get_varint(b, &mut at)?),
            1 => {
                let s = b.get(at..at + 8).ok_or("truncated packed fixed64")?;
                at += 8;
                Raw::I64(u64::from_le_bytes(s.try_into().map_err(|_| "fixed64")?))
            }
            _ => {
                let s = b.get(at..at + 4).ok_or("truncated packed fixed32")?;
                at += 4;
                Raw::I32(u32::from_le_bytes(s.try_into().map_err(|_| "fixed32")?))
            }
        });
    }
    Ok(out)
}

pub fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

pub fn put_tag(out: &mut Vec<u8>, number: u32, wire: u8) {
    put_varint(out, (u64::from(number) << 3) | u64::from(wire));
}

pub fn put_len(out: &mut Vec<u8>, number: u32, bytes: &[u8]) {
    put_tag(out, number, 2);
    put_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

pub fn zigzag32(v: i32) -> u64 {
    u64::from(((v << 1) ^ (v >> 31)) as u32)
}

pub fn zigzag64(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

pub fn unzigzag(v: u64) -> i64 {
    ((v >> 1) as i64) ^ -((v & 1) as i64)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding (proto3 JSON for `bytes`).
pub fn base64_encode(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for chunk in b.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                s.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// Standard or URL-safe base64, padding optional.
pub fn base64_decode(s: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut bits = 0;
    let trimmed = s.trim_end_matches('=');
    for c in trimmed.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return Err("invalid base64".into()),
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    if trimmed.len() % 4 == 1 {
        return Err("invalid base64 length".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trip() {
        for b in [&b""[..], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar", &[0xff, 0xfe, 0x00]] {
            assert_eq!(base64_decode(&base64_encode(b)).unwrap(), b);
        }
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_decode("Zm8").unwrap(), b"fo");
    }

    #[test]
    fn zigzag() {
        for v in [0i64, -1, 1, i64::MIN, i64::MAX] {
            assert_eq!(unzigzag(zigzag64(v)), v);
        }
        assert_eq!(unzigzag(zigzag32(-5)), -5);
    }
}
