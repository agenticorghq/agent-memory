//! Model loading, idle-unload configuration, and start-up warnings for optional models.
//!
//! An optional model that is not installed must not stop `agent-memoryd`: the server starts,
//! logs what is missing and what that means, and exposes the same information in `status`.
//! A configured wrong path or a damaged model file stays a start-up error.

use std::path::Path;
use std::sync::Arc;

#[cfg(feature = "embed")]
use agent_memory_core::engine::MissingModel;
use agent_memory_core::ports::MemoryCurator;

#[cfg(feature = "embed")]
use std::path::PathBuf;

#[cfg(feature = "embed")]
use crate::runtime::ServeConfig;

#[cfg(feature = "embed")]
pub(crate) fn embed_config(file: &crate::config_file::FileConfig, model_dir: Option<PathBuf>) -> agent_memory_embed::EmbedConfig {
    let mut cfg = agent_memory_embed::EmbedConfig {
        model_dir,
        ..Default::default()
    };
    if let Some(n) = file.int("embedding.query_threads") {
        cfg.query_threads = n.max(1) as usize;
    }
    if let Some(n) = file.int("embedding.background_threads") {
        cfg.background_threads = n.max(1) as usize;
    }
    cfg.quant = weight_quant(file, "embedding.quant", agent_memory_embed::WeightQuant::default());
    cfg
}

/// How a model's weights are held; `AGENT_MEMORY_WEIGHT_QUANT` wins for every model, for A/B runs.
#[cfg(feature = "embed")]
pub(crate) fn weight_quant(
    file: &crate::config_file::FileConfig,
    key: &str,
    default: agent_memory_embed::WeightQuant,
) -> agent_memory_embed::WeightQuant {
    file.str(key)
        .and_then(agent_memory_embed::WeightQuant::parse)
        .unwrap_or(default)
        .or_env()
}

/// Adds the deep verifier in `dir`, which shares the files of the embedder. Recall answers without it too, so a server
/// whose embedder is damaged starts all the same. A directory that holds no such verifier is a mistake in the settings.
#[cfg(feature = "embed")]
pub(crate) fn with_deep_verifier(
    verifier: agent_memory_embed::managed_verifier::ManagedVerifier,
    cfg: &ServeConfig,
    cache: &agent_memory_embed::cache::ModelCache,
    dir: PathBuf,
    threads: usize,
    idle: std::time::Duration,
) -> Result<agent_memory_embed::managed_verifier::ManagedVerifier, String> {
    use agent_memory_embed::managed_verifier::ManagedVerifier;
    let shown = dir.display().to_string();
    agent_memory_embed::deep::DeepVerifier::check_dir(&dir).map_err(|e| format!("loading the deep verifier from {shown}: {e}"))?;
    let of_embedder = || cache.dir_for(&agent_memory_embed::GRANITE_R2);
    let embedder = cfg.model_dir.clone().unwrap_or_else(of_embedder);
    let quant = weight_quant(&cfg.file, "embedding.quant", agent_memory_embed::WeightQuant::default());
    match ManagedVerifier::open_deep(dir, embedder, threads, quant, idle) {
        Ok(deep) => {
            eprintln!("agent-memoryd: Recall has the best memories read again by {shown}");
            Ok(verifier.with_second(deep))
        }
        Err(e) => {
            eprintln!("agent-memoryd: Recall goes on without the deep verifier from {shown}: {e}");
            Ok(verifier)
        }
    }
}

#[cfg(feature = "embed")]
pub(crate) fn load_embedder(dir: &Path) -> Result<Arc<dyn agent_memory_core::ports::Embedder>, String> {
    let cfg = agent_memory_embed::EmbedConfig {
        model_dir: Some(dir.to_path_buf()),
        ..Default::default()
    };
    let e = agent_memory_embed::GraniteEmbedder::load(&cfg).map_err(|e| format!("loading the model: {e}"))?;
    Ok(Arc::new(e))
}

