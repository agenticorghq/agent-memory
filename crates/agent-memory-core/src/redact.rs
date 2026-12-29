//! The redaction choke-point (ingestion §2): every string that is persisted, logged, returned in
//! an error or sent to a worker passes here. Hand-written scanners (no regex in our code):
//!
//! - known token prefixes (provider API keys, source-host tokens, chat-platform bot tokens, cloud
//!   access key ids with their fixed-length tails, our own `amt_` access tokens);
//! - PEM blocks from `-----BEGIN ... KEY-----` to the matching `END` line, across lines;
//! - URL userinfo and secret query parameters;
//! - values of sensitive keys in `key: value`, `"key": "value"`, `key='value'`, `KEY=value`, and
//!   `Authorization` / `Proxy-Authorization` header values;
//! - three-segment base64url strings starting `eyJ` (JWT shape);
//! - contact details: email addresses and phone numbers.
//!
//! Replacements are `[REDACTED]`, line by line, counted, irreversible; a text more than half
//! redacted is flagged `mostly_redacted`.

/// The replacement marker.
pub const MARK: &str = "[REDACTED]";

/// Human- and machine-readable notice attached to a save response when redaction replaced values.
pub fn notice(redactions: u32) -> String {
    let noun = if redactions == 1 { "value" } else { "values" };
    format!("redacted: {redactions} {noun} replaced with {MARK}")
}

/// The replacement marker for elided inline base64 `data:` URI payloads.
pub const ELIDED: &str = "[elided]";

/// Replaces inline RFC 2397 `data:<mediatype>;base64,<payload>` runs with
/// `data:<mediatype>;base64,[elided]` before redaction, chunking, and embedding.
///
/// Plain text containing `;base64,` that is not a real `data:` URI (such as MIME headers or
/// `metadata:...;base64,...`) is left untouched.
pub fn elide_base64_data_uris(text: &str) -> std::borrow::Cow<'_, str> {
    let b = text.as_bytes();
    if b.len() < 14 || !contains_base64_marker(b) {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out: Option<String> = None;
    let mut last = 0usize;
    let mut i = 0usize;
    while i + 5 <= b.len() {
        if b[i..i + 5].eq_ignore_ascii_case(b"data:") && (i == 0 || !is_scheme_prefix_char(b[i - 1])) {
            if let Some((payload_start, payload_end)) = parse_base64_data_uri(b, i + 5) {
                let buf = out.get_or_insert_with(|| String::with_capacity(text.len().min(4096)));
                buf.push_str(&text[last..payload_start]);
                buf.push_str(ELIDED);
                last = payload_end;
                i = payload_end;
                continue;
            }
        }
        i += 1;
    }
    match out {
        Some(mut buf) => {
            buf.push_str(&text[last..]);
            std::borrow::Cow::Owned(buf)
        }
        None => std::borrow::Cow::Borrowed(text),
    }
}

fn contains_base64_marker(b: &[u8]) -> bool {
    b.windows(8).any(|w| w.eq_ignore_ascii_case(b";base64,"))
}

fn is_scheme_prefix_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b'+')
}

fn is_media_token_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'-' | b'+' | b'.' | b'_')
}

fn is_base64_payload_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'=' | b'-' | b'_')
}

fn valid_mediatype(meta: &[u8]) -> bool {
    if meta.is_empty() {
        return true;
    }
    let mut parts = meta.split(|&c| c == b';');
    let Some(mime) = parts.next() else {
        return false;
    };
    if !mime.is_empty() {
        let Some(slash) = mime.iter().position(|&c| c == b'/') else {
            return false;
        };
        let (ty, sub) = (&mime[..slash], &mime[slash + 1..]);
        if ty.is_empty() || sub.is_empty() || !ty.iter().all(|&c| is_media_token_char(c)) || !sub.iter().all(|&c| is_media_token_char(c)) {
            return false;
        }
    }
    for param in parts {
        let Some(eq) = param.iter().position(|&c| c == b'=') else {
            return false;
        };
        let (k, v) = (&param[..eq], &param[eq + 1..]);
        if k.is_empty() || v.is_empty() {
            return false;
        }
        if !k.iter().all(|&c| is_media_token_char(c)) || !v.iter().all(|&c| is_media_token_char(c)) {
            return false;
        }
    }
    true
}

