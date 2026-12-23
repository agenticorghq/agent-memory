//! The built-in extraction / subconscious episode distillation worker (ingestion §7.1, P2 C1, v2):
//! - `[worker] extractor = "command"` runs the external `episode-extraction/1` command worker.
//! - `[worker] extractor = "curator"` (also automatic when `[curator] mode = "local"|"command"`
//!   and `worker.extractor` is unset) runs the built-in subconscious episode distiller, claiming
//!   `JobKind::Extract` jobs from captured conversations/hooks and reconciling them off-path
//!   through `engine.curator()` without blocking live `Capture` / `Remember` / `Recall`.
//! - `[worker] extractor = "none"` disables episode extraction jobs.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use agent_memory_core::runtime::workers::join_by;
use agent_memory_core::Engine;
use agent_memory_extract::prompt::Profile;
use agent_memory_extract::{CommandExtractor, Worker};

use crate::config_file::FileConfig;
use crate::pipeline::Background;

/// How long the thread waits before claiming again when no job was ready.
const IDLE: Duration = Duration::from_secs(1);
/// The default `worker.timeout_s`.
pub const TIMEOUT_S: i64 = 120;

/// What `[worker]` asks for.
#[derive(Clone)]
pub enum WorkerPlan {
    Command {
        extractor: CommandExtractor,
        profile: Profile,
        /// C4c: `[workspace] roots`, so the worker also projects workspace documents.
        workspace: Option<Arc<dyn agent_memory_core::workspace::Workspace>>,
    },
    /// v2 subconscious episode distillation through the engine's configured `ports::MemoryCurator`.
    Curator,
}

impl std::fmt::Debug for WorkerPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WorkerPlan::Command {
                extractor,
                profile,
                workspace,
            } => f
                .debug_struct("WorkerPlan::Command")
                .field("extractor", extractor)
                .field("profile", profile)
                .field("workspace", &workspace.is_some())
                .finish(),
            WorkerPlan::Curator => f.write_str("WorkerPlan::Curator"),
        }
    }
}

/// Reads `[worker]` (and `[curator]` for default subconscious episode distillation):
/// `None` without an extractor, an error for one this build cannot run.
pub fn plan(file: &FileConfig) -> Result<Option<WorkerPlan>, String> {
    let curator_enabled = matches!(file.str("curator.mode"), Some("local" | "command"));
    let choice = match file.str("worker.extractor") {
        Some(v) => v,
        None if curator_enabled => "curator",
        None => "none",
    };
    match choice {
        "none" => Ok(None),
        "curator" => {
            if !curator_enabled {
                return Err("worker.extractor = \"curator\" requires [curator] mode = \"local\" or \"command\"".into());
            }
            Ok(Some(WorkerPlan::Curator))
        }
        "command" => {
            let argv = file.strs("worker.command").unwrap_or_default();
            let timeout = Duration::from_secs(file.int("worker.timeout_s").unwrap_or(TIMEOUT_S) as u64);
            let extractor = CommandExtractor::new(argv, timeout)?;
            let profile = match file.str("worker.prompt_profile") {
                Some("conversation") => Profile::Conversation,
                _ => Profile::Agent,
            };
            Ok(Some(WorkerPlan::Command {
                extractor,
                profile,
                workspace: None,
            }))
        }
        other => Err(format!("worker.extractor = {other:?}: this build runs command, curator, or none")),
    }
}

/// The running worker thread; dropping it stops the thread after its current job.
pub struct ExtractWorker {
    stop: Arc<AtomicBool>,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl ExtractWorker {
    pub fn start(engine: Arc<Engine>, plan: WorkerPlan, background: Option<Arc<Background>>) -> Arc<ExtractWorker> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let name = match plan {
            WorkerPlan::Command { .. } => "extract-worker",
            WorkerPlan::Curator => "curator-worker",
        };
        let handle = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || match plan {
                WorkerPlan::Command {
                    extractor,
                    profile,
                    workspace,
                } => {
                    let mut worker = Worker::new(&engine, &extractor, "builtin");
                    worker.profile = profile;
                    worker.workspace = workspace;
                    while !flag.load(Ordering::Relaxed) {
                        let (stats, reports) = worker.run(1, &[]);
                        for r in reports.iter().filter(|r| r.error.is_some()) {
                            eprintln!(
                                "agent-memoryd: extraction job {} of {}: {}",
                                r.job,
                                r.agent,
                                r.error.as_deref().unwrap_or("")
                            );
                        }
                        if stats.jobs == 0 {
                            sleep_idle(&flag);
                        }
                    }
                }
                WorkerPlan::Curator => {
                    while !flag.load(Ordering::Relaxed) {
                        match agent_memory_core::pipeline::distill::run_all_agents(&engine, 2) {
                            Ok(done) if !done.is_empty() => {
                                if let Some(bg) = &background {
                                    for (agent, _) in done {
                                        bg.notify(&agent);
                                    }
                                }
                            }
                            Ok(_) => {
                                if engine.unload_idle_models() {
                                    let _ = agent_memory_platform::malloc_trim();
                                }
                                sleep_idle(&flag);
                            }
                            Err(e) => {
                                eprintln!("agent-memoryd: curator episode worker: {e}");
                                sleep_idle(&flag);
                            }
                        }
                    }
                }
            })
            .expect("spawn the extraction worker");
        Arc::new(ExtractWorker {
            stop,
            handle: Mutex::new(Some(handle)),
        })
    }

    /// Waits for the current job, but not beyond `until`.
    pub fn stop(&self, until: Instant) {
        self.stop.store(true, Ordering::Relaxed);
        join_by(self.handle.lock().ok().and_then(|mut h| h.take()), until);
    }
}

fn sleep_idle(flag: &AtomicBool) {
    let mut waited = Duration::ZERO;
    while waited < IDLE && !flag.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(50));
        waited += Duration::from_millis(50);
    }
}

impl Drop for ExtractWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