/// An idle limit in minutes from `env`, else from the file's `key`. Zero keeps the model in memory.
#[cfg(feature = "embed")]
pub(crate) fn unload_after(file: &crate::config_file::FileConfig, env: &str, key: &str) -> Result<Option<std::time::Duration>, String> {
    let minutes = match std::env::var(env) {
        Ok(raw) if !raw.trim().is_empty() => Some(
            raw.trim()
                .parse::<u64>()
                .map_err(|_| format!("{env} {raw:?}: expected non-negative integer minutes (0 = always loaded)"))?,
        ),
        _ => file.int(key).map(|n| n.max(0) as u64),
    };
    Ok(minutes.map(|m| std::time::Duration::from_secs(m.saturating_mul(60))))
}

#[cfg(feature = "embed")]
pub(crate) fn curator_threads(file: &crate::config_file::FileConfig) -> usize {
    file.int("curator.threads")
        .map_or(agent_memory_embed::curator::DEFAULT_THREADS, |n| n as usize)
}

/// Holds the curator to `[curator] threads`. Call it before the first other thread starts: it sets a variable of
/// this process, unless the operator did.
#[cfg(feature = "embed")]
pub(crate) fn limit_curator_threads(file: &crate::config_file::FileConfig) {
    let var = agent_memory_embed::curator::CANDLE_THREADS_ENV;
    if std::env::var_os(var).is_none() {
        std::env::set_var(var, curator_threads(file).to_string());
    }
}

/// Outcome of resolving `[curator]` at server start-up.
pub(crate) enum CuratorChoice {
    Attached(Arc<dyn MemoryCurator>),
    #[cfg(feature = "embed")]
    Missing(MissingModel),
    Disabled,
}

/// Resolves the optional curator. When `curator.mode = "local"` and no model is installed (and no
/// explicit path is configured), returns `Ok(CuratorChoice::Missing(_))` so the server still
/// starts and reports what is missing; an explicit bad path or a damaged model stays an error.
pub(crate) fn build_curator(file: &crate::config_file::FileConfig, models_dir: &Path) -> Result<CuratorChoice, String> {
    let _ = models_dir;
    let mode = file.str("curator.mode");
    match mode {
        Some("off") => Ok(CuratorChoice::Disabled),
        Some("command") => {
            let argv = file.strs("curator.command").unwrap_or_default();
            let timeout = std::time::Duration::from_secs(file.int("curator.timeout_s").unwrap_or(60) as u64);
            let curator = agent_memory_extract::CommandCurator::new(argv, timeout)?;
            Ok(CuratorChoice::Attached(Arc::new(curator)))
        }
        Some("local") | None => {
            #[cfg(feature = "embed")]
            {
                let cache = agent_memory_embed::cache::ModelCache::new(models_dir);
                let explicit_dir = file
                    .path("curator.model_dir")
                    .or_else(|| std::env::var_os(agent_memory_embed::curator::CURATOR_DIR_ENV).map(PathBuf::from))
                    .filter(|p| !p.as_os_str().is_empty());
                let dir = explicit_dir.or_else(|| cache.preferred_curator_dir());
                if let Some(dir) = dir {
                    let max_tokens = file
                        .int("curator.max_tokens")
                        .map(|n| n as usize)
                        .unwrap_or(agent_memory_embed::curator::DEFAULT_MAX_NEW_TOKENS);
                    let threads = curator_threads(file);
                    let unload_after = unload_after(
                        file,
                        agent_memory_embed::managed_curator::CURATOR_UNLOAD_MINUTES_ENV,
                        "curator.unload_after_minutes",
                    )?
                    .unwrap_or(agent_memory_embed::managed_curator::DEFAULT_UNLOAD_AFTER);
                    let curator = agent_memory_embed::managed_curator::ManagedCurator::open(
                        dir.clone(),
                        max_tokens,
                        threads,
                        agent_memory_platform::yield_to_others,
                        unload_after,
                    )
                    .map_err(|e| format!("loading local curator from {}: {e}", dir.display()))?;
                    return Ok(CuratorChoice::Attached(Arc::new(curator)));
                } else if mode == Some("local") {
                    let message = missing_curator_message();
                    eprintln!("agent-memoryd: {message}");
                    return Ok(CuratorChoice::Missing(MissingModel {
                        role: "curator",
                        degraded: "curator_unavailable",
                        message,
                    }));
                }
            }
            #[cfg(not(feature = "embed"))]
            if mode == Some("local") {
                return Err("curator.mode = \"local\" requires the embed feature".into());
            }
            Ok(CuratorChoice::Disabled)
        }
        Some(other) => Err(format!("curator.mode = {other:?}: expected off, local or command")),
    }
}

