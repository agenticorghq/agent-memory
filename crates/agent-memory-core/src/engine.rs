//! `Engine::open` and `Engine::handle`, the dispatcher entry (plan §2.1).

use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use crate::dispatch::{self, Caller, Reply};
use crate::pipeline::PipelineState;
use crate::ports::{Clock, Embedder, EmbedderState, IdSource, MemoryCurator, SecondStageChecker, Verifier};
use crate::runtime::codes::Codes;
use crate::runtime::commit_pool::CommitPool;
use crate::runtime::lanes::{LaneStats, Lanes};
use crate::runtime::store_manager::StoreManager;
use crate::storage::{AgentId, Backend, Millis};

/// Engine settings (architecture §12 defaults).
#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// Open store handles kept by the store manager (storage §7.2).
    pub max_open_stores: usize,
    /// Writer-lane queue bound: beyond it writes answer `busy` (storage §7.3).
    pub lane_queue: usize,
    /// Operations per group commit.
    pub lane_batch: usize,
    /// The always-rules budget in estimated tokens (recall §8).
    pub rules_always_max_tokens: u32,
    /// Run an agent's pending stage jobs right after each call, unless paused (a stand-in for
    /// the background workers; off by default: the bench drains explicitly).
    pub inline_pipeline: bool,
    /// The server's id, written into agent identity files (access §3).
    pub server_id: String,
    /// Threads of the commit pool that runs durable commits off the lane threads (storage §7.3,
    /// design A: up to 64).
    pub commit_threads: usize,
    /// The lexical shape (`search.frequent_term_*`, storage §10.3).
    pub lexical: crate::read::lexical::LexConfig,
    /// Recall's fusion weights and RRF `k` (recall §3.2, calibrated by evaluation §4.2).
    pub fusion: crate::read::recall::rank::FusionConfig,
    /// Enqueue an extraction job for every captured episode (ingestion §4: "when a worker is
    /// configured"). Off by default: a store without a worker would only collect jobs.
    pub extract_jobs: bool,
    /// C5: the summed salience of unreflected consolidated memories that queues a background
    /// reflection (ingestion §8; with `extract_jobs` only, since a worker runs it).
    pub reflection_threshold: f32,
    /// C5b: memories replayed per sleep cycle (model §5, the top 20 by `S × recency`); 0 turns
    /// replay off.
    pub replay_batch: usize,
    /// The agent's purpose as the extraction prompt shows it (ingestion §7.2); the self-model
    /// that would supply it is not built yet.
    pub extraction_purpose: String,
    /// Optional answer-quality levers of `recall` (improvement cycle I1). Off by default except the
    /// advice weight (round 25): an advice request ranks with twice the vector weight, which I1
    /// measured on LongMemEval as preference turn NDCG@10 0.629 to 0.680 (fit) and 0.505 to 0.569
    /// (confirm) with no other question type changed.
    pub tuning: crate::read::recall::tuning::RecallTuning,
    /// Date an extracted event by the date its text names when the model left it on the episode's
    /// day (validator V10, improvement cycle I3). On by default; off reproduces I2.
    pub date_events: bool,
    /// Supersede extracted claims of a single-valued predicate across episodes at the link stage
    /// (I3). On by default; off reproduces I2 for extracted memories.
    pub supersede_extracted: bool,
    /// Index a gist of two sentences or more under a second vector too, of the text after its
    /// first sentence (the aside key, recall §3.1, round 31). On by default.
    pub aside_keys: bool,
    /// Token-bucket limits on agent writes (ingestion §3.5); `None`: unlimited (the engine
    /// default, so traces and benches run unthrottled; the server sets the defaults).
    pub rate_limits: Option<crate::runtime::ratelimit::RateConfig>,
    /// Recall's deadline, fusion reserve and query cap (`[recall]`, recall §3.5).
    pub recall: crate::config::RecallConfig,
    /// Where `maintain backup` writes its copies (`<data root>/backups`); `None`: no backups.
    pub backup_dir: Option<std::path::PathBuf>,
    /// A note section's limit in estimated tokens (`limits.notes_max_tokens`, architecture §12).
    pub notes_max_tokens: u32,
    /// The pipeline back-pressure thresholds (ingestion §3.5).
    pub backpressure: crate::runtime::backpressure::Thresholds,
    /// Whether background `Consolidate` automatically invokes the configured [`MemoryCurator`]
    /// on every eligible `Remember` write (default `false`: background `Consolidate` runs fast
    /// non-destructive System-1 `Verifier` linking, while the generative `MemoryCurator` runs on
    /// explicit `reconcile_observation` / episode curation to avoid false supersessions on raw
    /// writes). Set `true` (or `[curator] auto_curate_writes = true`) to enable autonomous
    /// post-write curator reconciliation inside `Consolidate`.
    pub auto_curate_writes: bool,
    /// Whether a fact that an agent stores with `Remember` is put to the curator too, to see which older facts it
    /// ends without repeating them ("he left the bakery"). What a conversation taught always is. Default `false`:
    /// each save would load the curator's model and take it one to three seconds of processor time.
    /// `auto_curate_writes` includes it. Off, only one that surely disagrees with another memory is.
    pub check_saved_facts: bool,
    /// Pipeline threads that may embed at once (`embedding.background_threads`, ingestion §3.3).
    pub embed_background_threads: usize,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            max_open_stores: 256,
            lane_queue: 4096,
            lane_batch: 64,
            rules_always_max_tokens: 600,
            inline_pipeline: false,
            server_id: "local".into(),
            commit_threads: 64,
            lexical: Default::default(),
            fusion: Default::default(),
            tuning: crate::read::recall::tuning::RecallTuning {
                advice: crate::read::recall::tuning::AdviceTuning {
                    vector_scale: 2.0,
                    lexical_scale: 1.0,
                },
                // Round 47 (AM-ADR-132): a memory dated inside a window the question names ("four
                // weeks ago", "last Saturday") gets up to twice its fused score.
                temporal: crate::read::recall::tuning::TemporalTuning { window: 1.0, order: 0.0 },
                // Round 47 (AM-ADR-131): a call of more than 50 memories reads the vector list up to
                // 200 deep, as a tail and a second vector share at 0.67 of its weight.
                vector_depth: 200,
                vector_extra: 0.67,
                ..Default::default()
            },
            date_events: true,
            supersede_extracted: true,
            aside_keys: true,
            rate_limits: None,
            recall: Default::default(),
            backup_dir: None,
            notes_max_tokens: 1200,
            backpressure: Default::default(),
            auto_curate_writes: false,
            check_saved_facts: false,
            embed_background_threads: 1,
            extract_jobs: false,
            reflection_threshold: 5.0,
            replay_batch: crate::pipeline::replay::BATCH,
            extraction_purpose: "Remember what the people it talks to say about themselves, their lives, plans, preferences and the things they ask for, so later conversations can build on it.".into(),
        }
    }
}

