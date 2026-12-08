//! The scheduler of periodic background work (ingestion §12): the hourly purge (A10), idle close of
//! open stores (A3), and the sleep-cycle slots P1b's decay sweep fills.
//!
//! Tasks are registered with a period; [`Scheduler::run_due`] runs every task whose time has come
//! on the engine's clock and returns what ran, so tests drive it on the virtual clock without a
//! thread. [`Scheduler::spawn`] drives it from a thread for the server. A task that fails or
//! panics is reported in the returned list and tried again at its next period; one task never
//! delays another beyond its own run time.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::ports::Clock;

/// One periodic task: called with the engine's current time.
pub type Task = Box<dyn FnMut(i64) -> Result<(), String> + Send>;

struct Entry {
    name: String,
    period_ms: i64,
    next_at: i64,
    task: Task,
}

/// What one pass ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub name: String,
    pub error: Option<String>,
}

/// Periodic tasks on a clock.
pub struct Scheduler {
    clock: Arc<dyn Clock>,
    tasks: Mutex<Vec<Entry>>,
}

impl Scheduler {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            tasks: Mutex::new(Vec::new()),
        }
    }

    /// Registers a task first due `first_after_ms` from now, then every `period_ms`.
    pub fn every(&self, name: &str, period_ms: i64, first_after_ms: i64, task: Task) {
        let next_at = self.clock.now_ms() + first_after_ms;
        if let Ok(mut t) = self.tasks.lock() {
            t.push(Entry {
                name: name.to_string(),
                period_ms: period_ms.max(1),
                next_at,
                task,
            });
        }
    }

    /// Runs every due task once; a task missed for several periods runs once, not once per period.
    pub fn run_due(&self) -> Vec<Ran> {
        let now = self.clock.now_ms();
        let mut ran = Vec::new();
        let Ok(mut tasks) = self.tasks.lock() else { return ran };
        for e in tasks.iter_mut() {
            if e.next_at > now {
                continue;
            }
            e.next_at = now + e.period_ms;
            let r = catch_unwind(AssertUnwindSafe(|| (e.task)(now)));
            let error = match r {
                Ok(Ok(())) => None,
                Ok(Err(m)) => Some(m),
                Err(_) => Some("the task panicked".to_string()),
            };
            ran.push(Ran {
                name: e.name.clone(),
                error,
            });
        }
        ran
    }

    /// The time the next task is due, if any.
    pub fn next_due(&self) -> Option<i64> {
        self.tasks.lock().ok()?.iter().map(|e| e.next_at).min()
    }

    /// Drives the scheduler from a thread, checking every `poll`; the handle stops it.
    pub fn spawn(self: &Arc<Self>, poll: Duration, on_ran: impl Fn(&[Ran]) + Send + 'static) -> SchedulerHandle {
        let stop = Arc::new(AtomicBool::new(false));
        let me = self.clone();
        let flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name("scheduler".into())
            .spawn(move || {
                while !flag.load(Ordering::SeqCst) {
                    let ran = me.run_due();
                    if !ran.is_empty() {
                        on_ran(&ran);
                    }
                    // Sleep in short steps so a stop is prompt.
                    let mut left = poll;
                    while left > Duration::ZERO && !flag.load(Ordering::SeqCst) {
                        let step = left.min(Duration::from_millis(50));
                        std::thread::sleep(step);
                        left -= step;
                    }
                }
            })
            .expect("spawn the scheduler thread");
        SchedulerHandle {
            stop,
            thread: Mutex::new(Some(thread)),
        }
    }
}

/// Stops the scheduler thread.
pub struct SchedulerHandle {
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl SchedulerHandle {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.lock().ok().and_then(|mut t| t.take()) {
            let _ = t.join();
        }
    }
}

impl Drop for SchedulerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::VirtualClock;
    use std::sync::atomic::AtomicU32;

    #[test]
    fn runs_tasks_on_their_period_on_the_virtual_clock() {
        let clock = Arc::new(VirtualClock::new(1_000));
        let s = Scheduler::new(clock.clone());
        let hits = Arc::new(AtomicU32::new(0));
        let h = hits.clone();
        s.every(
            "purge",
            3_600_000,
            3_600_000,
            Box::new(move |_| {
                h.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
        );
        assert!(s.run_due().is_empty());
        clock.advance(3_599_999).unwrap();
        assert!(s.run_due().is_empty());
        clock.advance(1).unwrap();
        assert_eq!(s.run_due()[0].name, "purge");
        assert!(s.run_due().is_empty(), "not again until the next period");
        // Three periods missed: one run.
        clock.advance(3 * 3_600_000).unwrap();
        assert_eq!(s.run_due().len(), 1);
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_failing_or_panicking_task_does_not_stop_the_others() {
        let clock = Arc::new(VirtualClock::new(0));
        let s = Scheduler::new(clock.clone());
        s.every("bad", 10, 0, Box::new(|_| Err("boom".into())));
        s.every("panic", 10, 0, Box::new(|_| panic!("x")));
        let ok = Arc::new(AtomicU32::new(0));
        let o = ok.clone();
        s.every(
            "good",
            10,
            0,
            Box::new(move |_| {
                o.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
        );
        let ran = s.run_due();
        assert_eq!(ran.len(), 3);
        assert_eq!(ran[0].error.as_deref(), Some("boom"));
        assert!(ran[1].error.is_some() && ran[2].error.is_none());
        assert_eq!(ok.load(Ordering::SeqCst), 1);
    }
}
