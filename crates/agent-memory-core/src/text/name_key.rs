//! Name keys: NFKC, lower case, separator runs folded to `_` (recall §2.1).

use unicode_normalization::UnicodeNormalization;

// Decided in round 13 (was a SPEC note of E0): recall §2.1 does not list the separators; E0 folds whitespace, `-` and `_` runs into one
// `_` and trims them at both ends, so "billing service", "BILLING-SERVICE" and "Billing_Service"
// share the key `billing_service` (S11 a03, a04).
fn is_separator(c: char) -> bool {
    c.is_whitespace() || c == '-' || c == '_'
}

/// The exact-resolution key of a name or alias.
pub fn name_key(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut pending_sep = false;
    for c in name.nfkc().flat_map(char::to_lowercase) {
        if is_separator(c) {
            pending_sep = !out.is_empty();
            continue;
        }
        if pending_sep {
            out.push('_');
            pending_sep = false;
        }
        out.push(c);
    }
    out
}

/// An external identity `<namespace>:<id>` (`acme:member/0193…`): a lower-case namespace of 1-32
/// characters `[a-z0-9_-]` and a non-empty id without whitespace.
// Decided in round 13 (was a SPEC note of E0): interfaces §8.1 and §8.3 name the form but not its grammar; E0 uses this reading.
pub fn is_identity(s: &str) -> bool {
    let Some((ns, id)) = s.split_once(':') else { return false };
    !ns.is_empty()
        && ns.len() <= 32
        && ns
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        && !id.is_empty()
        && !id.chars().any(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_case_width_and_separators() {
        assert_eq!(name_key("Billing_Service"), "billing_service");
        assert_eq!(name_key("billing service"), "billing_service");
        assert_eq!(name_key("BILLING-SERVICE"), "billing_service");
        assert_eq!(name_key("  Billing -- Service  "), "billing_service");
        assert_eq!(name_key("ＤＯＣＬＩＮＧ"), "docling", "NFKC folds full-width forms");
        assert_ne!(name_key("Billing_Servce"), name_key("Billing_Service"));
    }

    #[test]
    fn identities() {
        assert!(is_identity("acme:member/0101"));
        assert!(!is_identity("Ana_Ruiz"));
        assert!(!is_identity("Acme:member"));
        assert!(!is_identity("acme:"));
    }
}