/// The query-embedding cache: `(agent, space and cut key)` to vector.
pub(crate) type QueryVectors = Arc<Mutex<crate::runtime::query_pool::QueryCache>>;

/// An optional model that is not installed: the server still runs without it, and `status` says
/// what is missing and what that means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingModel {
    /// Model role (`"curator"`, `"verifier"`).
    pub role: &'static str,
    /// Degraded capability token reported in `StatusOutput.degraded`.
    pub degraded: &'static str,
    /// Plain-English explanation matching the start-up log warning.
    pub message: String,
}

/// The agent-memory engine: synchronous; callers may share it across threads.
pub struct Engine {
    pub(crate) cfg: EngineConfig,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) ids: Arc<dyn IdSource>,
    pub(crate) stores: StoreManager,
    pub(crate) lanes: Lanes,
    pub(crate) pipeline: PipelineState,
    pub(crate) rates: Option<crate::runtime::ratelimit::RateLimits>,
    pub(crate) embed_gate: crate::runtime::workers::Gate,
    /// Query embeddings run here (2 threads), never behind the pipeline's batches.
    pub(crate) query_pool: Arc<crate::runtime::query_pool::QueryPool>,
    /// Bench only: other recall settings than the configuration's.
    recall_override: Mutex<Option<crate::config::RecallConfig>>,
    /// The latency harness's per-branch timing of the last recall (`set_recall_trace`).
    recall_trace_on: std::sync::atomic::AtomicBool,
    last_recall_trace: Mutex<Option<crate::read::recall::trace::RecallTrace>>,
    /// Test only: hold the lexical generator this long (recall deadline tests).
    #[cfg(feature = "testkit")]
    recall_delay: Mutex<Option<std::time::Duration>>,
    scheduler: Arc<crate::runtime::scheduler::Scheduler>,
    pub(crate) embedder: Option<Arc<dyn Embedder>>,
    /// Local neural semantic verifier (read path, replaces rule-based English verifiers).
    pub(crate) verifier: Option<Arc<dyn Verifier>>,
    /// Optional deeper second-stage answerability checker (T-A678, opt-in via `[recall]`).
    pub(crate) second_stage: Option<Arc<dyn SecondStageChecker>>,
    /// Background self-maintaining memory curator (write/sleep reconciliation).
    pub(crate) curator: Option<Arc<dyn MemoryCurator>>,
    /// Optional models not installed at start-up (reported in `status`).
    pub(crate) missing_models: Vec<MissingModel>,
    /// C4c: where `source read` fetches `file:` and `repo:` documents itself.
    pub(crate) workspace: Option<Arc<dyn crate::workspace::Workspace>>,
    pub(crate) codes: Codes,
    /// Query embeddings per store (storage §11): `(agent, space and blake3 of the text)`.
    pub(crate) query_vectors: QueryVectors,
    /// Only stable agent-wide candidates. Never retain a profile, task or delivered brief.
    pub(crate) brief_cache: crate::read::brief::Cache,
    /// Bounded cache for immutable zero-LLM episode/session sketches (keyed by privacy epoch).
    pub(crate) sketch_cache: crate::read::sketch::SketchCache,
    /// What was deleted for good within the last hour, taken out of what is captured meanwhile.
    pub(crate) recently_deleted: crate::write::recent::Recent,
    /// The sessions that already had their first `context` call (the primer, interfaces §8.8).
    pub(crate) context_sessions: Mutex<std::collections::HashSet<(String, String)>>,
    /// Weak seeds: the entities each session's recent calls touched (recall §2.3).
    pub(crate) focus: crate::read::recall::focus::Focus,
    /// Exposures, use events and `recalled` events of reads, waiting to be written (ingestion §3.8).
    pub(crate) side_effects: crate::runtime::side_effects::SideEffects,
    /// Privacy-safe runtime metrics exposed via `StatusOutput.metrics` (zero raw memory text).
    pub(crate) telemetry: crate::runtime::telemetry::Telemetry,
    /// Recall's generators (all, except in the bench's S3 ablations).
    generators: AtomicU8,
    /// Bench only: another lexical shape (the unwindowed shape the frequent-term rule is gated
    /// against, or the 2 % rule without its floor).
    lexical_override: Mutex<Option<crate::read::lexical::LexConfig>>,
    /// Bench only: other fusion weights (the calibration sweep of evaluation §4.2).
    fusion_override: Mutex<Option<crate::read::recall::rank::FusionConfig>>,
    /// Bench only: other recall levers (the I1 ablations).
    tuning_override: Mutex<Option<crate::read::recall::tuning::RecallTuning>>,
    op_seq: AtomicU64,
}

