//! The server's model manager (server and CLI §9.3, §9.4; interfaces §8.18; P1a-A5): the loader
//! thread that finds the model in the content-addressed cache or downloads it (`embedding.download
//! = "auto"`; `"manual"` never contacts the network), loads it, unloads it after 15 minutes without
//! embedding work, and the admin operations `model list|install|use|gc`.
//!
//! The server's own operations of this file are dispatched from `ops.rs` with one line each
//! (`handled`, `run`); everything else lives here.

use agent_memory_core::error::ApiError;
use agent_memory_proto::catalogue::MethodSpec;

use crate::gateway::Gateway;
use crate::ops::Done;

/// `embedding.download`: `auto` fetches a missing model at start, `manual` never touches the network
/// (`status` shows the install command).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadMode {
    Auto,
    Manual,
}

impl DownloadMode {
    pub fn parse(s: &str) -> Option<DownloadMode> {
        match s {
            "auto" => Some(DownloadMode::Auto),
            "manual" => Some(DownloadMode::Manual),
            _ => None,
        }
    }
}

/// What the server needs to manage the model.
#[derive(Debug, Clone)]
pub struct ModelsConfig {
    pub download: DownloadMode,
    /// `embedding.mirrors`; empty: the environment's `AGENT_MEMORY_MODEL_MIRROR`, else the upstream.
    pub mirrors: Vec<String>,
    /// Retry backoff of a failing download (5 s to 10 minutes; tests shorten it).
    pub backoff: (std::time::Duration, std::time::Duration),
    /// The model unloads after this long without embedding work (15 minutes; `0` = stay loaded).
    pub unload_after: std::time::Duration,
    /// How often the loader thread checks for idleness.
    pub tick: std::time::Duration,
}

impl Default for ModelsConfig {
    fn default() -> Self {
        Self {
            download: DownloadMode::Auto,
            mirrors: Vec::new(),
            backoff: (std::time::Duration::from_secs(5), std::time::Duration::from_secs(600)),
            unload_after: std::time::Duration::from_secs(15 * 60),
            tick: std::time::Duration::from_secs(30),
        }
    }
}

impl ModelsConfig {
    /// `AGENT_MEMORY_MODEL_DOWNLOAD=auto|manual` (SPEC: the settings file carries
    /// `embedding.download` once the access packages rewrite it) and the mirror variable.
    pub fn from_env() -> Result<ModelsConfig, String> {
        ModelsConfig::from_env_and_file(&crate::config_file::FileConfig::default())
    }

    /// The environment over the file (`[embedding]`) over the defaults: `download`, `mirrors`
    /// (`AGENT_MEMORY_MODEL_MIRROR` set means the file's list is not used) and `unload_after_minutes`.
    pub fn from_env_and_file(file: &crate::config_file::FileConfig) -> Result<ModelsConfig, String> {
        let mut c = ModelsConfig::default();
        if let Some(d) = file.str("embedding.download") {
            c.download = DownloadMode::parse(d).ok_or_else(|| format!("embedding.download {d:?}: expected auto or manual"))?;
        }
        if let Some(m) = file.strs("embedding.mirrors") {
            if std::env::var_os("AGENT_MEMORY_MODEL_MIRROR").is_none_or(|v| v.is_empty()) {
                c.mirrors = m;
            }
        }
        if let Some(n) = file.int("embedding.unload_after_minutes") {
            c.unload_after = std::time::Duration::from_secs(n as u64 * 60);
        }
        if let Ok(v) = std::env::var("AGENT_MEMORY_MODEL_DOWNLOAD") {
            c.download = DownloadMode::parse(&v).ok_or_else(|| format!("AGENT_MEMORY_MODEL_DOWNLOAD {v:?}: expected auto or manual"))?;
        }
        Ok(c)
    }
}

#[cfg(feature = "embed")]
pub use imp::*;

/// Whether this method is one of the model operations.
pub fn handled(spec: &MethodSpec) -> bool {
    cfg!(feature = "embed") && matches!(spec.name, "ModelList" | "ModelInstall" | "ModelUse" | "ModelGc")
}

#[cfg(not(feature = "embed"))]
pub fn run(_gw: &Gateway, _spec: &'static MethodSpec, _input: &[u8]) -> Result<Option<Done>, ApiError> {
    Ok(None)
}

