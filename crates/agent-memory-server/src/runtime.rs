//! `serve`: the single-instance lock, the backend and engine, the credential service, the
//! listeners, and the graceful shutdown (server and CLI §6.2, §6.3).

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::ports::{Clock, RandomIds, SystemClock};
use agent_memory_core::storage::Backend;
use agent_memory_core::{Engine, EngineConfig};
use agent_memory_platform::lock::{InstanceLock, LockError};

use crate::auth::Auth;
use crate::conn::{Limits, Shared};
use crate::gateway::{Gateway, ServerInfo};
use crate::identity::ServerIdentity;
use crate::layout::{Layout, Settings};
use crate::listener::{self, Listener};
use crate::pipeline::Background;

/// How long a stop waits for background work, such as a model that is thinking.
const WORKERS_GRACE: Duration = Duration::from_secs(2);

/// Which storage backend `serve` opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendChoice {
    /// In memory, nothing survives the process (tests, CI).
    Memory,
    /// One SQLite file per agent under the data root.
    Sqlite,
}

/// How a server is started.
pub struct ServeConfig {
    pub layout: Layout,
    /// Listener and auth settings; `None`: read `server/settings.json`.
    pub settings: Option<Settings>,
    pub backend: BackendChoice,
    /// The embedding model directory (feature `embed`); without it vector search is unavailable.
    pub model_dir: Option<PathBuf>,
    /// The server manages the embedding model: download on demand, the content-addressed cache,
    /// unload when idle (P1a-A5). `None`: no managed model (`model_dir` may still name one).
    pub models: Option<crate::model::ModelsConfig>,
    pub clock: Arc<dyn Clock>,
    pub limits: Limits,
    /// Overrides of the settings: `Some(None)` turns the listener off.
    pub unix_socket: Option<Option<PathBuf>>,
    pub tls_listen: Option<Option<SocketAddr>>,
    /// Optional standalone Streamable HTTP MCP listener (off by default).
    pub mcp_http: Option<crate::mcp_http::McpHttpConfig>,
    /// The inspector's door; `None` reads `[inspect_http]` of the configuration file.
    pub inspect_http: Option<crate::inspect_http::InspectHttpConfig>,
    /// The rate limits on agent writes (ingestion §3.5): `None` keeps the defaults, `Some(None)`
    /// turns them off (the engine-capacity bench and tests that write in bulk).
    pub rate_limits: Option<Option<agent_memory_core::runtime::ratelimit::RateConfig>>,
    /// Test support: hold every call for this long (see `Gateway::with_test_delay`).
    pub test_delay: Option<std::time::Duration>,
    /// The configuration file (architecture §12): below flags and environment variables, above the defaults.
    pub file: crate::config_file::FileConfig,
}

impl ServeConfig {
    pub fn new(layout: Layout) -> ServeConfig {
        ServeConfig {
            layout,
            settings: None,
            backend: BackendChoice::Sqlite,
            model_dir: None,
            models: None,
            clock: Arc::new(SystemClock),
            limits: Limits::default(),
            unix_socket: None,
            tls_listen: None,
            mcp_http: None,
            inspect_http: None,
            rate_limits: None,
            test_delay: None,
            file: Default::default(),
        }
    }
}

/// A running server.
pub struct Running {
    pub gateway: Arc<Gateway>,
    pub shared: Arc<Shared>,
    pub unix_path: Option<PathBuf>,
    pub tls_addr: Option<SocketAddr>,
    pub mcp_http_addr: Option<SocketAddr>,
    pub mcp_http_tls: bool,
    /// The inspector's door and its base URL.
    inspect_http: Option<(crate::http::HttpListener, String)>,
    pub identity: ServerIdentity,
    listeners: Vec<Listener>,
    mcp_http: Option<crate::http::HttpListener>,
    background: Arc<Background>,
    engine: Arc<Engine>,
    housekeeper: Arc<crate::fleet::Housekeeper>,
    extract_worker: Option<Arc<crate::extract_worker::ExtractWorker>>,
    review_worker: Option<crate::review_worker::ReviewWorker>,
    #[cfg(feature = "embed")]
    models: Option<Arc<crate::model::ModelService>>,
    _lock: InstanceLock,
}