/// Parses `<mediatype>;base64,<payload>` starting right after `data:`.
/// Returns `(payload_start, payload_end)` when a non-empty base64 payload is present.
fn parse_base64_data_uri(b: &[u8], start: usize) -> Option<(usize, usize)> {
    // Bound metadata scan so malformed input cannot scan unboundedly.
    let limit = (start + 256).min(b.len());
    let mut j = start;
    let mut semi_base64 = None;
    while j + 8 <= limit {
        if b[j..j + 8].eq_ignore_ascii_case(b";base64,") {
            semi_base64 = Some(j);
            break;
        }
        let c = b[j];
        if c.is_ascii_whitespace() || matches!(c, b',' | b'"' | b'\'' | b'<' | b'>' | b'(' | b')' | b'[' | b']' | b'{' | b'}') {
            return None;
        }
        j += 1;
    }
    let semi = semi_base64?;
    if !valid_mediatype(&b[start..semi]) {
        return None;
    }
    let payload_start = semi + 8;
    let mut payload_end = payload_start;
    while payload_end < b.len() && is_base64_payload_char(b[payload_end]) {
        payload_end += 1;
    }
    (payload_end > payload_start).then_some((payload_start, payload_end))
}

/// The outcome of redacting one text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redacted {
    pub text: String,
    pub redactions: u32,
    pub mostly_redacted: bool,
}

/// Redacts `text`.
pub fn redact(text: &str) -> Redacted {
    let (text, pem, pem_bytes) = redact_pem(text);
    let mut out = String::with_capacity(text.len());
    let mut count = pem;
    let mut removed = pem_bytes;
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let ranges = merge(line_ranges(line));
        let mut at = 0;
        for (s, e) in &ranges {
            out.push_str(&line[at..*s]);
            out.push_str(MARK);
            removed += e - s;
            at = *e;
        }
        out.push_str(&line[at..]);
        count += ranges.len() as u32;
    }
    let mostly_redacted = !text.is_empty() && removed * 2 > text.len();
    Redacted {
        text: out,
        redactions: count,
        mostly_redacted,
    }
}

fn redact_pem(text: &str) -> (String, u32, usize) {
    let mut out = String::with_capacity(text.len());
    let mut count = 0;
    let mut removed = 0;
    let mut rest = text;
    while let Some(start) = rest.find("-----BEGIN ") {
        let after = &rest[start + 11..];
        let Some(label_end) = after.find("-----") else { break };
        let label = &after[..label_end];
        if !label.contains("KEY") || label.contains('\n') {
            out.push_str(&rest[..start + 11]);
            rest = &rest[start + 11..];
            continue;
        }
        let end_marker = format!("-----END {label}-----");
        let block_end = after[label_end..]
            .find(&end_marker)
            .map(|i| start + 11 + label_end + i + end_marker.len())
            .unwrap_or(rest.len());
        out.push_str(&rest[..start]);
        out.push_str(MARK);
        removed += block_end - start;
        count += 1;
        rest = &rest[block_end..];
    }
    out.push_str(rest);
    (out, count, removed)
}

fn merge(mut r: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    r.retain(|(s, e)| e > s);
    r.sort();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (s, e) in r {
        match out.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => out.push((s, e)),
        }
    }
    out
}

fn line_ranges(line: &str) -> Vec<(usize, usize)> {
    let mut r = Vec::new();
    urls(line, &mut r);
    key_values(line, &mut r);
    words(line, &mut r);
    emails(line, &mut r);
    phones(line, &mut r);
    r
}

const SECRET_PARAMS: &[&str] = &["token", "access_token", "sig", "signature", "key", "api_key", "password", "secret"];

fn urls(line: &str, r: &mut Vec<(usize, usize)>) {
    let b = line.as_bytes();
    let mut from = 0;
    while let Some(i) = line[from..].find("://").map(|i| i + from) {
        let auth_start = i + 3;
        let end = line[auth_start..]
            .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '>')
            .map(|e| e + auth_start)
            .unwrap_or(line.len());
        let auth_end = line[auth_start..end].find(['/', '?', '#']).map(|e| e + auth_start).unwrap_or(end);
        if let Some(at) = line[auth_start..auth_end].rfind('@') {
            r.push((auth_start, auth_start + at));
        }
        if let Some(q) = line[auth_end..end].find('?').map(|q| q + auth_end) {
            let mut p = q + 1;
            while p < end {
                let pe = line[p..end].find(['&', '#']).map(|x| x + p).unwrap_or(end);
                if let Some(eq) = line[p..pe].find('=') {
                    let name = line[p..p + eq].to_ascii_lowercase();
                    if SECRET_PARAMS.contains(&name.as_str()) {
                        let vs = p + eq + 1;
                        if pe > vs && !is_harmless_value(&name, &line[vs..pe], false) {
                            r.push((vs, pe));
                        }
                    }
                }
                if pe < end && b[pe] == b'#' {
                    break;
                }
                p = pe + 1;
            }
        }
        from = end.max(auth_start);
    }
}

