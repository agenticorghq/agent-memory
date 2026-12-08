//! P1a A13, "every P1a subset again through the server": S1 to S5, S7, S10 and S11 (and the notes
//! and watchpoint traces) run with `RunOptions::server`, so every agent call carries an access
//! token issued by the server's credential service and goes through its gateway into
//! `Engine::handle`. The same steps must pass and fail as at the engine layer, on both backends;
//! S10 runs without a known failure (line 33's end-state count passes once the token steps run);
//! S4 is the A1a-7 "again through the server" run. With the model present (`AGENT_MEMORY_MODEL_DIR`)
//! S3 also runs with its vector generator and the paraphrase gate must hold.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use agent_memory_testkit::runner::Status;
use agent_memory_testkit::{run_suite_with, trace, BackendKind, RunOptions};

type Outcomes = BTreeMap<(String, String, usize), Status>;

fn outcomes(opts: &RunOptions) -> Outcomes {
    let report = run_suite_with(&trace::fixtures_dir(), "all", opts).expect("run");
    let mut out = Outcomes::new();
    for f in &report.files {
        assert!(f.schema_errors.is_empty(), "{}: {:?}", f.file, f.schema_errors);
        for m in &f.modes {
            for s in &m.steps {
                out.insert((f.file.clone(), m.mode.clone(), s.line), s.status);
            }
        }
    }
    out
}

fn through_the_server(kind: BackendKind) {
    let mut opts = RunOptions::new(kind);
    let engine = outcomes(&opts);
    opts.server = true;
    let server = outcomes(&opts);
    assert_eq!(engine.len(), server.len(), "the same steps run");
    let failing: Vec<_> = server.iter().filter(|(_, s)| **s == Status::Fail).collect();
    assert!(failing.is_empty(), "failing through the server on {}: {failing:?}", kind.name());
    let differing: Vec<_> = server
        .iter()
        .filter(|(k, s)| engine.get(*k) != Some(s) && **s != Status::Pass)
        .collect();
    assert!(differing.is_empty(), "{differing:?}");
    // Every suite of the P1a exit ran, and the steps that need a token passed (S10, with line 33).
    let files: std::collections::BTreeSet<&str> = server.keys().map(|k| k.0.as_str()).collect();
    for f in [
        "s01_temporal",
        "s02_rules_conflicts",
        "s03_retrieval_p1a",
        "s04_governance_isolation",
        "s05_structured_queries",
        "s07_live_pipeline_p1a",
        "s07_notes_p1a",
        "s10_boundaries_p1a",
        "s11_entities_p1a",
        "s11_watchpoints_p1a",
    ] {
        assert!(files.contains(f), "{f} ran");
    }
    let s10: Vec<_> = server.iter().filter(|(k, _)| k.0 == "s10_boundaries_p1a").collect();
    assert!(!s10.is_empty() && s10.iter().all(|(_, s)| **s == Status::Pass), "{s10:?}");
    assert_eq!(server.get(&("s10_boundaries_p1a".into(), "settle".into(), 33)), Some(&Status::Pass));
}

#[test]
fn every_p1a_subset_passes_through_the_server_on_memory() {
    through_the_server(BackendKind::Memory);
}

#[test]
fn every_p1a_subset_passes_through_the_server_on_sqlite() {
    through_the_server(BackendKind::Sqlite);
}

#[test]
fn s3_with_vectors_passes_through_the_server() {
    let Some(embedder) = agent_memory_testkit::load_embedder().expect("model") else {
        eprintln!("no model: the vector run is skipped");
        return;
    };
    let mut opts = RunOptions::new(BackendKind::SqliteNormal);
    opts.embedder = Some(embedder);
    opts.server = true;
    let report = run_suite_with(&trace::fixtures_dir(), "S3", &opts).expect("run");
    assert!(report.vectors);
    assert_eq!(report.totals().fail, 0, "{}", report.to_markdown());
    let gate = report
        .gates()
        .into_iter()
        .find(|g| g.name.contains("hybrid"))
        .expect("the paraphrase gate");
    assert_eq!(gate.verdict, "pass", "{}: {:?}", gate.name, gate.value);
}
