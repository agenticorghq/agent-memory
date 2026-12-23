//! The background review of older memories (`[curator] rem_interval_minutes`, v2.2 WP-5): one thread
//! that gives every agent a short round ([`agent_memory_core::pipeline::rem`]) per interval.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::rem;
use agent_memory_core::runtime::workers::join_by;
use agent_memory_core::Engine;

use crate::pipeline::Background;

/// How often the thread looks at the clock and the stop flag.
const TICK: Duration = Duration::from_millis(200);
/// The pause before rounds that finish a review the last ones had no time for.
const SOON: Duration = Duration::from_secs(5);

/// The running review thread; it stops after the memory it is reviewing.
pub struct ReviewWorker {
    stop: Arc<AtomicBool>,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl ReviewWorker {
    pub fn start(engine: Arc<Engine>, interval: Duration, background: Arc<Background>) -> ReviewWorker {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let handle = std::thread::Builder::new()
            .name("review-worker".into())
            .spawn(move || {
                let mut due = Instant::now() + interval;
                let mut unfinished = None;
                while !flag.load(Ordering::Relaxed) {
                    if Instant::now() < due {
                        std::thread::sleep(TICK);
                        continue;
                    }
                    let mut wait = interval;
                    match rem::run_all_agents(&engine, rem::ROUND_BUDGET, unfinished.take().as_ref(), &flag) {
                        Ok(rounds) => {
                            rounds.wake.iter().for_each(|a| background.notify(a));
                            if rounds.unfinished.is_some() {
                                wait = interval.min(SOON);
                            }
                            unfinished = rounds.unfinished;
                        }
                        Err(e) => eprintln!("agent-memoryd: background review: {e}"),
                    }
                    due = Instant::now() + wait;
                }
            })
            .expect("spawn the review worker");
        ReviewWorker {
            stop,
            handle: Mutex::new(Some(handle)),
        }
    }

    /// Waits for the current round, but not beyond `until`.
    pub fn stop(&self, until: Instant) {
        self.stop.store(true, Ordering::Relaxed);
        join_by(self.handle.lock().ok().and_then(|mut h| h.take()), until);
    }
}

impl Drop for ReviewWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
