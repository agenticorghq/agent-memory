//! The built-in extraction worker (ingestion §7.1, P2 C1). With `[worker] extractor = "command"`
//! the server turns on extraction jobs and runs one worker thread in-process: it claims jobs of
//! every agent through the engine's worker operations, runs `worker.command` for each, and submits
//! the output to the validator. With `extractor = "none"` (the default) no job is created and the
//! thread is not started; `http` is the extract crate's feature and is not in this build.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use agent_memory_core::Engine;
use agent_memory_extract::prompt::Profile;
use agent_memory_extract::{CommandExtractor, Worker};

use crate::config_file::FileConfig;

/// How long the thread waits before claiming again when no job was ready.
const IDLE: Duration = Duration::from_secs(1);
/// The default `worker.timeout_s`.
pub const TIMEOUT_S: i64 = 120;

/// What `[worker]` asks for.
#[derive(Clone)]
pub struct WorkerPlan {
    pub extractor: CommandExtractor,
    pub profile: Profile,
    /// C4c: `[workspace] roots`, so the worker also projects workspace documents.
    pub workspace: Option<Arc<dyn agent_memory_core::workspace::Workspace>>,
}

impl std::fmt::Debug for WorkerPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkerPlan")
            .field("extractor", &self.extractor)
            .field("profile", &self.profile)
            .field("workspace", &self.workspace.is_some())
            .finish()
    }
}

/// Reads `[worker]`: `None` without an extractor, an error for one this build cannot run.
pub fn plan(file: &FileConfig) -> Result<Option<WorkerPlan>, String> {
    match file.str("worker.extractor").unwrap_or("none") {
        "none" => Ok(None),
        "command" => {
            let argv = file.strs("worker.command").unwrap_or_default();
            let timeout = Duration::from_secs(file.int("worker.timeout_s").unwrap_or(TIMEOUT_S) as u64);
            let extractor = CommandExtractor::new(argv, timeout)?;
            let profile = match file.str("worker.prompt_profile") {
                Some("conversation") => Profile::Conversation,
                _ => Profile::Agent,
            };
            Ok(Some(WorkerPlan {
                extractor,
                profile,
                workspace: None,
            }))
        }
        other => Err(format!(
            "worker.extractor = {other:?}: this build runs only the command extractor (or none)"
        )),
    }
}

/// The running worker thread; dropping it stops the thread after its current job.
pub struct ExtractWorker {
    stop: Arc<AtomicBool>,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl ExtractWorker {
    pub fn start(engine: Arc<Engine>, plan: WorkerPlan) -> Arc<ExtractWorker> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let handle = std::thread::Builder::new()
            .name("extract-worker".into())
            .spawn(move || {
                let mut worker = Worker::new(&engine, &plan.extractor, "builtin");
                worker.profile = plan.profile;
                worker.workspace = plan.workspace.clone();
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
                        let mut waited = Duration::ZERO;
                        while waited < IDLE && !flag.load(Ordering::Relaxed) {
                            std::thread::sleep(Duration::from_millis(50));
                            waited += Duration::from_millis(50);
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

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.lock().ok().and_then(|mut h| h.take()) {
            let _ = h.join();
        }
    }
}

impl Drop for ExtractWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