fn open_backend(
    choice: BackendChoice,
    layout: &Layout,
    fleet: &agent_memory_core::runtime::store_manager::FleetPlan,
    file: &crate::config_file::FileConfig,
) -> Result<Arc<dyn Backend>, String> {
    match choice {
        BackendChoice::Memory => Ok(Arc::new(agent_memory_store_memory::MemoryBackend::new())),
        #[cfg(feature = "sqlite")]
        BackendChoice::Sqlite => {
            let mut cfg = agent_memory_store_sqlite::SqliteConfig::new(layout.root.clone());
            cfg.reader_pool = fleet.readers.max(1);
            crate::fleet::apply_durability_mode(&mut cfg, file)?;
            // The first 1 MiB of a store file holds its schema: ask the OS for it on open.
            cfg.prefetch = Some(agent_memory_store_sqlite::PrefetchHook(Arc::new(|p| {
                agent_memory_platform::fadvise_willneed(p, 1 << 20)
            })));
            cfg.anon_temp = Some(agent_memory_store_sqlite::AnonTempHook(Arc::new(
                agent_memory_platform::open_anonymous_temp,
            )));
            let backend = agent_memory_store_sqlite::SqliteBackend::open(cfg).map_err(|e| format!("opening the stores: {e}"))?;
            Ok(Arc::new(backend))
        }
        #[cfg(not(feature = "sqlite"))]
        BackendChoice::Sqlite => {
            let _ = (layout, fleet, file);
            Err("this build has no SQLite backend".into())
        }
    }
}

/// A server on the memory backend (tests, CI) keeps nothing, but the admin keys `init` wrote to
/// `<root>/registry.db` are how its tests administer it: they are copied into the memory registry.
fn seed_memory_credentials(backend: &dyn Backend, layout: &Layout) -> Result<(), String> {
    #[cfg(feature = "sqlite")]
    {
        use agent_memory_core::credentials::CredentialChange;
        use agent_memory_core::storage::{Registry, RegistryChange};
        if layout.registry_path().exists() {
            let disk = agent_memory_store_sqlite::SqliteRegistry::open(&layout.registry_path()).map_err(|e| format!("registry.db: {e}"))?;
            let snap = disk.credential_snapshot().map_err(|e| format!("registry.db: {e}"))?;
            backend
                .registry()
                .apply(RegistryChange::Credentials(vec![CredentialChange::Import(Box::new(snap))]))
                .map_err(|e| format!("registry.db: {e}"))?;
        }
    }
    #[cfg(not(feature = "sqlite"))]
    let _ = (backend, layout);
    Ok(())
}

