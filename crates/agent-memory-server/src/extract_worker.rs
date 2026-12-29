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

use agent_memory_core::pipeline::distill::{self, Round};
use agent_memory_core::pipeline::due::Due;
use agent_memory_core::runtime::workers::join_by;
use agent_memory_core::storage::JobKind;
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
                    // What the worker claims.
                    let mut kinds = vec![JobKind::Extract, JobKind::Reflect];
                    kinds.extend(workspace.is_some().then_some(JobKind::ProjectWorkspace));
                    worker.workspace = workspace;
                    let mut due = Due::default();
                    while !flag.load(Ordering::Relaxed) {
                        let agents = due.agents(&engine, &kinds).unwrap_or_else(|e| {
                            eprintln!("agent-memoryd: extraction worker: {e}");
                            vec![]
                        });
                        if agents.is_empty() {
                            sleep_idle(&flag);
                            continue;
                        }
                        let (stats, reports) = worker.run(1, &agents);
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
                    let done = |agent: &String, round: &Round| {
                        if let Some(line) = log_line(agent, round) {
                            eprintln!("agent-memoryd: {line}");
                        }
                        if let Some(e) = &round.broken {
                            eprintln!("agent-memoryd: the curator broke off at {agent}: {e}");
                        }
                        if let Some(bg) = &background {
                            bg.notify(agent);
                        }
                    };
                    let mut due = Due::default();
                    while !flag.load(Ordering::Relaxed) {
                        match distill::run_all_agents(&engine, &mut due, 2, done) {
                            Ok(true) => {}
                            Ok(false) => {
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

/// What the curator just did, for whoever wonders what keeps a processor busy. Without any text of the bank.
fn log_line(agent: &str, r: &Round) -> Option<String> {
    let failed = if r.failed > 0 {
        format!(", {} failed", r.failed)
    } else {
        String::new()
    };
    (r.conversations > 0).then(|| {
        format!(
            "curator read {} conversation{} of {agent} in {:.1} s: {} new memor{}{failed}",
            r.conversations,
            if r.conversations == 1 { "" } else { "s" },
            r.took.as_secs_f64(),
            r.memories,
            if r.memories == 1 { "y" } else { "ies" },
        )
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_is_logged_only_if_the_curator_read_something() {
        let mut round = Round {
            jobs: 1,
            ..Default::default()
        };
        assert_eq!(log_line("a1", &round), None);
        round.conversations = 1;
        round.took = Duration::from_millis(3_240);
        round.memories = 2;
        let line = "curator read 1 conversation of a1 in 3.2 s: 2 new memories";
        assert_eq!(log_line("a1", &round).as_deref(), Some(line));
        round.conversations = 2;
        round.memories = 1;
        round.failed = 1;
        let line = "curator read 2 conversations of a1 in 3.2 s: 1 new memory, 1 failed";
        assert_eq!(log_line("a1", &round).as_deref(), Some(line));
    }
}