#[cfg(feature = "embed")]
pub(crate) fn missing_embedder_warning(model: &str) -> String {
    format!(
        "agent-memoryd: no embedding model is installed: Recall searches by words only and is much weaker (install {model} or pass --model-dir)"
    )
}

#[cfg(feature = "embed")]
pub(crate) fn missing_verifier_message() -> String {
    format!(
        "no verifier is installed: Recall does not check its answers, and outdated facts are not found by meaning (install {})",
        agent_memory_embed::VERIFIER_V5_MULTILINGUAL.model
    )
}

#[cfg(feature = "embed")]
pub(crate) fn missing_curator_message() -> String {
    format!(
        "no curator model is installed: conversations are not distilled in the background and indirect updates are off (install {} or set curator.model_dir)",
        agent_memory_embed::CURATOR_0_5B_V3_Q8.model
    )
}

#[cfg(all(test, feature = "embed"))]
mod tests {
    use super::*;
    use crate::model::{DownloadMode, ModelService, ModelsConfig};

    #[test]
    fn missing_model_warnings_name_model_and_impact() {
        let emb = missing_embedder_warning(agent_memory_embed::GRANITE_R2.model);
        assert!(emb.contains("no embedding model is installed"), "{emb}");
        assert!(emb.contains("words only"), "{emb}");
        assert!(emb.contains(agent_memory_embed::GRANITE_R2.model), "{emb}");
        assert!(emb.contains("--model-dir"), "{emb}");

        let ver = missing_verifier_message();
        assert!(ver.contains("no verifier is installed"), "{ver}");
        assert!(ver.contains("does not check its answers"), "{ver}");
        assert!(ver.contains(agent_memory_embed::VERIFIER_V5_MULTILINGUAL.model), "{ver}");

        let cur = missing_curator_message();
        assert!(cur.contains("no curator model is installed"), "{cur}");
        assert!(cur.contains("not distilled"), "{cur}");
        assert!(cur.contains(agent_memory_embed::CURATOR_0_5B_V3_Q8.model), "{cur}");
    }

    #[test]
    fn missing_manual_model_reports_only_manual_mode_when_cache_empty() {
        let root = std::env::temp_dir().join(format!("am-runtime-model-warn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let managed = agent_memory_embed::managed::ManagedEmbedder::new(agent_memory_embed::EmbedConfig::default());
        let manual = ModelService::new(
            root.clone(),
            managed.clone(),
            ModelsConfig {
                download: DownloadMode::Manual,
                ..Default::default()
            },
        );
        assert_eq!(manual.missing_manual_model(), Some(agent_memory_embed::GRANITE_R2.model));

        let auto = ModelService::new(
            root.clone(),
            managed,
            ModelsConfig {
                download: DownloadMode::Auto,
                ..Default::default()
            },
        );
        assert_eq!(auto.missing_manual_model(), None);

        let dir = manual.cache().dir_for(&agent_memory_embed::GRANITE_R2);
        std::fs::create_dir_all(&dir).unwrap();
        for f in agent_memory_embed::GRANITE_R2.files {
            let path = dir.join(f.name);
            if let Some(p) = path.parent() {
                std::fs::create_dir_all(p).unwrap();
            }
            std::fs::File::create(&path).unwrap().set_len(f.size).unwrap();
        }
        assert_eq!(manual.missing_manual_model(), None);

        let _ = std::fs::remove_dir_all(&root);
    }
}