impl Engine {
    /// Opens an engine over a backend, with the clock and id source it will use for everything.
    pub fn open(cfg: EngineConfig, backend: Arc<dyn Backend>, clock: Arc<dyn Clock>, ids: Arc<dyn IdSource>) -> Engine {
        let stores = StoreManager::new(backend, cfg.max_open_stores);
        let pool = Arc::new(CommitPool::new(cfg.commit_threads));
        let lanes = Lanes::new(cfg.lane_queue, cfg.lane_batch, pool);
        let rates = cfg.rate_limits.map(crate::runtime::ratelimit::RateLimits::new);
        let embed_gate = crate::runtime::workers::Gate::new(cfg.embed_background_threads);
        let scheduler = Arc::new(crate::runtime::scheduler::Scheduler::new(clock.clone()));
        Engine {
            cfg,
            clock,
            ids,
            stores,
            lanes,
            pipeline: PipelineState::default(),
            rates,
            embed_gate,
            query_pool: Arc::new(crate::runtime::query_pool::QueryPool::new(2)),
            recall_override: Mutex::new(None),
            recall_trace_on: std::sync::atomic::AtomicBool::new(false),
            last_recall_trace: Mutex::new(None),
            #[cfg(feature = "testkit")]
            recall_delay: Mutex::new(None),
            scheduler,
            embedder: None,
            verifier: None,
            second_stage: None,
            curator: None,
            missing_models: Vec::new(),
            workspace: None,
            codes: Codes::default(),
            query_vectors: Arc::new(Mutex::new(Default::default())),
            brief_cache: Default::default(),
            sketch_cache: Default::default(),
            recently_deleted: Default::default(),
            context_sessions: Mutex::new(Default::default()),
            focus: Default::default(),
            side_effects: Default::default(),
            telemetry: Default::default(),
            generators: AtomicU8::new(crate::read::recall::Generators::ALL.bits()),
            lexical_override: Mutex::new(None),
            fusion_override: Mutex::new(None),
            tuning_override: Mutex::new(None),
            op_seq: AtomicU64::new(0),
        }
    }