fn normalize_key(key: &str) -> String {
    key.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn sensitive_key(key: &str) -> bool {
    let k = normalize_key(key);
    const EXACT: &[&str] = &[
        "password",
        "passwd",
        "pwd",
        "passphrase",
        "secret",
        "token",
        "apikey",
        "accesskey",
        "secretkey",
        "privatekey",
        "clientsecret",
        "credentials",
        "credential",
        "auth",
        "authorization",
        "proxyauthorization",
        "cookie",
        "setcookie",
        "sessionid",
        "pin",
        "pincode",
        "passcode",
        "authcode",
        "secretcode",
        "accesscode",
        "securitycode",
        "verificationcode",
        "mfacode",
        "otpcode",
    ];
    const SUFFIX: &[&str] = &[
        "token",
        "secret",
        "apikey",
        "password",
        "passwd",
        "passphrase",
        "privatekey",
        "signature",
        "pincode",
        "passcode",
        "authcode",
        "secretcode",
        "accesscode",
        "securitycode",
        "verificationcode",
        "mfacode",
        "otpcode",
    ];
    !k.is_empty() && (EXACT.contains(&k.as_str()) || SUFFIX.iter().any(|s| k.ends_with(s)))
}

/// Keys that directly hold a human-chosen password, PIN, code, or secret value. Even a plain word
/// or short number on these keys (e.g. `password: default`, `pin: 1234`, `secret: 42`) stays
/// redacted; only an unquoted nullish literal or `[REDACTED]` is left unchanged.
fn strict_secret_key(key: &str) -> bool {
    let k = normalize_key(key);
    const EXACT: &[&str] = &[
        "password",
        "passwd",
        "pwd",
        "passphrase",
        "secret",
        "secretkey",
        "privatekey",
        "clientsecret",
        "pin",
        "pincode",
        "passcode",
        "authcode",
        "secretcode",
        "accesscode",
        "securitycode",
        "verificationcode",
        "mfacode",
        "otpcode",
    ];
    const SUFFIX: &[&str] = &[
        "password",
        "passwd",
        "passphrase",
        "secret",
        "privatekey",
        "pincode",
        "passcode",
        "authcode",
        "secretcode",
        "accesscode",
        "securitycode",
        "verificationcode",
        "mfacode",
        "otpcode",
    ];
    !k.is_empty() && (EXACT.contains(&k.as_str()) || SUFFIX.iter().any(|s| k.ends_with(s)))
}

fn is_key_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.')
}

/// `key: value`, `"key": "value"`, `key='value'`, `KEY=value`; header values to the line's end.
fn key_values(line: &str, r: &mut Vec<(usize, usize)>) {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if !is_key_char(b[i]) || (i > 0 && is_key_char(b[i - 1])) {
            i += 1;
            continue;
        }
        let ks = i;
        while i < b.len() && is_key_char(b[i]) {
            i += 1;
        }
        let key = &line[ks..i];
        let mut j = i;
        if j < b.len() && (b[j] == b'"' || b[j] == b'\'') {
            j += 1;
        }
        while j < b.len() && b[j] == b' ' {
            j += 1;
        }
        if j >= b.len() || (b[j] != b':' && b[j] != b'=') || !sensitive_key(key) {
            continue;
        }
        j += 1;
        while j < b.len() && b[j] == b' ' {
            j += 1;
        }
        let header = matches!(key.to_ascii_lowercase().as_str(), "authorization" | "proxy-authorization");
        let quoted = j < b.len() && (b[j] == b'"' || b[j] == b'\'');
        if !quoted && !header && line[j..].starts_with(MARK) {
            i = j + MARK.len();
            continue;
        }
        let (vs, ve) = if quoted {
            let q = b[j];
            let end = line[j + 1..].find(q as char).map(|e| e + j + 1).unwrap_or(b.len());
            (j + 1, end)
        } else if header {
            (j, b.len())
        } else {
            let end = line[j..]
                .find(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '&' | '"' | '\'' | '}' | ')' | ']' | '`'))
                .map(|e| e + j)
                .unwrap_or(b.len());
            (j, end)
        };
        if ve > vs && (header || !is_harmless_value(key, &line[vs..ve], quoted)) {
            r.push((vs, ve));
        }
        i = ve.max(i);
    }
}

