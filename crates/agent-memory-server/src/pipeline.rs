//! The live pipeline's background workers (server and CLI §3): a write acknowledges once it is
//! durable; encode, appraise, link and consolidate run afterwards on a pool of worker threads that
//! serve the agents round-robin (`agent_memory_core::runtime::workers`), never on the caller's
//! thread. An agent is queued after each of its writes, and once when it is first touched after a
//! start (its leases from before a crash are released and its jobs resume). A scheduler thread
//! runs the periodic work: the sweep that wakes agents whose retries or expired leases are due.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_memory_core::runtime::scheduler::SchedulerHandle;
use agent_memory_core::runtime::workers::PipelinePool;
use agent_memory_core::Engine;

/// How often the sweep wakes agents with waiting jobs (retries whose time came, leases that
/// expired).
const SWEEP_MS: i64 = 5_000;

/// Worker threads: half the cores, between 1 and 8 (the embedder has its own gate).
pub fn default_workers() -> usize {
    std::thread::available_parallelism().map(|n| n.get() / 2).unwrap_or(1).clamp(1, 8)
}

/// Queues agents for the background workers.
pub struct Background {
    pool: PipelinePool,
    scheduler: Mutex<Option<SchedulerHandle>>,
}

impl Background {
    pub fn start(engine: Arc<Engine>) -> Arc<Background> {
        Self::start_with(engine, default_workers())
    }

    pub fn start_with(engine: Arc<Engine>, workers: usize) -> Arc<Background> {
        let pool = PipelinePool::start(engine.clone(), workers, |agent, e| {
            eprintln!("agent-memoryd: pipeline for {agent}: {e}");
        });
        let bg = Arc::new(Background {
            pool,
            scheduler: Mutex::new(None),
        });
        agent_memory_core::write::maintain::start_maintenance(&engine);
        let weak = Arc::downgrade(&bg);
        engine.scheduler().every(
            "pipeline-sweep",
            SWEEP_MS,
            SWEEP_MS,
            Box::new(move |_| {
                if let Some(bg) = weak.upgrade() {
                    bg.pool.sweep();
                }
                Ok(())
            }),
        );
        let handle = engine.scheduler().spawn(Duration::from_millis(500), |ran| {
            for r in ran {
                if let Some(e) = &r.error {
                    eprintln!("agent-memoryd: scheduled task {}: {e}", r.name);
                }
            }
        });
        if let Ok(mut s) = bg.scheduler.lock() {
            *s = Some(handle);
        }
        bg
    }

    /// Queues the agent after a write.
    pub fn notify(&self, agent: &str) {
        self.pool.notify(agent);
    }

    /// Queues the agent the first time this process sees it.
    pub fn first_touch(&self, agent: &str) {
        self.pool.first_touch(agent);
    }

    /// The pool, for `status`.
    pub fn pool(&self) -> &PipelinePool {
        &self.pool
    }

    /// Stops the scheduler and the workers after the rounds in flight, or at `until`.
    pub fn stop(&self, until: Instant) {
        if let Some(h) = self.scheduler.lock().ok().and_then(|mut s| s.take()) {
            h.stop();
        }
        self.pool.stop_by(until);
    }
}