    /// Sets the embedder (the encode stage and vector search); without one, memories are encoded
    /// without vectors and flagged for `reembed`, and vector search is unavailable.
    pub fn with_embedder(mut self, embedder: Arc<dyn Embedder>) -> Engine {
        self.embedder = Some(embedder);
        self
    }

    /// Sets the workspace (C4c): `source read` of a `file:` or `repo:` URI without a manifest reads
    /// the document through it and registers the sections itself.
    pub fn with_workspace(mut self, workspace: Arc<dyn crate::workspace::Workspace>) -> Engine {
        self.workspace = Some(workspace);
        self
    }

    /// The workspace, if one is configured.
    pub fn workspace(&self) -> Option<&Arc<dyn crate::workspace::Workspace>> {
        self.workspace.as_ref()
    }

    /// Sets the local neural semantic verifier for Recall support/conflict/abstention decisions.
    pub fn with_verifier(mut self, verifier: Arc<dyn Verifier>) -> Engine {
        self.verifier = Some(verifier);
        self
    }

    /// The neural semantic verifier, if one is configured.
    pub fn verifier(&self) -> Option<&Arc<dyn Verifier>> {
        self.verifier.as_ref()
    }

    /// Sets the optional deeper second-stage answerability checker (T-A678).
    pub fn with_second_stage(mut self, checker: Arc<dyn SecondStageChecker>) -> Engine {
        self.second_stage = Some(checker);
        self
    }

    /// The second-stage answerability checker, if one is configured.
    pub fn second_stage(&self) -> Option<&Arc<dyn SecondStageChecker>> {
        self.second_stage.as_ref()
    }

    /// Sets the background self-maintaining memory curator for write-time reconciliation.
    pub fn with_curator(mut self, curator: Arc<dyn MemoryCurator>) -> Engine {
        self.curator = Some(curator);
        self
    }

    /// Records an optional model that was not installed at start-up so `status` reports it.
    pub fn with_missing_model(mut self, model: MissingModel) -> Engine {
        self.missing_models.push(model);
        self
    }

    /// Optional models not installed at start-up.
    pub fn missing_models(&self) -> &[MissingModel] {
        &self.missing_models
    }

    /// Frees the verifier and the curator if either sat idle past its limit. True when one did.
    pub fn unload_idle_models(&self) -> bool {
        let verifier = self.verifier().is_some_and(|v| v.unload_if_idle());
        let curator = self.curator().is_some_and(|c| c.unload_if_idle());
        verifier || curator
    }

    /// The state of each model. A change means one was loaded or unloaded since the last look.
    pub fn model_states(&self) -> [&'static str; 3] {
        [
            match self.embedder().map(|e| e.state()) {
                None => "none",
                Some(EmbedderState::Ready) => "ready",
                Some(_) => "not_loaded",
            },
            self.verifier().map_or("none", |v| v.state()),
            self.curator().map_or("none", |c| c.state()),
        ]
    }

    /// The background memory curator, if one is configured.
    pub fn curator(&self) -> Option<&Arc<dyn MemoryCurator>> {
        self.curator.as_ref()
    }

