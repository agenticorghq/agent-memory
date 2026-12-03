//! The `pattern` keywords of `trace.schema.json`, checked by hand: no regex in our code (plan
//! §3). An unknown pattern fails closed, so a schema change is noticed here.

fn all(s: &str, f: impl Fn(char) -> bool) -> bool {
    s.chars().all(f)
}

fn lower_alnum_us(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'
}

fn digits(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_digit())
}

/// Whether `s` matches the schema's `pattern`; `Err` for a pattern this checker does not know.
pub fn matches(pattern: &str, s: &str) -> Result<bool, String> {
    let first = s.chars().next();
    Ok(match pattern {
        // label
        "^[a-z][a-z0-9_]*$" => first.is_some_and(|c| c.is_ascii_lowercase()) && all(s, lower_alnum_us),
        // ids
        "^[a-z0-9][a-z0-9_]*$" => first.is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) && all(s, lower_alnum_us),
        // agent id
        "^[A-Za-z0-9_:./-]{1,128}$" => {
            (1..=128).contains(&s.chars().count()) && all(s, |c| c.is_ascii_alphanumeric() || "_:./-".contains(c))
        }
        // time: YYYY-MM-DDTHH:MM:SS.mmmZ
        "^\\d{4}-\\d{2}-\\d{2}T\\d{2}:\\d{2}:\\d{2}\\.\\d{3}Z$" => {
            let b = s.as_bytes();
            b.len() == 24
                && digits(&s[0..4], 4)
                && b[4] == b'-'
                && digits(&s[5..7], 2)
                && b[7] == b'-'
                && digits(&s[8..10], 2)
                && b[10] == b'T'
                && digits(&s[11..13], 2)
                && b[13] == b':'
                && digits(&s[14..16], 2)
                && b[16] == b':'
                && digits(&s[17..19], 2)
                && b[19] == b'.'
                && digits(&s[20..23], 3)
                && b[23] == b'Z'
        }
        // duration
        "^[1-9][0-9]*(ms|s|m|h|d)$" => {
            let unit_at = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
            let (n, unit) = s.split_at(unit_at);
            !n.is_empty() && !n.starts_with('0') && matches!(unit, "ms" | "s" | "m" | "h" | "d")
        }
        // bind path
        "^(data|error|meta)(\\.[a-z_0-9]+)+$" => {
            let mut parts = s.split('.');
            matches!(parts.next(), Some("data" | "error" | "meta"))
                && s.contains('.')
                && parts.all(|p| !p.is_empty() && all(p, lower_alnum_us))
        }
        // active keys: a label or `triple:Subject|PREDICATE|Object`
        "^([a-z][a-z0-9_]*|triple:[^|]+\\|[A-Z][A-Z0-9_]*\\|[^|]+)$" => {
            if let Some(rest) = s.strip_prefix("triple:") {
                let parts: Vec<&str> = rest.split('|').collect();
                parts.len() == 3
                    && !parts[0].is_empty()
                    && !parts[2].is_empty()
                    && parts[1].chars().next().is_some_and(|c| c.is_ascii_uppercase())
                    && all(parts[1], |c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            } else {
                matches("^[a-z][a-z0-9_]*$", s)?
            }
        }
        "^FX-[0-9]{2}$" => s.strip_prefix("FX-").is_some_and(|d| digits(d, 2)),
        "^S([1-9]|1[01])$" => matches!(s, "S1" | "S2" | "S3" | "S4" | "S5" | "S6" | "S7" | "S8" | "S9" | "S10" | "S11"),
        // op words
        "^[a-z]+( [a-z]+)*$" => !s.is_empty() && s.split(' ').all(|w| !w.is_empty() && all(w, |c| c.is_ascii_lowercase())),
        "^[a-z]{2}$" => s.len() == 2 && all(s, |c| c.is_ascii_lowercase()),
        // spec anchors
        "^agent-memory-[a-z0-9-]+\\.md(#[a-z0-9_-]+)?$" => {
            let (file, anchor) = match s.split_once('#') {
                Some((f, a)) => (f, Some(a)),
                None => (s, None),
            };
            file.strip_prefix("agent-memory-")
                .and_then(|r| r.strip_suffix(".md"))
                .is_some_and(|m| !m.is_empty() && all(m, |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
                && anchor.is_none_or(|a| !a.is_empty() && all(a, |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-'))
        }
        _ => return Err(format!("unknown schema pattern {pattern:?}: teach patterns.rs")),
    })
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn known_patterns() {
        let ok = |p: &str, s: &str| matches(p, s).unwrap();
        assert!(ok("^[a-z][a-z0-9_]*$", "jwt_rs256") && !ok("^[a-z][a-z0-9_]*$", "Jwt"));
        assert!(ok(
            "^\\d{4}-\\d{2}-\\d{2}T\\d{2}:\\d{2}:\\d{2}\\.\\d{3}Z$",
            "2026-03-01T09:00:00.000Z"
        ));
        assert!(!ok("^\\d{4}-\\d{2}-\\d{2}T\\d{2}:\\d{2}:\\d{2}\\.\\d{3}Z$", "2026-03-01T09:00:00Z"));
        assert!(ok("^[1-9][0-9]*(ms|s|m|h|d)$", "36h") && !ok("^[1-9][0-9]*(ms|s|m|h|d)$", "0s"));
        assert!(ok("^(data|error|meta)(\\.[a-z_0-9]+)+$", "error.candidates.0.ref"));
        assert!(!ok("^(data|error|meta)(\\.[a-z_0-9]+)+$", "data"));
        assert!(ok(
            "^([a-z][a-z0-9_]*|triple:[^|]+\\|[A-Z][A-Z0-9_]*\\|[^|]+)$",
            "triple:Auth_Service|USES_ALGORITHM|EdDSA"
        ));
        assert!(ok("^S([1-9]|1[01])$", "S11") && !ok("^S([1-9]|1[01])$", "S12"));
        assert!(ok(
            "^agent-memory-[a-z0-9-]+\\.md(#[a-z0-9_-]+)?$",
            "agent-memory-recall.md#34-what-is-retrievable-at-each-stage"
        ));
        assert!(matches("^x+$", "x").is_err());
    }
}
