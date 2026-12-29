//! agent-memory-testkit: the evaluation harness of evaluation §2. It parses the traces of
//! `fixtures/traces`, checks each line against `fixtures/trace.schema.json`, runs them through
//! `Engine::handle` on a `VirtualClock` in the settle and no-settle modes (through the engine's
//! `PipelineControl`), binds labels, applies the expectations of `fixtures/README.md`, and reports
//! every step as pass, fail or unsupported, with the metrics of evaluation §3.
#![forbid(unsafe_code)]

/// The embedder, for the bench's corpus tools (so the bench needs no edge of its own).
pub use agent_memory_embed as embed;

pub mod ablation;
pub mod backends;
pub mod beam;
pub mod blocklevel;
pub mod conformance;
pub mod expect;
pub mod label_checks;
pub mod latency_store;
pub mod longmemeval;
pub mod matchers;
pub mod memora;
pub mod metrics;
pub mod patterns;
pub mod persona;
pub mod powerloss;
pub mod report;
pub mod runner;
pub mod schema;
pub mod server_layer;
pub mod trace;

use report::{FileResult, Report};

pub use backends::BackendKind;

/// How the harness runs: the backend, the embedder when the model is available (the vector
/// generator is skipped, and reported, without one), and the fusion weights (`None`: the engine's
/// defaults; the calibration of evaluation §4.2 checks a candidate setting against the S3 gates).
#[derive(Clone)]
pub struct RunOptions {
    pub backend: BackendKind,
    pub embedder: Option<std::sync::Arc<dyn agent_memory_core::ports::Embedder>>,
    pub verifier: Option<std::sync::Arc<dyn agent_memory_core::ports::Verifier>>,
    pub second_stage: Option<std::sync::Arc<dyn agent_memory_core::ports::SecondStageChecker>>,
    pub curator: Option<std::sync::Arc<dyn agent_memory_core::ports::MemoryCurator>>,
    pub fusion: Option<agent_memory_core::read::recall::rank::FusionConfig>,
    /// The I1 recall levers (`None`: all off, the engine's defaults).
    pub tuning: Option<agent_memory_core::read::recall::tuning::RecallTuning>,
    /// Every trace goes through the server layer (P1a A13, "every P1a subset again through the
    /// server"): agent calls carry real access tokens issued by the server's credential service,
    /// whatever the trace's own `meta.layer`.
    pub server: bool,
}

impl RunOptions {
    pub fn new(backend: BackendKind) -> Self {
        Self {
            backend,
            embedder: None,
            verifier: None,
            second_stage: None,
            curator: None,
            fusion: None,
            tuning: None,
            server: false,
        }
    }
}

/// Loads the concrete [`agent_memory_embed::GraniteEmbedder`] for the harness so callers can share
/// it with both the engine and an opt-in 2nd-stage LoRA adapter.
pub fn load_granite_embedder() -> Result<Option<std::sync::Arc<agent_memory_embed::GraniteEmbedder>>, String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    match agent_memory_embed::locate_model(&root, None) {
        Ok(dir) => {
            let cfg = agent_memory_embed::EmbedConfig {
                model_dir: Some(dir),
                ..Default::default()
            };
            let e = agent_memory_embed::GraniteEmbedder::load(&cfg).map_err(|e| e.to_string())?;
            Ok(Some(std::sync::Arc::new(e)))
        }
        Err(why) if agent_memory_embed::model_required() => Err(format!("the model is required: {why}")),
        Err(_) => Ok(None),
    }
}

/// Loads the real embedder for the harness: `AGENT_MEMORY_MODEL_DIR` (relative paths from the
/// workspace root), else `None` with the reason; `AGENT_MEMORY_REQUIRE_MODEL=1` turns a missing
/// model into an error.
pub fn load_embedder() -> Result<Option<std::sync::Arc<dyn agent_memory_core::ports::Embedder>>, String> {
    Ok(load_granite_embedder()?.map(|e| e as std::sync::Arc<dyn agent_memory_core::ports::Embedder>))
}

/// Loads the opt-in 2nd-stage Granite LoRA answerability checker when
/// `AGENT_MEMORY_SECOND_STAGE_ADAPTER` is set.
pub fn load_second_stage(
    embedder: Option<&std::sync::Arc<agent_memory_embed::GraniteEmbedder>>,
) -> Result<Option<std::sync::Arc<dyn agent_memory_core::ports::SecondStageChecker>>, String> {
    let Some(path) = std::env::var_os(agent_memory_embed::second_stage::SECOND_STAGE_ADAPTER_ENV) else {
        return Ok(None);
    };
    if path.is_empty() {
        return Ok(None);
    }
    let embedder = embedder.ok_or_else(|| {
        format!(
            "{} requires GraniteEmbedder (set AGENT_MEMORY_MODEL_DIR and --vectors on|auto)",
            agent_memory_embed::second_stage::SECOND_STAGE_ADAPTER_ENV
        )
    })?;
    let adapter =
        agent_memory_embed::second_stage::SecondStageAdapter::load_file(std::path::Path::new(&path)).map_err(|e| e.to_string())?;
    let checker =
        agent_memory_embed::second_stage::GraniteSecondStage::from_embedder(embedder.clone(), adapter).map_err(|e| e.to_string())?;
    Ok(Some(std::sync::Arc::new(checker)))
}

