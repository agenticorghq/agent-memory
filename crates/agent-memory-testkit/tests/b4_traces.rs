//! P1b B4's fixtures run: the S7 and S10 P1b traces (capture; hook capture trust) with the P1b
//! steps gated, on both backends, through the engine (S7) and the server layer (S10). This binary
//! gates P1b for itself; the P1a harness (`fixtures.rs`) skips these steps.
#![forbid(unsafe_code)]

use agent_memory_testkit::runner::{set_harness_phase, Status};
use agent_memory_testkit::{run_suite_on, run_suite_with, trace, BackendKind, RunOptions};

fn run(suite: &str, kind: BackendKind, server: bool) -> Vec<(String, usize, String, String)> {
    set_harness_phase(Some("P1b"));
    let mut opts = RunOptions::new(kind);
    opts.server = server;
    let report = run_suite_with(&trace::fixtures_dir(), suite, &opts).expect("run");
    let mut failures = Vec::new();
    let mut ran = 0;
    for f in report.files.iter().filter(|f| f.file.ends_with("_p1b")) {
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
    assert!(ran > 20, "the P1b steps ran: {ran}");
    failures
}

/// One test: the gated phase is process-wide, so the runs are in order. S7's capture steps pass at
/// the engine and S10's hook capture trust through the server layer, on both backends; then the
/// P1a harness skips every one of these steps (the P1a exit gates P1a only).
#[test]
fn the_p1b_traces_pass_when_gated_and_are_skipped_by_the_p1a_harness() {
    for kind in [BackendKind::Memory, BackendKind::Sqlite] {
        let failures = run("S7", kind, false);
        assert!(failures.is_empty(), "S7 on {}: {failures:#?}", kind.name());
        let failures = run("S10", kind, false);
        assert!(failures.is_empty(), "S10 on {}: {failures:#?}", kind.name());
    }
    set_harness_phase(None);
    let report = run_suite_on(&trace::fixtures_dir(), "S7", BackendKind::Memory).expect("run");
    let f = report
        .files
        .iter()
        .find(|f| f.file.ends_with("s07_live_pipeline_p1b"))
        .expect("the file");
    let skipped = f.modes[0].steps.iter().filter(|s| s.status == Status::Skipped).count();
    assert!(skipped > 20, "{skipped}");
    assert!(f.modes[0].steps.iter().all(|s| s.status != Status::Fail));
}
