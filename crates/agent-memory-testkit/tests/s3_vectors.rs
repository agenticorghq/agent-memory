//! S3's vector gate (evaluation §4, plan A1a-3) with the real embedder: lexical + vector (the full
//! hybrid) at least 10 points of Recall@10 above lexical-only on the paraphrase subset, on both
//! backends. Needs the model: `AGENT_MEMORY_MODEL_DIR` (relative paths from the workspace root),
//! else the spike's `spikes/embed-candle/models/granite`; without it the test prints a visible
//! `SKIPPED:` line, or fails with `AGENT_MEMORY_REQUIRE_MODEL=1`.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_memory_testkit::{run_suite_with, trace, BackendKind, RunOptions};

#[test]
fn s3_hybrid_beats_lexical_on_paraphrases_with_the_real_embedder() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let default = Path::new("spikes/embed-candle/models/granite");
    let Some(dir) = agent_memory_embed::model_or_skip(&root, Some(default), "the S3 vector gate") else {
        return;
    };
    let cfg = agent_memory_embed::EmbedConfig {
        model_dir: Some(dir),
        ..Default::default()
    };
    let embedder: Arc<dyn agent_memory_core::ports::Embedder> =
        Arc::new(agent_memory_embed::GraniteEmbedder::load(&cfg).expect("the model loads"));
    for backend in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let opts = RunOptions {
            backend,
            embedder: Some(embedder.clone()),
            verifier: None,
            second_stage: None,
            curator: None,
            fusion: None,
            tuning: None,
            server: false,
        };
        let report = run_suite_with(&trace::fixtures_dir(), "S3", &opts).expect("run");
        assert!(report.vectors);
        assert_eq!(report.totals().fail, 0, "{}", report.to_markdown());
        let gate = report
            .gates()
            .into_iter()
            .find(|g| g.name.contains("hybrid"))
            .expect("the paraphrase gate");
        assert_eq!(gate.verdict, "pass", "{}: {:?} on {}", gate.name, gate.value, backend.name());
        assert!(gate.value.unwrap_or(0.0) >= 0.10);
    }
}
