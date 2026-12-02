//! The fixtures are the executable spec: every trace validates against `trace.schema.json` and
//! runs to completion in each of its modes. The steps that fail at E0 are pinned, so a regression
//! anywhere else fails this test and an E1 fix shows up as a change to the list.
#![forbid(unsafe_code)]

use agent_memory_testkit::runner::Status;
use agent_memory_testkit::{run_suite, trace};

/// `(file, line, mode)` of the steps expected to fail at E0, with the reason.
const KNOWN_FAILURES: &[(&str, usize, &str, &str)] = &[
    ("s01_temporal", 34, "settle", "link-stage cardinality-one supersession (E1)"),
    ("s01_temporal", 34, "no_settle", "link-stage cardinality-one supersession (E1)"),
    (
        "s05_structured_queries",
        48,
        "settle",
        "link-stage cardinality-one supersession (E1)",
    ),
    (
        "s05_structured_queries",
        51,
        "settle",
        "link-stage cardinality-one supersession (E1)",
    ),
    (
        "s05_structured_queries",
        53,
        "settle",
        "link-stage cardinality-one supersession (E1)",
    ),
    (
        "s05_structured_queries",
        54,
        "settle",
        "link-stage cardinality-one supersession (E1)",
    ),
    (
        "s05_structured_queries",
        55,
        "settle",
        "link-stage cardinality-one supersession (E1)",
    ),
    (
        "s05_structured_queries",
        56,
        "settle",
        "link-stage cardinality-one supersession (E1)",
    ),
    (
        "s05_structured_queries",
        66,
        "settle",
        "link-stage cardinality-one supersession (E1)",
    ),
    (
        "s10_boundaries_p1a",
        33,
        "settle",
        "counts tok_note, written by a token-credential step (server layer, P0/P1a), unsupported in process",
    ),
];

#[test]
fn every_trace_validates_and_runs() {
    let dir = trace::fixtures_dir();
    let report = run_suite(&dir, "all").expect("run");
    assert_eq!(report.files.len(), 9, "nine trace files");
    let mut failures = Vec::new();
    for f in &report.files {
        assert!(
            f.schema_errors.is_empty(),
            "{}: {:?}",
            f.file,
            &f.schema_errors[..f.schema_errors.len().min(5)]
        );
        assert!(!f.modes.is_empty());
        for m in &f.modes {
            assert!(!m.steps.is_empty(), "{} {} ran no step", f.file, m.mode);
            for s in m.steps.iter().filter(|s| s.status == Status::Fail) {
                failures.push((f.file.clone(), s.line, m.mode.clone(), s.reason.clone().unwrap_or_default()));
            }
        }
    }
    let unexpected: Vec<_> = failures
        .iter()
        .filter(|(f, l, m, _)| !KNOWN_FAILURES.iter().any(|k| k.0 == f && k.1 == *l && k.2 == m))
        .collect();
    assert!(unexpected.is_empty(), "unexpected failures: {unexpected:#?}");
    let fixed: Vec<_> = KNOWN_FAILURES
        .iter()
        .filter(|k| !failures.iter().any(|(f, l, m, _)| k.0 == f && k.1 == *l && k.2 == m))
        .collect();
    assert!(fixed.is_empty(), "known failures now pass, drop them from the list: {fixed:?}");
    let t = report.totals();
    assert!(t.pass > 6_000, "{t:?}");
}

#[test]
fn reports_render() {
    let report = run_suite(&trace::fixtures_dir(), "S7").expect("run");
    let md = report.to_markdown();
    assert!(md.contains("| S7 |"), "{md}");
    let j = report.to_json();
    assert_eq!(j["suites"][0]["suite"], "S7");
    assert_eq!(j["totals"]["fail"], 0);
}