#[cfg(feature = "embed")]
fn embed_config(file: &crate::config_file::FileConfig, model_dir: Option<PathBuf>) -> agent_memory_embed::EmbedConfig {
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
fn weight_quant(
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
fn with_deep_verifier(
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
pub(crate) fn load_embedder(dir: &std::path::Path) -> Result<Arc<dyn agent_memory_core::ports::Embedder>, String> {
    let cfg = agent_memory_embed::EmbedConfig {
        model_dir: Some(dir.to_path_buf()),
        ..Default::default()
    };
    let e = agent_memory_embed::GraniteEmbedder::load(&cfg).map_err(|e| format!("loading the model: {e}"))?;
    Ok(Arc::new(e))
}

/// An idle limit in minutes from `env`, else from the file's `key`. Zero keeps the model in memory.
#[cfg(feature = "embed")]
fn unload_after(file: &crate::config_file::FileConfig, env: &str, key: &str) -> Result<Option<std::time::Duration>, String> {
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
fn curator_threads(file: &crate::config_file::FileConfig) -> usize {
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

fn attach_curator(engine: Engine, file: &crate::config_file::FileConfig, models_dir: &std::path::Path) -> Result<Engine, String> {
    let _ = models_dir;
    let mode = file.str("curator.mode");
    match mode {
        Some("off") => Ok(engine),
        Some("command") => {
            let argv = file.strs("curator.command").unwrap_or_default();
            let timeout = std::time::Duration::from_secs(file.int("curator.timeout_s").unwrap_or(60) as u64);
            let curator = agent_memory_extract::CommandCurator::new(argv, timeout)?;
            Ok(engine.with_curator(Arc::new(curator)))
        }
        Some("local") | None => {
            #[cfg(feature = "embed")]
            {
                let cache = agent_memory_embed::cache::ModelCache::new(models_dir);
                let cached_curator = cache.preferred_curator_dir();
                let dir = file
                    .path("curator.model_dir")
                    .or_else(|| std::env::var_os(agent_memory_embed::curator::CURATOR_DIR_ENV).map(PathBuf::from))
                    .or(cached_curator)
                    .filter(|p| !p.as_os_str().is_empty());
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
                    return Ok(engine.with_curator(Arc::new(curator)));
                } else if mode == Some("local") {
                    return Err(
                        "curator.mode = \"local\" requires curator.model_dir, AGENT_MEMORY_CURATOR_DIR, or `agent-memoryd model install --name curator-0.5b-v3-q8 --from <dir|tar>`"
                            .into(),
                    );
                }
            }
            #[cfg(not(feature = "embed"))]
            if mode == Some("local") {
                return Err("curator.mode = \"local\" requires the embed feature".into());
            }
            Ok(engine)
        }
        Some(other) => Err(format!("curator.mode = {other:?}: expected off, local or command")),
    }
}

#[cfg(feature = "embed")]
fn missing_embedder_warning(model: &str) -> String {
    format!(
        "agent-memoryd: no embedding model is installed: Recall searches by words only and is much weaker (install {model} or pass --model-dir)"
    )
}

#[cfg(feature = "embed")]
fn missing_verifier_warning() -> String {
    format!(
        "agent-memoryd: no verifier is installed: Recall does not check its answers, and outdated facts are not found by meaning (install {})",
        agent_memory_embed::VERIFIER_V5_MULTILINGUAL.model
    )
}

/// Starts a server: lock, backend, engine, listeners. Errors are one line for the operator.
pub fn start(cfg: ServeConfig) -> Result<Running, String> {
    let layout = cfg.layout.clone();
    if !ServerIdentity::exists(&layout) {
        return Err(format!(
            "{} is not initialized; run: agentmemoryd init --data-root {}",
            layout.root.display(),
            layout.root.display()
        ));
    }
    agent_memory_platform::fs::ensure_private_dir(&layout.run_dir()).map_err(|e| format!("run directory: {e}"))?;
    let mut lock = InstanceLock::acquire(&layout.lock_path()).map_err(|e| match e {
        LockError::Held(info) if !info.is_empty() => format!("already serving at {info}"),
        LockError::Held(_) => "already serving".to_string(),
        LockError::Io(e) => format!("serve.lock: {e}"),
    })?;
    let settings = match cfg.settings.clone() {
        Some(s) => s,
        None => {
            let (settings, notes) = Settings::load_with_notes(&layout)?;
            for n in notes {
                eprintln!("agent-memoryd: {n}");
            }
            settings
        }
    };
    let identity = ServerIdentity::load(&layout)?;
    // Flag, then the file's `server.listen`, then the settings `init` wrote.
    let from_file = cfg.file.listeners()?;
    let unix_path = match (&cfg.unix_socket, &from_file) {
        (Some(over), _) => over.clone(),
        (None, Some((unix, _))) => unix.clone(),
        (None, None) => Some(settings.socket_path()),
    };
    let tls_wanted: Option<SocketAddr> = match (cfg.tls_listen, &from_file) {
        (Some(over), _) => over,
        (None, Some((_, tls))) => *tls,
        (None, None) => Some(
            settings
                .tls_listen
                .parse()
                .map_err(|_| format!("tls_listen {:?} is not host:port", settings.tls_listen))?,
        ),
    };
    let tls_bound = tls_wanted
        .map(|a| listener::bind_tls(a).map_err(|e| format!("cannot listen on {a}: {e}")))
        .transpose()?;
    let tls_addr = tls_bound.as_ref().map(|(_, a)| *a);

    // Storage §7.2: raise RLIMIT_NOFILE to its hard limit, lower `max_open` to the descriptors.
    let (fleet_plan, fleet_note) = crate::fleet::plan(
        cfg.file
            .int("stores.max_open")
            .map_or(EngineConfig::default().max_open_stores, |n| n as usize),
    )?;
    if let Some(note) = fleet_note {
        eprintln!("agent-memoryd: {note}");
    }
    let backend = open_backend(cfg.backend, &layout, &fleet_plan, &cfg.file)?;
    if cfg.backend == BackendChoice::Memory {
        seed_memory_credentials(backend.as_ref(), &layout)?;
    }
    let mut engine_cfg = EngineConfig {
        server_id: identity.server_id.clone(),
        rate_limits: cfg.rate_limits.unwrap_or_else(|| Some(Default::default())),
        backup_dir: Some(layout.root.join("backups")),
        max_open_stores: fleet_plan.max_open,
        ..EngineConfig::default()
    };
    cfg.file.apply_engine(&mut engine_cfg);
    if let Some(v) = cfg.file.bool("recall.verify_on_read") {
        engine_cfg.recall.verify_on_read = v;
    } else if let Ok(raw) = std::env::var("AGENT_MEMORY_VERIFY_ON_READ") {
        engine_cfg.recall.verify_on_read = !matches!(raw.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no");
    }
    if cfg.file.bool("recall.second_stage_check").is_none() {
        if let Ok(raw) = std::env::var("AGENT_MEMORY_SECOND_STAGE_CHECK") {
            engine_cfg.recall.second_stage_check = matches!(raw.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes");
        }
    }
    // P2 C1: `[worker] extractor = "command"` turns extraction jobs on and runs the built-in worker.
    let worker_plan = crate::extract_worker::plan(&cfg.file)?;
    engine_cfg.extract_jobs |= worker_plan.is_some();
    let models_dir = layout.root.join("models");
    #[allow(unused_mut)]
    let mut engine = Engine::open(engine_cfg, backend.clone(), cfg.clock.clone(), Arc::new(RandomIds::default()));
    // C4c: `[workspace] roots` lets `source read` and the built-in worker read `file:` and
    // `repo:` documents under those directories (and nowhere else).
    let workspace: Option<Arc<dyn agent_memory_core::workspace::Workspace>> = match cfg.file.strs("workspace.roots") {
        Some(dirs) if !dirs.is_empty() => Some(Arc::new(agent_memory_core::workspace::Roots::new(&dirs)?)),
        _ => None,
    };
    if let Some(ws) = &workspace {
        engine = engine.with_workspace(ws.clone());
    }
    #[cfg(feature = "embed")]
    let direct_embedder = if let Some(dir) = &cfg.model_dir {
        let ecfg = embed_config(&cfg.file, Some(dir.clone()));
        let e = Arc::new(agent_memory_embed::GraniteEmbedder::load(&ecfg).map_err(|e| format!("loading the model: {e}"))?);
        engine = engine.with_embedder(e.clone());
        Some(e)
    } else {
        None
    };
    #[cfg(feature = "embed")]
    let (models, managed_embedder) = match (&cfg.models, &cfg.model_dir) {
        (Some(mc), None) => {
            let managed = agent_memory_embed::managed::ManagedEmbedder::new(embed_config(&cfg.file, None));
            engine = engine.with_embedder(managed.clone());
            (
                Some(crate::model::ModelService::new(
                    layout.root.join("models"),
                    managed.clone(),
                    mc.clone(),
                )),
                Some(managed),
            )
        }
        _ => (None, None),
    };
    #[cfg(feature = "embed")]
    if direct_embedder.is_none() {
        match &models {
            Some(svc) => {
                if let Some(model) = svc.missing_manual_model() {
                    eprintln!("{}", missing_embedder_warning(model));
                }
            }
            None => eprintln!("{}", missing_embedder_warning(agent_memory_embed::GRANITE_R2.model)),
        }
    }
    #[cfg(feature = "embed")]
    if engine.recall_config().second_stage_check {
        let adapter_path = cfg
            .file
            .path("recall.second_stage_adapter")
            .or_else(|| std::env::var_os(agent_memory_embed::second_stage::SECOND_STAGE_ADAPTER_ENV).map(std::path::PathBuf::from))
            .filter(|p| !p.as_os_str().is_empty());
        if let Some(path) = adapter_path {
            let adapter = agent_memory_embed::second_stage::SecondStageAdapter::load_file(&path)
                .map_err(|e| format!("loading 2nd-stage adapter from {}: {e}", path.display()))?;
            let checker = if let Some(e) = &direct_embedder {
                Some(
                    agent_memory_embed::second_stage::GraniteSecondStage::from_embedder(e.clone(), adapter)
                        .map_err(|e| format!("binding 2nd-stage adapter {}: {e}", path.display()))?,
                )
            } else if let Some(m) = &managed_embedder {
                Some(
                    agent_memory_embed::second_stage::GraniteSecondStage::from_managed(m.clone(), adapter)
                        .map_err(|e| format!("binding 2nd-stage adapter {}: {e}", path.display()))?,
                )
            } else {
                eprintln!(
                    "agent-memoryd: recall.second_stage_check is enabled but no Granite embedder is configured; skipping 2nd-stage checker"
                );
                None
            };
            if let Some(c) = checker {
                engine = engine.with_second_stage(Arc::new(c));
            }
        } else {
            eprintln!("agent-memoryd: recall.second_stage_check is enabled without recall.second_stage_adapter; running Stage 1 only");
        }
    }
    #[cfg(feature = "embed")]
    let cache = agent_memory_embed::cache::ModelCache::new(&models_dir);
    #[cfg(feature = "embed")]
    if let Some(dir) = cfg
        .file
        .path("recall.verifier_model_dir")
        .or_else(|| std::env::var_os(agent_memory_embed::verifier::VERIFIER_DIR_ENV).map(std::path::PathBuf::from))
        .or_else(|| cache.preferred_verifier_dir())
        .filter(|p| !p.as_os_str().is_empty())
    {
        let threads = agent_memory_embed::read_threads();
        use agent_memory_embed::managed_verifier::{ManagedVerifier, DEFAULT_UNLOAD_AFTER, VERIFIER_UNLOAD_MINUTES_ENV};
        // Reads that verify need the model at once; background work can wait for it to load.
        let default = if engine.recall_config().verify_on_read {
            std::time::Duration::ZERO
        } else {
            DEFAULT_UNLOAD_AFTER
        };
        let idle = unload_after(&cfg.file, VERIFIER_UNLOAD_MINUTES_ENV, "recall.verifier_unload_after_minutes")?.unwrap_or(default);
        let quant = weight_quant(&cfg.file, "recall.verifier_quant", agent_memory_embed::WeightQuant::VERIFIER);
        let mut verifier = ManagedVerifier::open(dir.clone(), 160, threads, quant, idle)
            .map_err(|e| format!("loading semantic verifier from {}: {e}", dir.display()))?;
        // Only Recall reads again, so without `verify_on_read` there is nothing for it to do.
        if let Some(dir) = cfg
            .file
            .path("recall.deep_verifier_model_dir")
            .or_else(|| std::env::var_os(agent_memory_embed::deep::DEEP_VERIFIER_DIR_ENV).map(std::path::PathBuf::from))
            .or_else(|| cache.preferred_deep_verifier_dir())
            .filter(|p| !p.as_os_str().is_empty() && (cfg.model_dir.is_some() || cfg.models.is_some()))
            .filter(|_| engine.recall_config().verify_on_read)
        {
            if engine.second_stage().is_some() {
                eprintln!("agent-memoryd: recall.second_stage_check is on, so the deep verifier is not used");
            } else {
                verifier = with_deep_verifier(verifier, &cfg, &cache, dir, threads, idle)?;
            }
        }
        engine = engine.with_verifier(Arc::new(verifier));
    } else {
        eprintln!("{}", missing_verifier_warning());
    }
    engine = attach_curator(engine, &cfg.file, &models_dir)?;
    #[cfg(not(feature = "embed"))]
    if cfg.model_dir.is_some() {
        return Err("this build has no embedding model support (feature embed)".into());
    }
    let engine = Arc::new(engine);
    // Freed heap goes back to the OS after evictions (S-7: 559 MiB retained after closing 256 stores).
    engine.store_manager().set_trim_hook(Some(Arc::new(|| {
        agent_memory_platform::malloc_trim();
    })));
    let housekeeper = crate::fleet::Housekeeper::start(engine.clone(), Some(layout.root.clone()));
    agent_memory_platform::fs::ensure_private_dir(&layout.server_dir()).map_err(|e| format!("server directory: {e}"))?;
    let auth = Arc::new(Auth::open(
        backend.clone(),
        Some(&layout.server_dir()),
        cfg.clock.clone(),
        identity.server_id.clone(),
    )?);
    auth.set_ttls_minutes(
        cfg.file.int("auth.agent_token_minutes"),
        cfg.file.int("auth.admin_token_minutes"),
        cfg.file.int("auth.enrollment_minutes"),
    );

    let mut urls = Vec::new();
    if let Some(p) = &unix_path {
        urls.push(if *p == crate::layout::default_socket_path() {
            "unix:default".to_string()
        } else {
            format!("unix:{}", p.display())
        });
    }
    if let Some(a) = tls_addr {
        urls.push(format!("tls://{a}"));
    }
    let info = ServerInfo {
        server_id: identity.server_id.clone(),
        urls,
        pins: identity.pins(),
        name: format!("agent-memoryd/{}", env!("CARGO_PKG_VERSION")),
    };
    let gateway_engine = engine.clone();
    let background = Background::start(engine.clone());
    let extract_worker = worker_plan.map(|mut p| {
        if let crate::extract_worker::WorkerPlan::Command { workspace: ref mut ws, .. } = p {
            *ws = workspace.clone();
        }
        crate::extract_worker::ExtractWorker::start(engine.clone(), p, Some(background.clone()))
    });
    let review_worker = cfg.file.int("curator.rem_interval_minutes").filter(|m| *m > 0).map(|m| {
        let interval = std::time::Duration::from_secs(m as u64 * 60);
        crate::review_worker::ReviewWorker::start(engine.clone(), interval, background.clone())
    });
    let (tls_config, rotation) = identity.tls_rotation(layout.clone())?;
    // The environment's window (read by `tls_rotation`) wins over the file's.
    if std::env::var_os("AGENT_MEMORY_TLS_ROTATE_WINDOW_S").is_none() {
        if let Some(s) = cfg.file.int("server.tls_rotate_window_s") {
            rotation.set_window(std::time::Duration::from_secs(s as u64));
        }
    }
    let mut gateway = Gateway::new(engine, auth, info)
        .with_background(background.clone())
        .with_admin_dir(layout.root.clone())
        .with_tls(rotation);
    #[cfg(feature = "embed")]
    if let Some(svc) = &models {
        gateway = gateway.with_models(svc.clone());
        svc.start();
    }
    if let Some(d) = cfg.test_delay {
        gateway = gateway.with_test_delay(d);
    }
    // Round 37: `[dogfood] log = true` records the agents' memory use for `dogfood report`.
    if cfg.file.bool("dogfood.log") == Some(true) {
        let path = layout.root.join(crate::dogfood::FILE);
        let log = crate::dogfood::Log::open(&path, cfg.file.bool("dogfood.text") != Some(false))?;
        gateway = gateway.with_dogfood(Arc::new(log));
    }
    let gateway = Arc::new(gateway);
    let shared = Shared::new(gateway.clone(), cfg.limits.clone());

    let mut listeners = Vec::new();
    if let Some(p) = &unix_path {
        listeners.push(listener::unix(shared.clone(), p).map_err(|e| format!("cannot listen on {}: {e}", p.display()))?);
    }
    if let Some((bound, _)) = tls_bound {
        listeners.push(listener::tls(shared.clone(), bound, tls_config).map_err(|e| format!("tls listener: {e}"))?);
    }
    let mcp_http_cfg = match cfg.mcp_http {
        Some(c) => Some(c),
        None => crate::mcp_http::McpHttpConfig::from_file(&cfg.file)?,
    };
    let (mcp_http, mcp_http_addr, mcp_http_tls) = match mcp_http_cfg {
        Some(mcfg) => {
            let is_tls = mcfg.tls;
            let keys_path = crate::mcp_http::keys::store_path(&layout);
            let l = crate::mcp_http::start(gateway.clone(), mcfg, keys_path, &identity.current)?;
            let addr = l.local_addr();
            (Some(l), Some(addr), is_tls)
        }
        None => (None, None, false),
    };
    let inspect_cfg = match cfg.inspect_http {
        Some(c) => Some(c),
        None => crate::inspect_http::InspectHttpConfig::from_file(&cfg.file)?,
    };
    let inspect_http = match inspect_cfg {
        Some(icfg) => {
            let scheme = if icfg.http.tls { "https" } else { "http" };
            let keys = crate::mcp_http::keys::store_path(&layout);
            let l = crate::inspect_http::start(gateway.clone(), icfg, keys, &identity.current)?;
            let url = format!("{scheme}://{}/", l.local_addr());
            Some((l, url))
        }
        None => None,
    };
    let listening: Vec<String> = unix_path
        .iter()
        .map(|p| format!("unix:{}", p.display()))
        .chain(tls_addr.map(|a| format!("tls://{a}")))
        .chain(mcp_http_addr.map(|a| format!("{}://{a}/mcp", if mcp_http_tls { "https" } else { "http" })))
        .chain(inspect_http.iter().map(|(_, url)| url.clone()))
        .collect();
    let _ = lock.set_info(&listening.join(" "));
    Ok(Running {
        gateway,
        shared,
        unix_path,
        tls_addr,
        mcp_http_addr,
        mcp_http_tls,
        inspect_http,
        identity,
        listeners,
        mcp_http,
        background,
        engine: gateway_engine,
        housekeeper,
        extract_worker,
        review_worker,
        #[cfg(feature = "embed")]
        models,
        _lock: lock,
    })
}

impl Running {
    /// What this server listens on, one per line.
    pub fn listening(&self) -> Vec<String> {
        self.unix_path
            .iter()
            .map(|p| format!("unix:{}", p.display()))
            .chain(self.tls_addr.map(|a| format!("tls://{a}")))
            .chain(
                self.mcp_http_addr
                    .map(|a| format!("{}://{a}/mcp", if self.mcp_http_tls { "https" } else { "http" })),
            )
            .chain(self.inspect_http.iter().map(|(_, url)| url.clone()))
            .collect()
    }

    /// The inspector's address, when it is on.
    pub fn inspect_http_addr(&self) -> Option<SocketAddr> {
        self.inspect_http.as_ref().map(|(l, _)| l.local_addr())
    }

    /// Graceful shutdown: stop accepting, `GoAway{shutdown}` to every connection, let the
    /// in-flight calls finish (5 s at most), stop the background workers ([`WORKERS_GRACE`] at most),
    /// release the lock.
    pub fn shutdown(mut self) {
        if let Some(mut m) = self.mcp_http.take() {
            m.stop();
        }
        if let Some((mut l, _)) = self.inspect_http.take() {
            l.stop();
        }
        for l in &mut self.listeners {
            l.stop();
        }
        self.shared.shutdown();
        self.shared.timers.stop();
        let until = Instant::now() + WORKERS_GRACE;
        self.shared.pool.shutdown(until);
        self.housekeeper.stop();
        if let Some(w) = &self.extract_worker {
            w.stop(until);
        }
        if let Some(w) = &self.review_worker {
            w.stop(until);
        }
        #[cfg(feature = "embed")]
        if let Some(m) = &self.models {
            m.stop();
        }
        self.background.stop(until);
        // The workers are stopped, or wait for a model whose answer comes too late: release what they held and checkpoint every open store.
        let r = self.engine.shutdown();
        if r.leases_released > 0 {
            eprintln!("agent-memoryd: released {} job leases at shutdown", r.leases_released);
        }
    }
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

        let ver = missing_verifier_warning();
        assert!(ver.contains("no verifier is installed"), "{ver}");
        assert!(ver.contains("does not check its answers"), "{ver}");
        assert!(ver.contains(agent_memory_embed::VERIFIER_V5_MULTILINGUAL.model), "{ver}");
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
