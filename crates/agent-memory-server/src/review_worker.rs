//! The background review of older memories (`[curator] rem_interval_minutes`, v2.2 WP-5): one thread
//! that gives every agent a short round ([`agent_memory_core::pipeline::rem`]) per interval.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::rem;
use agent_memory_core::Engine;

use crate::pipeline::Background;

/// How often the thread looks at the clock and the stop flag.
const TICK: Duration = Duration::from_millis(200);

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
                while !flag.load(Ordering::Relaxed) {
                    if Instant::now() < due {
                        std::thread::sleep(TICK);
                        continue;
                    }
                    match rem::run_all_agents(&engine, rem::ROUND_BUDGET, &flag) {
                        Ok(agents) => agents.iter().for_each(|a| background.notify(a)),
                        Err(e) => eprintln!("agent-memoryd: background review: {e}"),
                    }
                    due = Instant::now() + interval;
                }
            })
            .expect("spawn the review worker");
        ReviewWorker {
            stop,
            handle: Mutex::new(Some(handle)),
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.lock().ok().and_then(|mut h| h.take()) {
            let _ = h.join();
        }
    }
}

impl Drop for ReviewWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