/// Values that cannot be a secret when attached to a sensitive-looking key (e.g. `refreshToken:true`
/// or `apiKey: null`). Strict by default: anything outside this closed set is redacted.
fn is_harmless_value(key: &str, raw: &str, quoted: bool) -> bool {
    if raw.is_empty() {
        return true;
    }
    let v = if quoted { raw } else { raw.strip_suffix('.').unwrap_or(raw) };
    if v.is_empty() {
        return false;
    }
    if v.eq_ignore_ascii_case(MARK) {
        return true;
    }
    if strict_secret_key(key) {
        return !quoted && matches!(v.to_ascii_lowercase().as_str(), "null" | "nil" | "undefined");
    }
    if is_small_number(v) {
        return true;
    }
    const SAFE_WORDS: &[&str] = &[
        "true",
        "false",
        "null",
        "none",
        "nil",
        "undefined",
        "yes",
        "no",
        "on",
        "off",
        "empty",
        "unset",
        "enabled",
        "disabled",
        "active",
        "inactive",
        "required",
        "optional",
        "auto",
        "manual",
        "default",
        "expired",
        "revoked",
        "rotated",
        "present",
        "missing",
        "ok",
        "unknown",
        "string",
        "bool",
        "boolean",
        "number",
        "int",
        "integer",
        "object",
        "array",
    ];
    SAFE_WORDS.iter().any(|w| v.eq_ignore_ascii_case(w))
}

/// Small numbers that appear as config values (counts, flags, timeouts, TTLs, ports) without
/// matching 6+ digit OTPs, long numeric tokens, or zero-padded PINs.
fn is_small_number(v: &str) -> bool {
    let s = v.strip_prefix('-').unwrap_or(v);
    if s.is_empty() {
        return false;
    }
    if let Some((int_part, frac_part)) = s.split_once('.') {
        if int_part.is_empty()
            || frac_part.is_empty()
            || int_part.len() > 4
            || frac_part.len() > 3
            || !int_part.bytes().all(|b| b.is_ascii_digit())
            || !frac_part.bytes().all(|b| b.is_ascii_digit())
        {
            return false;
        }
        int_part == "0" || !int_part.starts_with('0')
    } else {
        if s.len() > 5 || !s.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        s == "0" || !s.starts_with('0')
    }
}

fn tail_ok(rest: &str, min: usize, pred: fn(char) -> bool) -> bool {
    rest.chars().count() >= min && rest.chars().all(pred)
}

fn alnum(c: char) -> bool {
    c.is_ascii_alphanumeric()
}
fn token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}
fn upper_alnum(c: char) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit()
}

/// A token prefix, the minimum length of its tail and the tail's alphabet.
type Prefix = (&'static str, usize, fn(char) -> bool);

fn is_secret_word(w: &str) -> bool {
    const PREFIXES: &[Prefix] = &[
        ("sk-ant-", 20, token_char),
        ("sk-proj-", 20, token_char),
        ("sk-", 20, token_char),
        ("github_pat_", 20, token_char),
        ("ghp_", 30, alnum),
        ("gho_", 30, alnum),
        ("ghu_", 30, alnum),
        ("ghs_", 30, alnum),
        ("ghr_", 30, alnum),
        ("glpat-", 20, token_char),
        ("xoxb-", 10, token_char),
        ("xoxp-", 10, token_char),
        ("xoxa-", 10, token_char),
        ("xoxr-", 10, token_char),
        ("xoxs-", 10, token_char),
        ("xapp-", 10, token_char),
        ("hf_", 30, alnum),
        ("npm_", 30, alnum),
        ("pypi-", 40, token_char),
        ("sk_live_", 16, alnum),
        ("sk_test_", 16, alnum),
        ("rk_live_", 16, alnum),
        ("AIza", 30, token_char),
        ("amt_", 16, token_char),
    ];
    for (p, min, pred) in PREFIXES {
        if let Some(rest) = w.strip_prefix(p) {
            if tail_ok(rest, *min, *pred) {
                return true;
            }
        }
    }
    // Cloud access key ids: a four-letter prefix and a 16-character upper-case tail.
    for p in ["AKIA", "ASIA", "AGPA", "AIDA", "AROA", "ANPA"] {
        if let Some(rest) = w.strip_prefix(p) {
            if rest.len() == 16 && rest.chars().all(upper_alnum) {
                return true;
            }
        }
    }
    // JWT shape: three base64url segments, the first starting `eyJ`.
    if w.starts_with("eyJ") {
        let parts: Vec<&str> = w.split('.').collect();
        if parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| token_char(c) || c == '=')) && w.len() >= 20 {
            return true;
        }
    }
    false
}

