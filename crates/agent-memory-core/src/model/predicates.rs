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
    // SPEC: storage §3.3 lists no predicates for what a person's life holds one value of at a time.
    // The I2 extraction proposed them under free verbs (LIVES_IN 89, WORKS_AT 65, WORKS_AS 19 in 46k
    // triples), as cardinality `many`, so an outdated value stayed current next to the new one. I3
    // registers these three as cardinality `one` and reads a few synonyms as them (`canonical`); every
    // other free verb stays `custom`, `many`. NAMED and HAS_BIRTHDAY were tried and left out: a person
    // has several named things (a cat and a dog) and several birthdays to remember, so a new value is
    // not a replacement (the run showed "the cat is named X" ended by "the dog is named Y").
    p!("LIVES_IN", "attribute", true, None, false, &["person", "agent"], &["place"], false),
    p!(
        "WORKS_AT",
        "attribute",
        true,
        None,
        false,
        &["person", "agent"],
        &["organization"],
        false
    ),
    p!(
        "WORKS_AS",
        "attribute",
        true,
        None,
        false,
        &["person", "agent"],
        &["concept"],
        false
    ),
];

/// Synonyms of the registered predicates an extractor tends to write, and the predicate they are
/// read as (storage §3.3: normalisation through the registry). Past or planned states
/// (`LIVED_IN`, `MOVED_TO`, `PLANS_TO_WORK_AT`) are different claims and are not listed.
const ALIASES: &[(&str, &str)] = &[
    ("RESIDES_IN", "LIVES_IN"),
    ("LIVING_IN", "LIVES_IN"),
    ("LIVES_AT", "LIVES_IN"),
    ("RESIDES_AT", "LIVES_IN"),
    ("WORKS_FOR", "WORKS_AT"),
    ("WORKING_AT", "WORKS_AT"),
    ("EMPLOYED_BY", "WORKS_AT"),
    ("EMPLOYED_AT", "WORKS_AT"),
    ("WORKING_AS", "WORKS_AS"),
    ("EMPLOYED_AS", "WORKS_AS"),
    ("HAS_JOB_TITLE", "WORKS_AS"),
    ("HAS_OCCUPATION", "WORKS_AS"),
    ("HAS_PROFESSION", "WORKS_AS"),
];

/// The registry name a predicate is read as: itself, or the registered predicate it is a synonym
/// of.
pub fn canonical(name: &str) -> &str {
    ALIASES.iter().find(|a| a.0 == name).map_or(name, |a| a.1)
}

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
        for p in ["LIVES_IN", "WORKS_AT", "WORKS_AS"] {
            assert!(is_single(p), "{p}");
        }
        assert!(
            !is_single("NAMED") && !is_single("HAS_BIRTHDAY"),
            "a person has several named things and birthdays"
        );
        assert_eq!(canonical("RESIDES_IN"), "LIVES_IN");
        assert_eq!(canonical("HAS_NAME"), "HAS_NAME");
        assert_eq!(canonical("LIVED_IN"), "LIVED_IN");
        assert!(ALIASES.iter().all(|(_, to)| is_single(to) && lookup(to).is_some()));
        assert!(
            ALIASES.iter().all(|(from, _)| lookup(from).is_none()),
            "an alias is not itself registered"
        );
    }
}
