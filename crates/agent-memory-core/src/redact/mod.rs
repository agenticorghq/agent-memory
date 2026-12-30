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

mod classify;

#[cfg(test)]
mod tests;

use classify::{is_harmless_url_param, is_harmless_value, is_secret_word, sensitive_key, SECRET_PARAMS};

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
                        if pe > vs && !is_harmless_url_param(&name, &line[vs..pe]) {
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

fn is_key_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.')
}

fn bracket_depth(prefix: &[u8]) -> usize {
    let mut depth = 0usize;
    for &c in prefix {
        if c == b'[' {
            depth += 1;
        } else if c == b']' {
            depth = depth.saturating_sub(1);
        }
    }
    depth
}

fn is_closing_wrapper_boundary(b: &[u8], next: usize) -> bool {
    next >= b.len()
        || b[next].is_ascii_whitespace()
        || matches!(b[next], b',' | b';' | b'.' | b')' | b']' | b'}' | b':' | b'&' | b'"' | b'\'')
}

fn is_unquoted_delim(b: &[u8], pos: usize, in_backticks: bool, in_brackets: bool) -> bool {
    let c = b[pos];
    if c.is_ascii_whitespace() || matches!(c, b',' | b';' | b'&' | b'"' | b'\'' | b'}' | b')') {
        return true;
    }
    if c == b'`' && in_backticks && is_closing_wrapper_boundary(b, pos + 1) {
        return true;
    }
    if c == b']' && in_brackets && is_closing_wrapper_boundary(b, pos + 1) {
        return true;
    }
    false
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
        let in_backticks = b[..ks].iter().filter(|&&c| c == b'`').count() % 2 == 1;
        let in_brackets = bracket_depth(&b[..ks]) > 0;
        if !quoted && !header && line[j..].starts_with(MARK) {
            let after = j + MARK.len();
            let at_boundary = after == b.len()
                || is_unquoted_delim(b, after, in_backticks, in_brackets)
                || (b[after] == b'.' && (after + 1 == b.len() || is_unquoted_delim(b, after + 1, in_backticks, in_brackets)));
            if at_boundary {
                i = after;
                continue;
            }
        }
        let (vs, ve) = if quoted {
            let q = b[j];
            let end = line[j + 1..].find(q as char).map(|e| e + j + 1).unwrap_or(b.len());
            (j + 1, end)
        } else if header {
            (j, b.len())
        } else {
            let mut end = j;
            while end < b.len() && !is_unquoted_delim(b, end, in_backticks, in_brackets) {
                end += 1;
            }
            (j, end)
        };
        if ve > vs && (header || !is_harmless_value(key, &line[vs..ve], quoted)) {
            r.push((vs, ve));
        }
        i = ve.max(i);
    }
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