fn words(line: &str, r: &mut Vec<(usize, usize)>) {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if !(c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b'=')) {
            i += 1;
            continue;
        }
        let s = i;
        while i < b.len() && (b[i].is_ascii_alphanumeric() || matches!(b[i], b'_' | b'-' | b'.' | b'=')) {
            i += 1;
        }
        let mut e = i;
        while e > s && matches!(b[e - 1], b'.' | b'-' | b'=') && !line[s..e].starts_with("eyJ") {
            e -= 1;
        }
        if is_secret_word(&line[s..e]) {
            r.push((s, e));
        }
    }
}

fn emails(line: &str, r: &mut Vec<(usize, usize)>) {
    let b = line.as_bytes();
    for (at, _) in line.match_indices('@') {
        let mut s = at;
        while s > 0 && (b[s - 1].is_ascii_alphanumeric() || matches!(b[s - 1], b'.' | b'_' | b'%' | b'+' | b'-')) {
            s -= 1;
        }
        let mut e = at + 1;
        while e < b.len() && (b[e].is_ascii_alphanumeric() || matches!(b[e], b'.' | b'-')) {
            e += 1;
        }
        while e > at + 1 && matches!(b[e - 1], b'.' | b'-') {
            e -= 1;
        }
        // `user:pass@host` in a URL is userinfo, handled by `urls`.
        if s > 0 && matches!(b[s - 1], b':' | b'/') {
            continue;
        }
        let domain = &line[at + 1..e];
        let tld = domain.rsplit('.').next().unwrap_or("");
        if s < at && domain.contains('.') && tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()) {
            r.push((s, e));
        }
    }
}

