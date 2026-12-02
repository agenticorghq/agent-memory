//! agent-memory-testkit: the evaluation harness of evaluation §2. It parses the traces of
//! `fixtures/traces`, checks each line against `fixtures/trace.schema.json`, runs them through
//! `Engine::handle` on a `VirtualClock` in the settle and no-settle modes (through the engine's
//! `PipelineControl`), binds labels, applies the expectations of `fixtures/README.md`, and reports
//! every step as pass, fail or unsupported, with the metrics of evaluation §3.
#![forbid(unsafe_code)]

pub mod backends;
pub mod conformance;
pub mod expect;
pub mod matchers;
pub mod metrics;
pub mod patterns;
pub mod report;
pub mod runner;
pub mod schema;
pub mod trace;

use report::{FileResult, Report};

pub use backends::BackendKind;

/// Runs one trace in each of its modes on the memory backend.
pub fn run_trace(t: &trace::Trace, schema: &schema::Schema) -> FileResult {
    run_trace_on(t, schema, BackendKind::Memory)
}

/// Runs one trace in each of its modes, each on a fresh backend of the given kind.
pub fn run_trace_on(t: &trace::Trace, schema: &schema::Schema, backend: BackendKind) -> FileResult {
    let mut schema_errors = Vec::new();
    schema_errors.extend(schema.errors(&t.meta).into_iter().map(|e| format!("line 1: {e}")));
    for (line, step) in &t.steps {
        schema_errors.extend(schema.errors(step).into_iter().map(|e| format!("line {line}: {e}")));
    }
    let modes = t.modes().iter().map(|m| runner::Runner::on(t, m, backend).run()).collect();
    FileResult {
        suite: t.suite().into(),
        file: t.name.clone(),
        phase: t.phase().into(),
        layer: t.layer().into(),
        schema_errors,
        modes,
    }
}

/// Runs every trace of the fixtures directory whose suite matches (`S1`..`S11` or `all`) on the
/// memory backend.
pub fn run_suite(dir: &std::path::Path, suite: &str) -> Result<Report, String> {
    run_suite_on(dir, suite, BackendKind::Memory)
}

/// As [`run_suite`], on the given backend.
pub fn run_suite_on(dir: &std::path::Path, suite: &str, backend: BackendKind) -> Result<Report, String> {
    let schema = schema::Schema::load(&dir.join("trace.schema.json"))?;
    let traces = trace::all(dir)?;
    let files = traces
        .iter()
        .filter(|t| suite == "all" || t.suite().eq_ignore_ascii_case(suite))
        .map(|t| run_trace_on(t, &schema, backend))
        .collect();
    Ok(Report {
        backend: backend.name().into(),
        suite_filter: suite.into(),
        files,
    })
}
