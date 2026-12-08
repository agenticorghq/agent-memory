//! The fixtures are the executable spec: every trace validates against `trace.schema.json` and
//! runs to completion in each of its modes. The steps that still fail are pinned, so a regression
//! anywhere else fails this test and a fix shows up as a change to the list. The E1 exit's gates
//! that need no model are asserted here; `s3_vectors.rs` asserts the S3 gate that needs one.
#![forbid(unsafe_code)]

use agent_memory_testkit::runner::Status;
use agent_memory_testkit::{run_suite, run_suite_on, trace, BackendKind};

/// `(file, line, mode)` of the steps expected to fail, with the reason.
const KNOWN_FAILURES: &[(&str, usize, &str, &str)] = &[(
    "s10_boundaries_p1a",
    32,
    "settle",
    "t17: `agent delete` is not built (P1a), so the agent's credentials are not revoked; the token steps through t15 now pass \
     through the server layer, and with them the end-state count (line 33, no longer a known failure)",
)];

#[test]
fn every_trace_validates_and_runs() {
    check(BackendKind::Memory);
}

/// The same steps pass and fail on the embedded backend (FULL commits, design A).
#[test]
fn every_trace_runs_on_sqlite() {
    check(BackendKind::Sqlite);
}

fn check(kind: BackendKind) {
    let dir = trace::fixtures_dir();
    let report = run_suite_on(&dir, "all", kind).expect("run");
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
    assert!(t.pass > 6_700, "{t:?}");
    // The E1 exit's gates that need no model pass; the others are n/a without one, never failing.
    for g in report.gates() {
        assert_ne!(g.verdict, "fail", "{}: {:?} against {}", g.name, g.value, g.threshold);
        let needs_model_or_corpus = g.name.contains("hybrid") || g.name.contains("ambiguity") || g.threshold.is_empty();
        if !needs_model_or_corpus {
            assert_eq!(g.verdict, "pass", "{}: {:?}", g.name, g.value);
        }
    }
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