    /// The embedder, if one is configured.
    pub fn embedder(&self) -> Option<&Arc<dyn Embedder>> {
        self.embedder.as_ref()
    }

    /// The scheduler of periodic work (the server drives it; tests call `run_due` on the
    /// virtual clock).
    pub fn scheduler(&self) -> &Arc<crate::runtime::scheduler::Scheduler> {
        &self.scheduler
    }

    /// The resident code indexes (vector search, storage §10.3).
    pub fn codes(&self) -> &Codes {
        &self.codes
    }

    /// Privacy-safe per-verb, recall-quality, and curator telemetry.
    pub fn telemetry(&self) -> &crate::runtime::telemetry::Telemetry {
        &self.telemetry
    }

    /// Handles one call: `method` is the rpc name or its full path, `request` the encoded
    /// `XRequest`. Every call gets exactly one reply.
    pub fn handle(&self, caller: &Caller, method: &str, request: &[u8]) -> Reply {
        let reply = dispatch::handle(self, caller, method, request);
        if self.cfg.inline_pipeline {
            if let Ok(req) = <dispatch::reply::RawRequest as prost::Message>::decode(request) {
                let agent = req.meta.map(|m| m.agent).filter(|a| !a.is_empty()).or_else(|| caller.agent.clone());
                if let Some(agent) = agent {
                    let _ = crate::pipeline::run_pending(self, &agent, false);
                }
            }
        }
        reply
    }

    /// Handles a call whose request is AMP-JSON (`Call.json_request`, the HTTP/JSON API). Input
    /// that does not decode answers `invalid_input` naming the field.
    #[cfg(feature = "json")]
    pub fn handle_json(&self, caller: &Caller, method: &str, json: &str) -> Reply {
        use agent_memory_proto::json;
        let Some(spec) = agent_memory_proto::catalogue::by_method(method) else {
            return self.handle(caller, method, &[]);
        };
        let value: Result<serde_json::Value, _> = serde_json::from_str(json);
        let decoded = match value {
            Ok(v) => json::decode(spec.request, &v),
            Err(_) => Err(json::JsonError {
                field: None,
                message: "the request is not JSON".into(),
            }),
        };
        match decoded {
            Ok(bytes) => self.handle(caller, method, &bytes),
            Err(e) => {
                // Paths are relative to the input; metadata paths keep `meta.` (interfaces §5).
                let field = e.field.map(|f| f.strip_prefix("input.").map(str::to_string).unwrap_or(f));
                let mut err = crate::error::ApiError::invalid(field.clone().unwrap_or_else(|| "input".into()), e.message);
                err.field = field;
                let meta = agent_memory_proto::v1::ResponseMeta {
                    status: agent_memory_proto::v1::ResponseStatus::Completed as i32,
                    operation_id: self.next_operation_id(),
                    ..Default::default()
                };
                dispatch::reply::build(Some(spec), meta, Some(err.to_wire()), None, None)
            }
        }
    }

    /// Bench and tests only: hold recall's lexical generator for this long (`None`: no delay).
    #[cfg(feature = "testkit")]
    pub fn set_recall_delay(&self, d: Option<std::time::Duration>) {
        if let Ok(mut x) = self.recall_delay.lock() {
            *x = d;
        }
    }

    /// The recall settings in force (the configuration, or the bench's override), clamped.
    pub fn recall_config(&self) -> crate::config::RecallConfig {
        self.recall_override
            .lock()
            .ok()
            .and_then(|o| *o)
            .unwrap_or(self.cfg.recall)
            .clamped()
    }

    /// Bench only: runs `recall` with other settings (`None`: the configured ones), so one run
    /// compares variants under the same load.
    #[cfg(feature = "testkit")]
    pub fn set_recall_config(&self, c: Option<crate::config::RecallConfig>) {
        if let Ok(mut o) = self.recall_override.lock() {
            *o = c;
        }
    }

    /// Turns the per-branch timing of `recall` on or off (the latency harness; no answer changes).
    pub fn set_recall_trace(&self, on: bool) {
        self.recall_trace_on.store(on, std::sync::atomic::Ordering::SeqCst);
    }