#[cfg(feature = "embed")]
pub fn run(gw: &Gateway, spec: &'static MethodSpec, input: &[u8]) -> Result<Option<Done>, ApiError> {
    imp::run(gw, spec, input)
}

#[cfg(feature = "embed")]
mod imp {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;

    use agent_memory_core::error::ApiError;
    use agent_memory_embed::cache::{self, ModelCache, MODEL_LICENSE};
    use agent_memory_embed::download::{self, Options, Progress};
    use agent_memory_embed::managed::ManagedEmbedder;
    use agent_memory_embed::Manifest;
    use agent_memory_proto::catalogue::MethodSpec;
    use agent_memory_proto::v1::{
        ModelGcOutput, ModelInfo, ModelInstallInput, ModelInstallOutput, ModelListOutput, ModelUseInput, ModelUseOutput,
    };
    use prost::Message;

    use super::{DownloadMode, ModelsConfig};
    use crate::gateway::Gateway;
    use crate::ops::Done;

    #[derive(Default)]
    struct Status {
        /// A download is running or retrying.
        fetching: bool,
        /// The reason the last attempt failed, while it keeps retrying.
        last_error: Option<String>,
    }

    /// The loader thread and the state the operations read.
    pub struct ModelService {
        cache: ModelCache,
        embedder: Arc<ManagedEmbedder>,
        cfg: ModelsConfig,
        status: Mutex<Status>,
        cancel: AtomicBool,
        threads: Mutex<Vec<JoinHandle<()>>>,
    }

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|e| e.into_inner())
    }

    impl ModelService {
        pub fn new(models_dir: PathBuf, embedder: Arc<ManagedEmbedder>, cfg: ModelsConfig) -> Arc<ModelService> {
            Arc::new(ModelService {
                cache: ModelCache::new(models_dir),
                embedder,
                cfg,
                status: Mutex::new(Status::default()),
                cancel: AtomicBool::new(false),
                threads: Mutex::new(Vec::new()),
            })
        }

        /// The weights are in memory now (not unloaded for idleness).
        pub fn is_loaded(&self) -> bool {
            self.embedder.is_loaded()
        }

        /// How many times the model has been loaded (a reload counts).
        pub fn loads(&self) -> u64 {
            self.embedder.loads()
        }

        pub fn cache(&self) -> &ModelCache {
            &self.cache
        }

        /// The manifest in use: the one `model use` selected, else the default.
        fn manifest(&self) -> &'static Manifest {
            self.cache
                .active()
                .and_then(|n| cache::manifest_by_name(&n))
                .unwrap_or(cache::manifests()[0])
        }

        fn options(&self, mirror: Option<&str>) -> Options {
            let mut o = Options::default();
            if let Some(m) = mirror {
                o.mirrors = vec![m.trim_end_matches('/').to_string()];
            } else if !self.cfg.mirrors.is_empty() {
                o.mirrors = self.cfg.mirrors.clone();
            }
            o.backoff = self.cfg.backoff;
            o
        }

        /// Starts the loader thread: load from the cache, else download (auto) or wait for an
        /// install (manual); then unload when idle.
        pub fn start(self: &Arc<Self>) {
            let me = self.clone();
            let t = std::thread::Builder::new()
                .name("model-loader".into())
                .spawn(move || {
                    let m = me.manifest();
                    if me.cache.is_installed(m) {
                        me.load();
                    } else if me.cfg.download == DownloadMode::Auto {
                        me.fetch(me.options(None));
                    } else {
                        me.embedder.set_missing();
                    }
                    while !me.cancel.load(Ordering::Relaxed) {
                        let mut left = me.cfg.tick;
                        while !left.is_zero() && !me.cancel.load(Ordering::Relaxed) {
                            let step = left.min(std::time::Duration::from_millis(50));
                            std::thread::sleep(step);
                            left -= step;
                        }
                        if !me.cfg.unload_after.is_zero() {
                            me.embedder.unload_if_idle(me.cfg.unload_after);
                        }
                    }
                })
                .ok();
            if let Some(t) = t {
                lock(&self.threads).push(t);
            }
        }

        fn load(&self) {
            if let Err(e) = self.embedder.load_from_cache(&self.cache) {
                lock(&self.status).last_error = Some(e.0);
            }
        }

        /// Downloads and loads, retrying with backoff until it works or the service stops. The
        /// embedder reports `Downloading` meanwhile and the server stays degraded.
        fn fetch(&self, opts: Options) {
            {
                let mut s = lock(&self.status);
                if s.fetching {
                    return;
                }
                s.fetching = true;
            }
            let m = self.manifest();
            self.embedder
                .set_downloading(self.cache.partial_bytes(m), m.files.iter().map(|f| f.size).sum());
            let r = download::download(
                m,
                &self.cache,
                &opts,
                &mut |p: &Progress| {
                    self.embedder.set_downloading(p.done, p.total);
                    lock(&self.status).last_error = p.retrying.clone();
                },
                &self.cancel,
            );
            lock(&self.status).fetching = false;
            match r {
                Ok(_) => {
                    lock(&self.status).last_error = None;
                    self.load();
                }
                Err(e) => {
                    self.embedder.set_missing();
                    lock(&self.status).last_error = Some(e.to_string());
                }
            }
        }

        /// Starts a download in the background (`model install` without `--from`).
        pub fn request_download(self: &Arc<Self>, mirror: Option<String>) {
            if lock(&self.status).fetching {
                return;
            }
            let me = self.clone();
            let t = std::thread::Builder::new()
                .name("model-download".into())
                .spawn(move || me.fetch(me.options(mirror.as_deref())))
                .ok();
            if let Some(t) = t {
                lock(&self.threads).push(t);
            }
        }

        /// Installs `manifest` from a directory or a tar archive, verifies, and reloads if active embedder.
        pub fn install_manifest_from(&self, m: &'static Manifest, src: &Path) -> Result<(), ApiError> {
            self.cache
                .install_from(m, src, &mut |_, _| {})
                .map_err(|e| ApiError::invalid("from", e.to_string()))?;
            if self.manifest().model == m.model {
                self.load();
            }
            Ok(())
        }

        pub fn stop(&self) {
            self.cancel.store(true, Ordering::Relaxed);
            let ts: Vec<_> = lock(&self.threads).drain(..).collect();
            for t in ts {
                let _ = t.join();
            }
        }

        fn info(&self, m: &'static Manifest) -> ModelInfo {
            let total: u64 = m.files.iter().map(|f| f.size).sum();
            let active = self.manifest().model == m.model;
            let installed = self.cache.is_installed(m);
            let (state, done) = if active {
                let line = self.embedder.status_line();
                let line = if installed && line == "missing" {
                    "installed".to_string()
                } else {
                    line
                };
                let err = lock(&self.status).last_error.clone();
                let line = match (line.as_str(), err) {
                    ("missing", Some(e)) => format!("failed: {e}"),
                    (_, Some(e)) if line.starts_with("downloading") => format!("{line} (retrying: {e})"),
                    _ => line,
                };
                let done = if installed { total } else { self.cache.partial_bytes(m) };
                (line, done)
            } else if installed {
                ("installed".to_string(), total)
            } else {
                ("missing".to_string(), 0)
            };
            ModelInfo {
                name: m.model.into(),
                weights_hash: cache::cache_id(m).into(),
                dims: m.dims,
                state,
                licence: format!(
                    "Apache-2.0 ({} bytes of LICENSE and our NOTICE ship with agent-memoryd)",
                    MODEL_LICENSE.len()
                ),
                bytes_total: total,
                bytes_done: done,
            }
        }
    }

    fn done<M: Message>(m: &M, text: String) -> Result<Option<Done>, ApiError> {
        Ok(Some(Done {
            data: m.encode_to_vec(),
            text,
            meta: None,
        }))
    }

    fn service(gw: &Gateway) -> Result<&Arc<ModelService>, ApiError> {
        gw.models
            .as_ref()
            .ok_or_else(|| ApiError::unsupported("this server manages no embedding model (start it without --model-dir)"))
    }

    fn line(i: &ModelInfo) -> String {
        format!(
            "{}  {}  {} dims  {}  {} / {} bytes",
            i.name,
            &i.weights_hash[..12.min(i.weights_hash.len())],
            i.dims,
            i.state,
            i.bytes_done,
            i.bytes_total
        )
    }

    pub fn run(gw: &Gateway, spec: &'static MethodSpec, input: &[u8]) -> Result<Option<Done>, ApiError> {
        let svc = service(gw)?;
        let bad = |_| ApiError::invalid("input", "the input does not decode");
        match spec.name {
            "ModelList" => {
                let models: Vec<ModelInfo> = cache::manifests()
                    .iter()
                    .chain(cache::auxiliary_manifests().iter())
                    .map(|m| svc.info(m))
                    .collect();
                let mut text = models.iter().map(line).collect::<Vec<_>>().join("\n");
                text.push_str("\nLICENSE (Apache-2.0) and NOTICE ship with agent-memoryd");
                done(&ModelListOutput { models }, text)
            }
            "ModelInstall" => {
                let i = ModelInstallInput::decode(input).map_err(bad)?;
                let target = match i.name.as_deref() {
                    Some(name) => cache::installable_manifest(name).ok_or_else(|| ApiError::not_found(format!("no model named {name}")))?,
                    None => svc.manifest(),
                };
                match i.from.as_deref() {
                    Some(src) => svc.install_manifest_from(target, Path::new(src))?,
                    None => {
                        if cache::manifest_by_name(target.model).is_none() {
                            return Err(ApiError::invalid(
                                "from",
                                format!(
                                    "{} requires --from <dir|tar> (or package via tools/package-models.sh)",
                                    target.model
                                ),
                            ));
                        }
                        svc.request_download(i.mirror.clone());
                    }
                }
                let info = svc.info(target);
                done(&ModelInstallOutput { model: Some(info.clone()) }, line(&info))
            }
            "ModelUse" => {
                let i = ModelUseInput::decode(input).map_err(bad)?;
                let m = cache::manifest_by_name(&i.name).ok_or_else(|| ApiError::not_found(format!("no model named {}", i.name)))?;
                if !svc.cache.is_installed(m) {
                    return Err(ApiError::conflict(format!("{} is not installed: run model install first", m.model)));
                }
                svc.cache.set_active(m.model).map_err(|e| ApiError::internal(e.to_string()))?;
                // SPEC: spaces and re-embedding (§9.4) are P1b's `reembed`; no agent is queued here.
                let info = svc.info(m);
                done(
                    &ModelUseOutput {
                        model: Some(info.clone()),
                        agents_queued: 0,
                    },
                    line(&info),
                )
            }
            "ModelGc" => {
                // SPEC: "no store references" needs the stores' embedding spaces (P1b); until then
                // the active model and the loaded one are kept and everything else goes.
                let mut keep = vec![cache::cache_id(svc.manifest()).to_string()];
                // The cross-encoders of recall §3.7 and v2 System-1/System-2 models stay too.
                keep.extend(
                    [
                        &agent_memory_embed::RERANK_FAST,
                        &agent_memory_embed::RERANK_BEST,
                        &agent_memory_embed::VERIFIER_V4_5_MULTILINGUAL,
                        &agent_memory_embed::VERIFIER_V4_4_MULTILINGUAL,
                        &agent_memory_embed::VERIFIER_V4_1_MULTILINGUAL,
                        &agent_memory_embed::VERIFIER_V4_MULTILINGUAL,
                        &agent_memory_embed::VERIFIER_V5,
                        &agent_memory_embed::VERIFIER_V4_3,
                        &agent_memory_embed::VERIFIER_V4_2,
                        &agent_memory_embed::VERIFIER_V4,
                        &agent_memory_embed::VERIFIER_V3,
                        &agent_memory_embed::VERIFIER_TINY_V3,
                        &agent_memory_embed::CURATOR_0_5B_V3_Q8,
                        &agent_memory_embed::CURATOR_0_5B_V2_Q8,
                    ]
                    .map(|m| cache::cache_id(m).to_string()),
                );
                let rep = svc.cache.gc(&keep);
                done(
                    &ModelGcOutput {
                        removed: rep.removed.len() as u32,
                    },
                    format!("removed {} cache directories, {} bytes", rep.removed.len(), rep.bytes),
                )
            }
            _ => Ok(None),
        }
    }
}