// Decided in round 13 (was a SPEC note of E0): ingestion §2 asks for phone numbers without a format; E0 redacts `+` followed by 8-15
// digits (spaces, dots, dashes and parentheses allowed between them) and the North American
// shapes `ddd-ddd-dddd`, `ddd.ddd.dddd`, `(ddd) ddd-dddd`, so dates, versions and counts survive.
fn phones(line: &str, r: &mut Vec<(usize, usize)>) {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let start_ok = (b[i] == b'+' || b[i] == b'(' || b[i].is_ascii_digit()) && (i == 0 || !b[i - 1].is_ascii_alphanumeric());
        if !start_ok {
            i += 1;
            continue;
        }
        let s = i;
        let mut j = i + usize::from(b[i] == b'+');
        let mut digits = 0;
        let mut groups: Vec<usize> = vec![0];
        let mut seps = Vec::new();
        while j < b.len() && (b[j].is_ascii_digit() || matches!(b[j], b' ' | b'-' | b'.' | b'(' | b')')) {
            if b[j].is_ascii_digit() {
                digits += 1;
                *groups.last_mut().unwrap_or(&mut 0) += 1;
            } else {
                if groups.last() != Some(&0) {
                    groups.push(0);
                }
                seps.push(b[j]);
            }
            j += 1;
        }
        let mut e = j;
        while e > s && !b[e - 1].is_ascii_digit() {
            e -= 1;
        }
        groups.retain(|g| *g > 0);
        let plus = b[s] == b'+' && (8..=15).contains(&digits);
        let nanp = groups == [3, 3, 4]
            && !line[s..e].contains("  ")
            && (seps.iter().all(|c| *c == b'-') || seps.iter().all(|c| *c == b'.') || b[s] == b'(');
        if (plus || nanp) && (e >= b.len() || !b[e].is_ascii_alphanumeric()) {
            r.push((s, e));
        }
        i = j.max(i + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn red(s: &str) -> String {
        redact(s).text
    }

    #[test]
    fn adversarial_vectors() {
        let cases = [
            ("key ghp_abcdefghijklmnopqrstuvwxyz0123456789 here", "key [REDACTED] here"),
            ("use sk-ant-api03-abcdefghijklmnopqrstuvwx.", "use [REDACTED]."),
            ("AKIAIOSFODNN7EXAMPLE is the id", "[REDACTED] is the id"),
            ("bot xoxb-1234567890-abcdefghij", "bot [REDACTED]"),
            ("password: hunter2", "password: [REDACTED]"),
            ("\"api_key\": \"abc123\"", "\"api_key\": \"[REDACTED]\""),
            ("DB_PASSWORD=s3cr3t ok", "DB_PASSWORD=[REDACTED] ok"),
            ("client_secret='xyz'", "client_secret='[REDACTED]'"),
            ("Authorization: Bearer abc.def", "Authorization: [REDACTED]"),
            (
                "https://user:pw@example.com/x?token=abc&b=1",
                "https://[REDACTED]@example.com/x?token=[REDACTED]&b=1",
            ),
            ("jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig_part-1 end", "jwt [REDACTED] end"),
            ("mail ana.ruiz@example.com now", "mail [REDACTED] now"),
            ("call +351 912 345 678 today", "call [REDACTED] today"),
            ("call 555-123-4567", "call [REDACTED]"),
        ];
        for (input, want) in cases {
            assert_eq!(red(input), want, "{input}");
        }
    }

    #[test]
    fn pem_blocks_across_lines() {
        let t = "before\n-----BEGIN RSA PRIVATE KEY-----\nMIIabc\ndef\n-----END RSA PRIVATE KEY-----\nafter";
        let r = redact(t);
        assert_eq!(r.text, "before\n[REDACTED]\nafter");
        assert_eq!(r.redactions, 1);
        assert!(r.mostly_redacted);
    }

    #[test]
    fn ordinary_text_survives() {
        for t in [
            "Billing_Service runs release 2.3 in production.",
            "Postmortem of the invoice batch outage on 2026-03-03.",
            "Use svelte@5 runes; batches of at most 10,000 rows.",
            "Retry Payment_Provider calls three times with exponential backoff.",
            "The token rotation happens weekly.",
            "Run_0302 failed at 06:00 UTC; see Rust_Decimal 0.9.",
        ] {
            assert_eq!(red(t), t);
        }
    }

    #[test]
    fn harmless_config_values_on_sensitive_keys_stay() {
        for t in [
            "refreshToken:true",
            "Use `refreshToken:true` so sessions renew.",
            "Set refreshToken:true.",
            "{\"refreshToken\": true, \"apiKey\": false, \"secret\": null}",
            "{\"refreshToken\": \"true\", \"auth\": \"enabled\"}",
            "token: enabled, auth: required, session_id: none",
            "refreshToken=false; access_token=null; auth=auto",
            "refreshToken: 3600, token: 0, auth: 1, timeout_token: 86400",
            "token: -1, retry_token: 0.5",
            "type Config = { refreshToken: boolean, apiKey: string };",
            "https://example.com/auth?token=true&b=1",
            "status_code: 200, exit_code: 0, code: 404",
            "already password: [REDACTED] stays",
        ] {
            let r = redact(t);
            assert_eq!(r.text, t, "should keep harmless value: {t}");
            assert_eq!(r.redactions, 0, "should report zero redactions: {t}");
        }
    }

    #[test]
    fn strict_on_ambiguous_or_real_secrets_on_sensitive_keys() {
        let cases = [
            (
                "refreshToken: eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig_part-1",
                "refreshToken: [REDACTED]",
            ),
            ("refreshToken: ghp_abcdefghijklmnopqrstuvwxyz0123456789", "refreshToken: [REDACTED]"),
            ("refreshToken: secret_val_123", "refreshToken: [REDACTED]"),
            ("`api_key:s3cr3t`", "`api_key:[REDACTED]`"),
            ("password: true!", "password: [REDACTED]"),
            ("password: \"true.\"", "password: \"[REDACTED]\""),
            ("password: sunshine", "password: [REDACTED]"),
            ("password: true", "password: [REDACTED]"),
            ("password: default", "password: [REDACTED]"),
            ("password: 1234", "password: [REDACTED]"),
            ("password: \"null\"", "password: \"[REDACTED]\""),
            ("secret: 42", "secret: [REDACTED]"),
            ("secret: active", "secret: [REDACTED]"),
            ("pin: 1234", "pin: [REDACTED]"),
            ("passcode: 5678", "passcode: [REDACTED]"),
            ("auth_code: 9012", "auth_code: [REDACTED]"),
            (
                "https://example.com/login?password=1234&secret=true",
                "https://example.com/login?password=[REDACTED]&secret=[REDACTED]",
            ),
            ("token: 482910", "token: [REDACTED]"),
            ("password: 0123", "password: [REDACTED]"),
            ("token: 1234567890", "token: [REDACTED]"),
            ("Authorization: Bearer true", "Authorization: [REDACTED]"),
            ("Proxy-Authorization: Basic dXNlcjpwYXNz", "Proxy-Authorization: [REDACTED]"),
        ];
        for (input, want) in cases {
            let r = redact(input);
            assert_eq!(r.text, want, "{input}");
            assert!(r.redactions >= 1, "expected redaction for {input}");
        }
    }

    #[test]
    fn elides_inline_base64_data_uris_and_leaves_non_uri_mentions_intact() {
        let cases = [
            (
                "screenshot: data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg== done",
                "screenshot: data:image/png;base64,[elided] done",
            ),
            (
                "![img](data:image/jpeg;base64,/9j/4AAQSkZJRgABAQ==) and <img src=\"data:image/svg+xml;charset=utf-8;base64,PHN2Zz4=\">",
                "![img](data:image/jpeg;base64,[elided]) and <img src=\"data:image/svg+xml;charset=utf-8;base64,[elided]\">",
            ),
            (
                "empty mediatype: data:;base64,SGVsbG8gd29ybGQ=",
                "empty mediatype: data:;base64,[elided]",
            ),
            (
                "parameter-only mediatype: data:;charset=utf-8;base64,SGVsbG8gd29ybGQ=",
                "parameter-only mediatype: data:;charset=utf-8;base64,[elided]",
            ),
            (
                "uppercase scheme: DATA:application/octet-stream;BASE64,YWJjMTIz",
                "uppercase scheme: DATA:application/octet-stream;BASE64,[elided]",
            ),
            // Already elided: idempotent.
            (
                "already: data:image/png;base64,[elided] ok",
                "already: data:image/png;base64,[elided] ok",
            ),
            // Non-URI mentions of ;base64, must NOT be altered.
            (
                "metadata:image/png;base64,iVBORw0KGgoAAAANSUhEUg==",
                "metadata:image/png;base64,iVBORw0KGgoAAAANSUhEUg==",
            ),
            (
                "my_data:image/png;base64,SGVsbG8= and x-data:text/plain;base64,SGVsbG8=",
                "my_data:image/png;base64,SGVsbG8= and x-data:text/plain;base64,SGVsbG8=",
            ),
            (
                "Content-Type: image/png;base64,SGVsbG8=\nMIME header ;base64, note",
                "Content-Type: image/png;base64,SGVsbG8=\nMIME header ;base64, note",
            ),
            (
                "plain data URI without base64: data:text/plain,hello world",
                "plain data URI without base64: data:text/plain,hello world",
            ),
        ];
        for (input, want) in cases {
            assert_eq!(elide_base64_data_uris(input).as_ref(), want, "{input}");
        }

        // Running elision before redaction avoids false-positive secret redaction on base64 blobs.
        let blob = "blob: data:application/json;base64,eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig_part-1 end";
        let elided = elide_base64_data_uris(blob);
        assert_eq!(
            elided.as_ref(),
            "blob: data:application/json;base64,[elided].eyJzdWIiOiIxIn0.sig_part-1 end"
        );
        // And a pure base64 blob (no dots) elides cleanly with zero redactions.
        let clean_blob = "img: data:image/png;base64,sk-ant-api03-abcdefghijklmnopqrstuvwx==";
        let clean_elided = elide_base64_data_uris(clean_blob);
        assert_eq!(clean_elided.as_ref(), "img: data:image/png;base64,[elided]");
        let redacted = redact(&clean_elided);
        assert_eq!(redacted.redactions, 0);
        assert_eq!(redacted.text, "img: data:image/png;base64,[elided]");
    }
}
