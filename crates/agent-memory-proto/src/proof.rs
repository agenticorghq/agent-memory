//! Key proofs (access §6.4, protocol gap G7): the canonical bytes a device or admin key signs,
//! and the P-256 `SubjectPublicKeyInfo` helpers shared by the light CLI and the server.
//!
//! Every field is prefixed with its length (u16, big-endian), so no two different proofs share
//! the same bytes; the one fixed-width field, the time, is a u64 big-endian Unix millisecond
//! count. The signature is ECDSA P-256 with SHA-256 over these bytes, a fixed 64-byte `r ‖ s`
//! (never DER).

/// The label of an authentication proof.
pub const AUTH_LABEL: &str = "agent-memory-auth/1";
/// The label of a proof over a Unix-socket challenge: a different label from the TLS exporter's, so
/// a fake socket cannot relay the challenge it hands out to the real server's TLS listener and
/// have the CLI's signature accepted there (audit finding 1).
pub const AUTH_UNIX_LABEL: &str = "agent-memory-auth-unix/1";
/// The label of an enrollment proof (`enroll poll`): a different label, so neither kind of proof
/// can stand in for the other.
pub const ENROLL_LABEL: &str = "agent-memory-enroll/1";
/// The TLS exporter label of the channel binding (TLS 1.3, 32 bytes).
pub const EXPORTER_LABEL: &[u8] = b"EXPORTER-agent-memory-auth";
/// Length of the binding (exporter value or Unix-socket challenge).
pub const BINDING_LEN: usize = 32;
/// A proof is valid when its time is within this many milliseconds of the server's clock.
pub const WINDOW_MS: i64 = 120_000;
/// The signature length: `r ‖ s`, two 32-byte big-endian integers.
pub const SIGNATURE_LEN: usize = 64;

fn field(out: &mut Vec<u8>, bytes: &[u8]) {
    // Every field is far below 64 KiB (ids, 32-byte bindings); a longer one is truncated to the
    // length it states, never to a different proof.
    let n = bytes.len().min(u16::MAX as usize);
    out.extend_from_slice(&(n as u16).to_be_bytes());
    out.extend_from_slice(&bytes[..n]);
}

/// The canonical bytes of an authentication proof: label, `server_id`, binding, `agent_id` (empty
/// for an admin key), `credential_id`, then `at_ms` as u64 big-endian.
pub fn auth_bytes(server_id: &str, binding: &[u8], agent_id: &str, credential_id: &str, at_ms: u64) -> Vec<u8> {
    auth_bytes_for(false, server_id, binding, agent_id, credential_id, at_ms)
}

/// The same bytes for a proof over the Unix socket's challenge (`unix`) or the TLS exporter: the
/// label differs, nothing else.
pub fn auth_bytes_for(unix: bool, server_id: &str, binding: &[u8], agent_id: &str, credential_id: &str, at_ms: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(160);
    field(&mut out, if unix { AUTH_UNIX_LABEL } else { AUTH_LABEL }.as_bytes());
    field(&mut out, server_id.as_bytes());
    field(&mut out, binding);
    field(&mut out, agent_id.as_bytes());
    field(&mut out, credential_id.as_bytes());
    out.extend_from_slice(&at_ms.to_be_bytes());
    out
}

/// The canonical bytes of an enrollment proof: label, `enrollment_id`, nonce.
pub fn enroll_bytes(enrollment_id: &str, nonce: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(96);
    field(&mut out, ENROLL_LABEL.as_bytes());
    field(&mut out, enrollment_id.as_bytes());
    field(&mut out, nonce);
    out
}

/// The DER prefix of an ECDSA P-256 `SubjectPublicKeyInfo`; the 65-byte uncompressed point
/// follows.
const SPKI_P256_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01,
    0x07, 0x03, 0x42, 0x00,
];

/// The `SubjectPublicKeyInfo` DER of an uncompressed P-256 point (65 bytes, leading `0x04`).
pub fn spki_from_point(point: &[u8]) -> Option<Vec<u8>> {
    if point.len() != 65 || point[0] != 0x04 {
        return None;
    }
    let mut out = SPKI_P256_PREFIX.to_vec();
    out.extend_from_slice(point);
    Some(out)
}

/// The uncompressed P-256 point of a `SubjectPublicKeyInfo` DER; `None` for anything else.
pub fn point_from_spki(der: &[u8]) -> Option<[u8; 65]> {
    if der.len() != SPKI_P256_PREFIX.len() + 65 || der[..SPKI_P256_PREFIX.len()] != SPKI_P256_PREFIX {
        return None;
    }
    let mut point = [0u8; 65];
    point.copy_from_slice(&der[SPKI_P256_PREFIX.len()..]);
    (point[0] == 0x04).then_some(point)
}

