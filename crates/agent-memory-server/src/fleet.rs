//! The fleet side of the store manager (storage §7.2, §13; P1a-A3): the descriptor limit raised and
//! checked at start, and the low-priority housekeeping thread that runs the background migrator
//! the idle close and the sweep of the data root's leftovers.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use agent_memory_core::runtime::store_manager::{FleetPlan, FD_RESERVE};
use agent_memory_core::Engine;

/// Raises `RLIMIT_NOFILE` to its hard limit and plans the stores' budget under it: `max_open` is
/// lowered to fit (the second field says so, for the server log), or the start is refused.
pub fn plan(requested_max_open: usize) -> Result<(FleetPlan, Option<String>), String> {
    let nofile = agent_memory_platform::raise_nofile_to_hard()
        .or_else(|_| agent_memory_platform::nofile_limits().map(|l| l.0))
        .map_err(|e| format!("RLIMIT_NOFILE: {e}"))?;
    let plan = FleetPlan::new(requested_max_open, nofile, FD_RESERVE)?;
    let note = plan.lowered.then(|| {
        format!(
            "stores.max_open lowered from {requested_max_open} to {} to fit RLIMIT_NOFILE {nofile}",
            plan.max_open
        )
    });
    Ok((plan, note))
}

/// Durable-commit design (storage §7.3) from `AGENT_MEMORY_DURABILITY_MODE`: unset or `commit` is
/// design A (`FULL` commits on the commit pool, the default); `stage` is design B with one
/// `fdatasync` per dirty WAL; `stage-syncfs` is design B with `syncfs` rounds (refused at start
/// unless the data root is the root of its own file system). SPEC: storage §7.3 names the key
/// `durability_mode = "stage"`; the settings file is rewritten by the access packages, so the
/// environment carries it until then.
#[cfg(feature = "sqlite")]
pub fn apply_durability_mode(
    cfg: &mut agent_memory_store_sqlite::SqliteConfig,
    file: &crate::config_file::FileConfig,
) -> Result<(), String> {
    use agent_memory_store_sqlite::{Design, SyncMode, SyncfsHook};
    // The environment wins over the file: `commit`, `stage` or `stage-syncfs`; the file says
    // `durability_mode` (commit_pool | stage) and `durability_sync` (files | syncfs).
    let env = std::env::var("AGENT_MEMORY_DURABILITY_MODE").unwrap_or_default();
    let mode = match env.as_str() {
        "" => match (file.str("server.durability_mode"), file.str("server.durability_sync")) {
            (Some("stage"), Some("syncfs")) => "stage-syncfs",
            (Some("stage"), _) => "stage",
            _ => "commit",
        },
        w @ ("commit" | "stage" | "stage-syncfs") => w,
        bad => {
            return Err(format!(
                "AGENT_MEMORY_DURABILITY_MODE {bad:?}: expected commit, stage or stage-syncfs"
            ))
        }
    };
    match mode {
        "stage" => cfg.design = Design::B(SyncMode::Files),
        "stage-syncfs" => {
            cfg.design = Design::B(SyncMode::Syncfs);
            cfg.syncfs = Some(SyncfsHook(Arc::new(agent_memory_platform::syncfs)));
        }
        _ => {}
    }
    if file.str("server.durability") == Some("normal") {
        cfg.durability = agent_memory_store_sqlite::Durability::Normal;
    }
    Ok(())
}

/// Pauses between migrator passes: a rate cap of about ten stores a second at most.
const MIGRATE_EVERY: Duration = Duration::from_millis(100);
/// Idle close is checked this often.
const IDLE_EVERY: Duration = Duration::from_secs(30);
/// Stale uploads, import checkpoints and old archives are swept this often ([`crate::sweep`]).
const SWEEP_EVERY: Duration = Duration::from_secs(3600);

/// The housekeeping thread: one step of the background migrator at a time while a store's lane is
/// idle, and the idle close.
pub struct Housekeeper {
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Housekeeper {
    /// `root` is the data root whose `uploads/`, `imports/` and `trash/` are swept (`None`: not).
    pub fn start(engine: Arc<Engine>, root: Option<std::path::PathBuf>) -> Arc<Housekeeper> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name("housekeeping".into())
            .spawn(move || {
                let mut last_idle = Instant::now();
                let mut models = [""; 3];
                // `None`: the first pass sweeps what a stopped server left behind.
                let mut last_sweep: Option<Instant> = None;
                let mut nap = MIGRATE_EVERY;
                while !flag.load(Ordering::Relaxed) {
                    std::thread::sleep(nap);
                    nap = MIGRATE_EVERY;
                    match engine.migrate_in_background(1) {
                        Ok(p) if p.swept => nap = Duration::from_secs(5),
                        Ok(_) => {}
                        Err(e) => {
                            eprintln!("agent-memoryd: background migration: {e}");
                            nap = Duration::from_secs(5);
                        }
                    }
                    engine.reconcile_pending_counters();
                    if last_idle.elapsed() >= IDLE_EVERY {
                        last_idle = Instant::now();
                        engine.close_idle_stores();
                        engine.unload_idle_models();
                        // A load frees large temporaries (the tokenizer's JSON), an unload the model.
                        let now = engine.model_states();
                        if now != models {
                            models = now;
                            let _ = agent_memory_platform::malloc_trim();
                        }
                    }
                    if let Some(root) = &root {
                        if last_sweep.is_none_or(|t| t.elapsed() >= SWEEP_EVERY) {
                            last_sweep = Some(Instant::now());
                            let s = crate::sweep::sweep_root(root, std::time::SystemTime::now());
                            if s != crate::sweep::Swept::default() {
                                eprintln!(
                                    "agent-memoryd: swept {} uploads, {} import checkpoints, {} archives",
                                    s.uploads, s.imports, s.trash
                                );
                            }
                        }
                    }
                }
            })
            .ok();
        Arc::new(Housekeeper {
            stop,
            thread: Mutex::new(thread),
        })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = t.join();
        }
    }
}

impl Drop for Housekeeper {
    fn drop(&mut self) {
        self.stop();
    }
}
