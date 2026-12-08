//! The ranking track's fixtures run (P1b B2, B3, B11): S6's appraisal, S8's decay, S5's structured
//! P1b queries and S3's P1b subset (the factors `R` and `I`, the `said` subset), with the P1b steps gated, on both backends, through the engine. This binary gates
//! P1b for itself; the P1a harness (`fixtures.rs`) skips these steps.
#![forbid(unsafe_code)]

use agent_memory_testkit::runner::{set_harness_phase, Status};
use agent_memory_testkit::{run_suite_on, trace, BackendKind};

/// The files this track owns.
const FILES: &[&str] = &["s03_retrieval_p1b", "s05_structured_p1b", "s06_appraisal_p1b", "s08_decay_p1b"];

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
fn the_ranking_traces_pass_when_gated_on_both_backends() {
    for kind in [BackendKind::Memory, BackendKind::Sqlite] {
        for suite in ["S3", "S5", "S6", "S8"] {
            let (failures, ran) = run(suite, kind);
            assert!(failures.is_empty(), "{suite} on {}: {failures:#?}", kind.name());
            assert!(ran > 0, "{suite} on {}: no P1b step ran", kind.name());
        }
    }
    set_harness_phase(None);
}
