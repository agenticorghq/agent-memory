//! Key and value classification for redaction: identifies sensitive keys, strict secret keys,
//! known token shapes, and harmless configuration values.

use super::MARK;

pub(super) const SECRET_PARAMS: &[&str] = &["token", "access_token", "sig", "signature", "key", "api_key", "password", "secret"];

fn normalize_key(key: &str) -> String {
    key.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Splits a key on `_`, `-`, `.`, and camelCase boundaries, lowercasing each segment.
fn key_tokens(key: &str) -> Vec<String> {
    let b = key.as_bytes();
    let mut out = Vec::new();
    let mut cur = String::new();
    for (i, &c) in b.iter().enumerate() {
        if !c.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if c.is_ascii_uppercase() && !cur.is_empty() {
            let prev = b[i - 1];
            let next_lower = i + 1 < b.len() && b[i + 1].is_ascii_lowercase();
            if prev.is_ascii_lowercase() || prev.is_ascii_digit() || (prev.is_ascii_uppercase() && next_lower) {
                out.push(std::mem::take(&mut cur));
            }
        }
        cur.push(c.to_ascii_lowercase() as char);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn has_strict_token_suffix(tokens: &[String]) -> bool {
    matches!(tokens.last().map(String::as_str), Some("pin" | "pwd" | "otp" | "totp"))
}

pub(super) fn sensitive_key(key: &str) -> bool {
    let k = normalize_key(key);
    if k.is_empty() {
        return false;
    }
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
        "otp",
        "totp",
    ];
    const SUFFIX: &[&str] = &[
        "token",
        "secret",
        "apikey",
        "accesskey",
        "secretkey",
        "password",
        "passwd",
        "passphrase",
        "privatekey",
        "credentials",
        "credential",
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
    if EXACT.contains(&k.as_str()) || SUFFIX.iter().any(|s| k.ends_with(s)) {
        return true;
    }
    let tokens = key_tokens(key);
    has_strict_token_suffix(&tokens)
}

/// Keys that directly hold a human-chosen password, PIN, code, OTP, or secret value. Even a plain
/// word or short number on these keys (e.g. `password: default`, `pin: 1234`, `otp_token: 48291`)
/// stays redacted; only an unquoted nullish literal or exact `[REDACTED]` is left unchanged.
pub(super) fn strict_secret_key(key: &str) -> bool {
    let k = normalize_key(key);
    if k.is_empty() {
        return false;
    }
    const EXACT: &[&str] = &[
        "password",
        "passwd",
        "pwd",
        "passphrase",
        "secret",
        "secretkey",
        "privatekey",
        "clientsecret",
        "credentials",
        "credential",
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
        "otp",
        "totp",
    ];
    const SUFFIX: &[&str] = &[
        "password",
        "passwd",
        "passphrase",
        "secret",
        "secretkey",
        "privatekey",
        "credentials",
        "credential",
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
    if EXACT.contains(&k.as_str()) || SUFFIX.iter().any(|s| k.ends_with(s)) {
        return true;
    }
    let tokens = key_tokens(key);
    if has_strict_token_suffix(&tokens) {
        return true;
    }
    // Compound secret/OTP/auth token keys (e.g. `otp_token`, `mfa_token`, `secret_token`,
    // `verification_token`, `reset_token`, `auth_token`, `password_token`).
    if tokens.last().map(String::as_str) == Some("token") {
        const STRICT_TOKEN_PREFIX: &[&str] = &[
            "secret",
            "otp",
            "totp",
            "mfa",
            "verification",
            "verify",
            "reset",
            "auth",
            "password",
            "passwd",
            "pwd",
            "passcode",
            "recovery",
        ];
        if tokens[..tokens.len() - 1].iter().any(|t| STRICT_TOKEN_PREFIX.contains(&t.as_str())) {
            return true;
        }
    }
    false
}

/// Non-strict credential keys where a bare number is never a harmless TTL/count.
fn credential_key(key: &str) -> bool {
    let k = normalize_key(key);
    const CRED: &[&str] = &["apikey", "accesskey", "sessionid", "cookie", "setcookie", "signature"];
    CRED.iter().any(|s| k == *s || k.ends_with(s))
}

/// URL query parameters have no null literal type: `password=null` transmits `"null"`. Only exact
/// `[REDACTED]` or strict boolean flags (`true`/`false`) on non-strict params stay unredacted.
pub(super) fn is_harmless_url_param(name: &str, raw: &str) -> bool {
    if raw.is_empty() || raw == MARK {
        return true;
    }
    if strict_secret_key(name) {
        return false;
    }
    raw.eq_ignore_ascii_case("true") || raw.eq_ignore_ascii_case("false")
}

/// Values that cannot be a secret when attached to a sensitive-looking key (e.g. `refreshToken:true`
/// or `apiKey: null`). Strict by default: anything outside this closed set is redacted.
pub(super) fn is_harmless_value(key: &str, raw: &str, quoted: bool) -> bool {
    if raw.is_empty() {
        return true;
    }
    let v = if quoted { raw } else { raw.strip_suffix('.').unwrap_or(raw) };
    if v.is_empty() {
        return false;
    }
    if v == MARK {
        return true;
    }
    if strict_secret_key(key) {
        return !quoted && matches!(v.to_ascii_lowercase().as_str(), "null" | "nil" | "undefined");
    }
    if !quoted && !credential_key(key) && is_small_number(v) {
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
        "required",
        "optional",
        "auto",
        "manual",
        "expired",
        "revoked",
        "rotated",
        "present",
        "missing",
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

pub(super) fn is_secret_word(w: &str) -> bool {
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
