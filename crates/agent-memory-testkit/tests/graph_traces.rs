//! The graph and identity track's fixtures run (P1b B5 to B7): S2's rules by key and contradicting
//! rules, S11's same-name people (the twelve later-phase steps of `s11_entities_p1a`) and its
//! relationship, appraisal and forgetting steps, S9's identity admin; with the P1b steps gated, on
//! both backends, through the engine. This binary gates P1b for itself; the P1a harness
//! (`fixtures.rs`) skips these steps.
#![forbid(unsafe_code)]

use agent_memory_testkit::runner::{set_harness_phase, Status};
use agent_memory_testkit::{run_suite_on, trace, BackendKind};

/// The files this track owns, or whose P1b steps it owns.
const FILES: &[&str] = &["s02_rules_p1b", "s11_entities_p1a", "s11_entities_p1b", "s09_identity_p1b"];

fn run(suite: &str, kind: BackendKind) -> (Vec<(String, usize, String, String)>, usize) {
    set_harness_phase(Some("P1b"));
    let report = run_suite_on(&trace::fixtures_dir(), suite, kind).expect("run");
    let mut failures = Vec::new();
    let mut ran = 0;
    for f in report.files.iter().filter(|f| FILES.iter().any(|n| f.file.ends_with(n))) {
        assert!(f.schema_errors.is_empty(), "{}: {:?}", f.file, f.schema_errors);
        for m in &f.modes {
            for s in &m.steps {
                match s.status {
                    Status::Fail => failures.push((f.file.clone(), s.line, m.mode.clone(), s.reason.clone().unwrap_or_default())),
                    Status::Pass => ran += 1,
                    _ => {}
                }
            }
        }
    }
    (failures, ran)
}

/// One test: the gated phase is process-wide, so the runs are in order.
#[test]
fn the_graph_and_identity_traces_pass_when_gated_on_both_backends() {
    for kind in [BackendKind::Memory, BackendKind::Sqlite] {
        // S9 (identity admin) joins when B6 adds its trace.
        for (suite, at_least) in [("S2", 30), ("S11", 60)] {
            let (failures, ran) = run(suite, kind);
            assert!(failures.is_empty(), "{suite} on {}: {failures:#?}", kind.name());
            assert!(ran >= at_least, "{suite} on {}: only {ran} steps ran", kind.name());
        }
    }
    set_harness_phase(None);
}
