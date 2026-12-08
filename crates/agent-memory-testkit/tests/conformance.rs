//! The conformance suite (storage §15) on every backend: one suite, the memory backend and the
//! embedded SQLite backend (FULL commits, design A).
#![forbid(unsafe_code)]

use agent_memory_testkit::{conformance, BackendKind};

fn check(kind: BackendKind) {
    let failures = conformance::run(kind);
    assert!(
        failures.is_empty(),
        "{} conformance failures on {}:\n{}",
        failures.len(),
        kind.name(),
        failures.iter().map(|(n, e)| format!("  {n}: {e}")).collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn memory_backend_conforms() {
    check(BackendKind::Memory);
}

#[test]
fn sqlite_backend_conforms() {
    check(BackendKind::Sqlite);
}

/// Durable-commit design B (the WAL-sync stage): the same suite (P1a-A4).
#[test]
fn sqlite_design_b_conforms() {
    check(BackendKind::SqliteStage);
}
