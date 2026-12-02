//! The predicate registry (storage §3.3): the built-ins every store is seeded with. Unknown
//! predicates are family `custom`, cardinality `many`, not used by `check`.

/// One registry entry. `subject_kinds` / `object_kinds` are advisory (`*` = any).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Predicate {
    pub name: &'static str,
    pub family: &'static str,
    /// Cardinality `one`: a new current value supersedes the old one at the link stage.
    pub single: bool,
    pub inverse: Option<&'static str>,
    pub symmetric: bool,
    pub subject_kinds: &'static [&'static str],
    pub object_kinds: &'static [&'static str],
    pub in_check: bool,
}

const ANY: &[&str] = &[];

macro_rules! p {
    ($name:literal, $family:literal, $single:literal, $inv:expr, $sym:literal, $s:expr, $o:expr, $check:literal) => {
        Predicate {
            name: $name,
            family: $family,
            single: $single,
            inverse: $inv,
            symmetric: $sym,
            subject_kinds: $s,
            object_kinds: $o,
            in_check: $check,
        }
    };
}

/// The built-in predicates (storage §3.3).
pub const BUILTIN: &[Predicate] = &[
    p!("IS_A", "structural", false, None, false, ANY, &["concept"], true),
    p!("CONTAINS", "structural", false, Some("PART_OF"), false, ANY, ANY, true),
    p!(
        "DEPENDS_ON",
        "structural",
        false,
        Some("DEPENDED_ON_BY"),
        false,
        &["repo", "service", "library"],
        &["library", "service"],
        true
    ),
    p!(
        "REQUIRES_RUNTIME",
        "structural",
        false,
        None,
        false,
        &["library", "service"],
        &["runtime"],
        true
    ),
    p!(
        "USES_PROTOCOL",
        "structural",
        false,
        None,
        false,
        &["service", "library"],
        &["protocol"],
        true
    ),
    p!("MERGED_INTO", "lineage", true, None, false, ANY, ANY, true),
    p!("RENAMED_TO", "lineage", true, Some("RENAMED_FROM"), false, ANY, ANY, true),
    p!("SPLIT_INTO", "lineage", false, None, false, ANY, ANY, true),
    p!(
        "MEMBER_OF",
        "social",
        false,
        Some("HAS_MEMBER"),
        false,
        &["person", "agent"],
        &["team", "organization"],
        false
    ),
    p!(
        "LEADS",
        "social",
        false,
        Some("LED_BY"),
        false,
        &["person", "agent"],
        &["team", "project"],
        false
    ),
    p!(
        "REPORTS_TO",
        "social",
        true,
        Some("MANAGES"),
        false,
        &["person", "agent"],
        &["person"],
        false
    ),
    p!(
        "COLLABORATES_WITH",
        "social",
        false,
        None,
        true,
        &["person", "agent"],
        &["person", "agent"],
        false
    ),
    p!(
        "WORKS_ON",
        "work",
        false,
        Some("WORKED_ON_BY"),
        false,
        &["person", "agent"],
        &["project", "repo", "service"],
        false
    ),
    p!(
        "OWNS",
        "work",
        false,
        Some("OWNED_BY"),
        false,
        &["person", "team", "agent"],
        &["project", "repo", "service"],
        false
    ),
    p!(
        "REVIEWS",
        "work",
        false,
        Some("REVIEWED_BY"),
        false,
        &["person", "agent"],
        &["repo", "service"],
        false
    ),
    p!(
        "DECIDED",
        "work",
        false,
        Some("DECIDED_BY"),
        false,
        &["person", "agent"],
        &["document", "concept"],
        false
    ),
    p!("DESCRIBES", "work", false, Some("DESCRIBED_IN"), false, &["document"], ANY, false),
    p!(
        "PREFERS",
        "attribute",
        false,
        None,
        false,
        &["person", "agent"],
        &["concept"],
        false
    ),
    p!(
        "HAS_ROLE",
        "attribute",
        false,
        None,
        false,
        &["person", "agent"],
        &["concept"],
        false
    ),
    p!("STATUS", "attribute", true, None, false, ANY, &["concept"], false),
    p!(
        "VERSION",
        "attribute",
        true,
        None,
        false,
        &["library", "service", "runtime"],
        &["concept"],
        false
    ),
    p!("USES_ALGORITHM", "attribute", true, None, false, &["service"], &["concept"], false),
    p!("LOCATED_IN", "attribute", true, None, false, ANY, &["place", "repo", "file"], false),
];

/// The registry entry of a predicate; `None` for a custom one (cardinality `many`).
pub fn lookup(name: &str) -> Option<&'static Predicate> {
    BUILTIN.iter().find(|p| p.name == name)
}

/// Cardinality `one`.
pub fn is_single(name: &str) -> bool {
    lookup(name).is_some_and(|p| p.single)
}

/// The kind a new node gets from the predicate when its registry entry allows exactly one kind at
/// that end (`REQUIRES_RUNTIME` → `runtime`, `REPORTS_TO` → `person`; storage §3.3).
pub fn implied_kind(name: &str, subject_end: bool) -> Option<&'static str> {
    let p = lookup(name)?;
    let kinds = if subject_end { p.subject_kinds } else { p.object_kinds };
    match kinds {
        [one] => Some(one),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry() {
        assert!(is_single("STATUS") && is_single("USES_ALGORITHM") && is_single("VERSION"));
        assert!(!is_single("DEPENDS_ON") && !is_single("FAILED"));
        assert_eq!(implied_kind("REQUIRES_RUNTIME", false), Some("runtime"));
        assert_eq!(implied_kind("REPORTS_TO", false), Some("person"));
        assert_eq!(implied_kind("REPORTS_TO", true), None);
        assert_eq!(implied_kind("USES_ALGORITHM", true), Some("service"));
        assert_eq!(implied_kind("CUSTOM_THING", true), None);
    }
}