    pub(crate) fn recall_trace_on(&self) -> bool {
        self.recall_trace_on.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn put_recall_trace(&self, t: crate::read::recall::trace::RecallTrace) {
        if let Ok(mut x) = self.last_recall_trace.lock() {
            *x = Some(t);
        }
    }

    /// The timing of the last recall since the previous call (with the trace on).
    pub fn take_recall_trace(&self) -> Option<crate::read::recall::trace::RecallTrace> {
        self.last_recall_trace.lock().ok().and_then(|mut x| x.take())
    }

    /// The test delay of the lexical generator, if any.
    pub(crate) fn recall_delay(&self) -> Option<std::time::Duration> {
        #[cfg(feature = "testkit")]
        {
            self.recall_delay.lock().ok().and_then(|d| *d)
        }
        #[cfg(not(feature = "testkit"))]
        {
            None
        }
    }

    /// The generators `recall` runs.
    pub fn recall_generators(&self) -> crate::read::recall::Generators {
        crate::read::recall::Generators::from_bits(self.generators.load(Ordering::SeqCst))
    }

    /// Bench only: runs `recall` with these generators (the S3 ablations, evaluation §4).
    #[cfg(feature = "testkit")]
    pub fn set_recall_generators(&self, g: crate::read::recall::Generators) {
        self.generators.store(g.bits(), Ordering::SeqCst);
    }

    /// The lexical shape `recall` uses (the configuration, or the bench's override).
    pub fn lexical_config(&self) -> crate::read::lexical::LexConfig {
        self.lexical_override.lock().ok().and_then(|o| *o).unwrap_or(self.cfg.lexical)
    }

    /// Bench only: runs `recall` with another lexical shape (`None`: the configured one).
    #[cfg(feature = "testkit")]
    pub fn set_lexical_config(&self, c: Option<crate::read::lexical::LexConfig>) {
        if let Ok(mut o) = self.lexical_override.lock() {
            *o = c;
        }
    }

    /// The fusion weights and RRF `k` `recall` uses (the configuration, or the bench's override).
    pub fn fusion_config(&self) -> crate::read::recall::rank::FusionConfig {
        self.fusion_override.lock().ok().and_then(|o| *o).unwrap_or(self.cfg.fusion)
    }

    /// Bench only: runs `recall` with other fusion weights (`None`: the configured ones), so the
    /// calibration of evaluation §4.2 sweeps its grid on one engine.
    #[cfg(feature = "testkit")]
    pub fn set_fusion_config(&self, c: Option<crate::read::recall::rank::FusionConfig>) {
        if let Ok(mut o) = self.fusion_override.lock() {
            *o = c;
        }
    }

    /// The recall levers `recall` uses (the configuration, or the bench's override).
    pub fn recall_tuning(&self) -> crate::read::recall::tuning::RecallTuning {
        self.tuning_override.lock().ok().and_then(|o| *o).unwrap_or(self.cfg.tuning)
    }

    /// Bench only: runs `recall` with other levers (`None`: the configured ones).
    #[cfg(feature = "testkit")]
    pub fn set_recall_tuning(&self, c: Option<crate::read::recall::tuning::RecallTuning>) {
        if let Ok(mut o) = self.tuning_override.lock() {
            *o = c;
        }
    }

    /// The engine's clock.
    pub fn now(&self) -> Millis {
        self.clock.now_ms()
    }

    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    pub fn ids(&self) -> &Arc<dyn IdSource> {
        &self.ids
    }

    /// The side effects of reads: how many were written and dropped (`status`).
    pub fn side_effects(&self) -> &crate::runtime::side_effects::SideEffects {
        &self.side_effects
    }

    /// The writer lanes (the pipeline pool, maintenance and tests submit through them).
    pub fn lanes(&self) -> &Lanes {
        &self.lanes
    }

    /// The agent's open store; `None` when the agent does not exist or is not active.
    pub fn store(&self, agent: &str) -> Result<Option<Arc<dyn crate::storage::Store>>, crate::error::ApiError> {
        Ok(self.stores.active(&agent.to_string())?.map(|(_, s)| s))
    }

    /// Runs the configured [`MemoryCurator`] against `observation` and the agent's most relevant
    /// active memories (hybrid semantic + entity + IDF-lexical + recency), applying all validated
    /// actions transactionally (self-maintaining store).
    pub fn reconcile_observation(
        &self,
        agent: &AgentId,
        observation: &str,
        max_existing: usize,
    ) -> Result<crate::write::reconcile::ReconcileReport, crate::error::ApiError> {
        let Some(curator) = self.curator.as_ref() else {
            return Ok(Default::default());
        };
        let Some(store) = self.store(agent)? else {
            return Err(crate::error::ApiError::not_found("agent not found"));
        };
        let now = self.now();
        let actions = if curator.writes() {
            let existing = crate::read::curator_context::gather(self, agent, store.as_ref(), now, observation, max_existing.clamp(1, 200))?;
            curator
                .reconcile(observation, &existing)
                .map_err(|e| crate::error::ApiError::internal(format!("curator: {e}")))?
        } else {
            vec![crate::ports::CuratorAction::said(observation, now)]
        };
        if actions.is_empty() {
            return Ok(Default::default());
        }
        let ids = self.ids.clone();
        let obs_owned = observation.trim().to_string();
        let (report, _) = self
            .lanes
            .submit(agent, store, crate::runtime::lanes::Priority::Pipeline, move |txn| {
                crate::write::reconcile::apply_observation_actions(txn, &obs_owned, &actions, &ids, now, "curator:local".into())
            })?;
        if report.conflicts_flagged > 0 || report.superseded > 0 {
            self.telemetry()
                .record_curation(agent, u64::from(report.conflicts_flagged), u64::from(report.superseded));
        }
        Ok(report)
    }

    /// Graceful shutdown of the stores, after the workers stopped (server and CLI §6.3).
    pub fn shutdown(&self) -> crate::write::maintain::ShutdownReport {
        crate::write::maintain::shutdown(self)
    }

    pub fn lane_stats(&self) -> LaneStats {
        self.lanes.stats()
    }

    pub fn open_stores(&self) -> usize {
        self.stores.open_count()
    }

    /// The store manager (storage §7.2): the closer thread's trim hook, idle close, the status
    /// counts. P1a-A3.
    pub fn store_manager(&self) -> &StoreManager {
        &self.stores
    }

    /// Closes the previous handle and releases its resident state after a store lifecycle change.
    pub fn invalidate_store(&self, agent: &AgentId) {
        self.stores.forget(agent);
        self.forget_query_vectors(agent);
        self.codes.forget(agent);
        self.brief_cache.forget(agent);
        self.sketch_cache.forget(agent);
        self.focus.forget(agent);
        self.side_effects.discard(agent);
        if let Ok(mut sessions) = self.context_sessions.lock() {
            sessions.retain(|(owner, _)| owner != agent);
        }
    }

    pub(crate) fn forget_query_vectors(&self, agent: &str) {
        if let Ok(mut cache) = self.query_vectors.lock() {
            cache.forget(agent);
        }
    }

    /// Closes the stores idle for 10 minutes (called by the scheduler's idle-close slot).
    pub fn close_idle_stores(&self) -> usize {
        self.stores.close_idle(self.clock.now_ms())
    }

    /// Sets the open stores' pipeline counters from the real count again when 30 s old (the
    /// housekeeping thread calls it between passes).
    pub fn reconcile_pending_counters(&self) -> usize {
        self.stores.reconcile_pending(std::time::Duration::from_secs(30), 16)
    }

    /// One bounded pass of the background migrator over at most `max_stores` stores behind the
    /// build's schema; a store with foreground work in its lane is left for the next pass.
    pub fn migrate_in_background(&self, max_stores: u32) -> Result<crate::runtime::store_manager::MigrateProgress, crate::error::ApiError> {
        self.stores.migrate_some(max_stores, &|agent| self.lanes.is_idle(agent))
    }

    /// The store revision of an agent (testkit: "a refused call writes nothing").
    #[cfg(feature = "testkit")]
    pub fn store_revision(&self, agent: &str) -> Option<u64> {
        let (_, store) = self.stores.active(&agent.to_string()).ok()??;
        let txn = store.read().ok()?;
        txn.revision().ok().map(|r| r.0)
    }

    pub(crate) fn next_operation_id(&self) -> String {
        (self.op_seq.fetch_add(1, Ordering::SeqCst) + 1).to_string()
    }
}