/// Loads the local neural semantic verifier when `AGENT_MEMORY_VERIFIER_DIR` is set, and the deeper one that reads
/// the best memories again when `AGENT_MEMORY_DEEP_VERIFIER_DIR` is.
pub fn load_verifier() -> Result<Option<std::sync::Arc<dyn agent_memory_core::ports::Verifier>>, String> {
    use agent_memory_embed::managed_verifier::ManagedVerifier;
    let Some(dir) = std::env::var_os(agent_memory_embed::verifier::VERIFIER_DIR_ENV) else {
        return Ok(None);
    };
    if dir.is_empty() {
        return Ok(None);
    }
    let path = std::path::PathBuf::from(dir);
    let threads = agent_memory_embed::read_threads();
    let now = std::time::Duration::ZERO;
    let quant = agent_memory_embed::WeightQuant::VERIFIER.or_env();
    let mut v = ManagedVerifier::open(path, 160, threads, quant, now).map_err(|e| e.to_string())?;
    if let Some(dir) = std::env::var_os(agent_memory_embed::deep::DEEP_VERIFIER_DIR_ENV).filter(|dir| !dir.is_empty()) {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let embedder = agent_memory_embed::locate_model(&root, None)?;
        let quant = agent_memory_embed::WeightQuant::default().or_env();
        v = v.with_second(ManagedVerifier::open_deep(dir.into(), embedder, threads, quant, now).map_err(|e| e.to_string())?);
    }
    Ok(Some(std::sync::Arc::new(v)))
}

/// Loads the local quantized CPU Curator SLM when `AGENT_MEMORY_CURATOR_DIR` is set.
pub fn load_curator() -> Result<Option<std::sync::Arc<dyn agent_memory_core::ports::MemoryCurator>>, String> {
    let Some(dir) = std::env::var_os(agent_memory_embed::curator::CURATOR_DIR_ENV) else {
        return Ok(None);
    };
    if dir.is_empty() {
        return Ok(None);
    }
    let path = std::path::PathBuf::from(dir);
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
    let c = agent_memory_embed::curator::LocalSlmCurator::load(&path, agent_memory_embed::curator::DEFAULT_MAX_NEW_TOKENS, threads)
        .map_err(|e| e.to_string())?;
    Ok(Some(std::sync::Arc::new(c)))
}

/// Runs one trace in each of its modes on the memory backend.
pub fn run_trace(t: &trace::Trace, schema: &schema::Schema) -> FileResult {
    run_trace_on(t, schema, BackendKind::Memory)
}

/// Runs one trace in each of its modes, each on a fresh backend of the given kind.
pub fn run_trace_on(t: &trace::Trace, schema: &schema::Schema, backend: BackendKind) -> FileResult {
    run_trace_with(t, schema, &RunOptions::new(backend))
}

/// As [`run_trace_on`], with the options' embedder.
pub fn run_trace_with(t: &trace::Trace, schema: &schema::Schema, opts: &RunOptions) -> FileResult {
    let mut schema_errors = Vec::new();
    schema_errors.extend(schema.errors(&t.meta).into_iter().map(|e| format!("line 1: {e}")));
    for (line, step) in &t.steps {
        schema_errors.extend(schema.errors(step).into_iter().map(|e| format!("line {line}: {e}")));
    }
    let modes = t.modes().iter().map(|m| runner::Runner::with(t, m, opts).run()).collect();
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
    run_suite_with(dir, suite, &RunOptions::new(backend))
}

/// As [`run_suite`], with the given options.
pub fn run_suite_with(dir: &std::path::Path, suite: &str, opts: &RunOptions) -> Result<Report, String> {
    let backend = opts.backend;
    let schema = schema::Schema::load(&dir.join("trace.schema.json"))?;
    let traces = trace::all(dir)?;
    let files = traces
        .iter()
        .filter(|t| suite == "all" || t.suite().eq_ignore_ascii_case(suite))
        .map(|t| run_trace_with(t, &schema, opts))
        .collect();
    Ok(Report {
        vectors: opts.embedder.is_some(),
        backend: backend.name().into(),
        suite_filter: suite.into(),
        files,
    })
}