/// One DER element: `(tag, content, rest)`.
fn der_element(buf: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = buf.split_first()?;
    let (&first, rest) = rest.split_first()?;
    let (len, rest) = if first < 0x80 {
        (usize::from(first), rest)
    } else {
        let n = usize::from(first & 0x7f);
        if n == 0 || n > 3 || rest.len() < n {
            return None;
        }
        let len = rest[..n].iter().fold(0usize, |acc, b| (acc << 8) | usize::from(*b));
        (len, &rest[n..])
    };
    (rest.len() >= len).then(|| (tag, &rest[..len], &rest[len..]))
}

/// The `SubjectPublicKeyInfo` element (header included) of an X.509 certificate, for the TLS pin:
/// the SHA-256 of these bytes is `server.tls_pins` (access §3.1). A small walker over the
/// `TBSCertificate`, so the light CLI needs no certificate parser.
pub fn spki_of_certificate(cert: &[u8]) -> Option<&[u8]> {
    let (tag, cert_body, _) = der_element(cert)?;
    if tag != 0x30 {
        return None;
    }
    let (tag, tbs, _) = der_element(cert_body)?;
    if tag != 0x30 {
        return None;
    }
    let mut rest = tbs;
    // version [0] EXPLICIT is optional (v1 certificates omit it); then serial, signature
    // algorithm, issuer, validity and subject, and then the SubjectPublicKeyInfo.
    let (tag, _, after) = der_element(rest)?;
    if tag == 0xa0 {
        rest = after;
    }
    for _ in 0..5 {
        let (_, _, after) = der_element(rest)?;
        rest = after;
    }
    let (tag, _, after) = der_element(rest)?;
    if tag != 0x30 {
        return None;
    }
    Some(&rest[..rest.len() - after.len()])
}

/// Lower-case hex.
pub fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(char::from(b"0123456789abcdef"[usize::from(b >> 4)]));
        s.push(char::from(b"0123456789abcdef"[usize::from(b & 15)]));
    }
    s
}

/// `sha256:<hex>` of a pin digest, the form of `server.tls_pins` (access §3.1).
pub fn pin_string(digest: &[u8; 32]) -> String {
    format!("sha256:{}", hex(digest))
}

/// Parses `sha256:<64 hex>` (or bare hex, colons allowed) into a digest.
pub fn parse_pin(s: &str) -> Option<[u8; 32]> {
    let hex = s.strip_prefix("sha256:").unwrap_or(s);
    let digits: Vec<u8> = hex.bytes().filter(|b| *b != b':').collect();
    if digits.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, pair) in digits.chunks(2).enumerate() {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out[i] = (hi * 16 + lo) as u8;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worked_example_is_159_bytes() {
        // Protocol §7.3 with the example ids: 19-byte label, 30-byte ids, 32-byte binding.
        let server = format!("srv_{}", "0".repeat(26));
        let agent = format!("agt_{}", "1".repeat(26));
        let cred = format!("dev_{}", "2".repeat(26));
        let bytes = auth_bytes(&server, &[7; 32], &agent, &cred, 1_700_000_000_000);
        assert_eq!(bytes.len(), 2 + 19 + 2 + 30 + 2 + 32 + 2 + 30 + 2 + 30 + 8);
        assert_eq!(bytes.len(), 159);
        assert_eq!(&bytes[..2], &[0, 19]);
        assert_eq!(&bytes[2..21], AUTH_LABEL.as_bytes());
        assert_eq!(&bytes[bytes.len() - 8..], &1_700_000_000_000u64.to_be_bytes());
    }

    #[test]
    fn shifting_a_field_boundary_changes_the_bytes() {
        let a = auth_bytes("srv_ab", &[1; 32], "agt_c", "dev_d", 5);
        let b = auth_bytes("srv_a", &[1; 32], "bagt_c", "dev_d", 5);
        assert_ne!(a, b, "the same concatenation, different fields");
        assert_ne!(enroll_bytes("enr_1", &[2; 32]), auth_bytes("enr_1", &[2; 32], "", "", 0));
        assert_eq!(&enroll_bytes("e", &[0; 32])[2..23], ENROLL_LABEL.as_bytes());
    }

    #[test]
    fn spki_round_trip_and_rejects() {
        let mut p = [0u8; 65];
        p[0] = 4;
        p[1] = 9;
        let der = spki_from_point(&p).unwrap();
        assert_eq!(der.len(), 91);
        assert_eq!(point_from_spki(&der), Some(p));
        assert!(spki_from_point(&p[..64]).is_none());
        let mut bad = der.clone();
        bad[5] ^= 1;
        assert!(point_from_spki(&bad).is_none());
        assert!(point_from_spki(&der[..90]).is_none());
        let d = [0xabu8; 32];
        assert_eq!(parse_pin(&pin_string(&d)), Some(d));
        assert!(parse_pin("sha256:00").is_none());
    }
}
