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
        "spin: 1234 and opinion: ok stay unredacted.",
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
        "[refreshToken:true]",
        "{\"refreshToken\": true, \"apiKey\": false, \"secret\": null}",
        "{\"refreshToken\": \"true\", \"auth\": \"enabled\"}",
        "token: enabled, auth: required, session_id: none",
        "refreshToken=false; access_token=null; auth=auto",
        "refreshToken: 3600, token: 0, auth: 1, timeout_token: 86400",
        "token: -1, retry_token: 0.5",
        "type Config = { refreshToken: boolean, apiKey: string };",
        "https://example.com/auth?token=true&b=1",
        "https://example.com/auth?token=[REDACTED]&b=1",
        "status_code: 200, exit_code: 0, code: 404",
        "already password: [REDACTED] stays",
        "already `password: [REDACTED]` stays",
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
        // MARK prefix bypass & lowercase [redacted]
        ("password: [REDACTED]hunter2", "password: [REDACTED]"),
        ("api_key: [REDACTED]_real", "api_key: [REDACTED]"),
        ("password: [redacted]", "password: [REDACTED]"),
        ("api_key: \"[redacted]\"", "api_key: \"[REDACTED]\""),
        // Mid-token `]` and `` ` `` must not split unquoted secrets
        ("password: p@ss]w0rd!", "password: [REDACTED]"),
        ("password: my`pass`word", "password: [REDACTED]"),
        ("password: p@ssw0rd]", "password: [REDACTED]"),
        // Strict secret keys (exact, suffix, separator/camelCase token suffix)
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
        ("card_pin: 1234", "card_pin: [REDACTED]"),
        ("door_pin: 5678", "door_pin: [REDACTED]"),
        ("vaultPin: 1234", "vaultPin: [REDACTED]"),
        ("db_pwd: 1234", "db_pwd: [REDACTED]"),
        ("root_pwd: hunter2", "root_pwd: [REDACTED]"),
        ("aws_secret_key: 1234", "aws_secret_key: [REDACTED]"),
        ("stripe_secret_key: default", "stripe_secret_key: [REDACTED]"),
        ("passcode: 5678", "passcode: [REDACTED]"),
        ("auth_code: 9012", "auth_code: [REDACTED]"),
        ("otp: 48291", "otp: [REDACTED]"),
        ("login_totp: 12345", "login_totp: [REDACTED]"),
        ("credentials: 1234", "credentials: [REDACTED]"),
        ("credentials: default", "credentials: [REDACTED]"),
        // Compound secret/OTP token keys
        ("otp_token: 48291", "otp_token: [REDACTED]"),
        ("mfa_token: 12345", "mfa_token: [REDACTED]"),
        ("verification_token: 54321", "verification_token: [REDACTED]"),
        ("reset_token: 90210", "reset_token: [REDACTED]"),
        ("secret_token: 1234", "secret_token: [REDACTED]"),
        ("secret_token: default", "secret_token: [REDACTED]"),
        ("auth_token: 1234", "auth_token: [REDACTED]"),
        ("password_token: 1234", "password_token: [REDACTED]"),
        // Quoted short numbers & weak credential words on non-strict credential keys
        ("\"api_key\": \"12345\"", "\"api_key\": \"[REDACTED]\""),
        ("\"api_key\": \"default\"", "\"api_key\": \"[REDACTED]\""),
        ("\"session_id\": \"48291\"", "\"session_id\": \"[REDACTED]\""),
        ("api_key: 12345", "api_key: [REDACTED]"),
        ("api_key: active", "api_key: [REDACTED]"),
        ("token: ok", "token: [REDACTED]"),
        ("\"token\": \"12345\"", "\"token\": \"[REDACTED]\""),
        // URL query-parameter strictness
        (
            "https://example.com/login?password=1234&secret=true",
            "https://example.com/login?password=[REDACTED]&secret=[REDACTED]",
        ),
        (
            "https://example.com/login?password=null&secret=undefined",
            "https://example.com/login?password=[REDACTED]&secret=[REDACTED]",
        ),
        (
            "https://example.com/login?password=nil",
            "https://example.com/login?password=[REDACTED]",
        ),
        (
            "https://example.com/verify?token=48291",
            "https://example.com/verify?token=[REDACTED]",
        ),
        (
            "https://example.com/api?key=1234&sig=12345",
            "https://example.com/api?key=[REDACTED]&sig=[REDACTED]",
        ),
        ("https://example.com/api?key=default", "https://example.com/api?key=[REDACTED]"),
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
