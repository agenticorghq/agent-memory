//! The commit pool (storage §7.3, design A): durable commits (`COMMIT` with `synchronous = FULL`)
//! run here, off the CPU lane threads, many in flight (up to 64 threads blocked in `COMMIT`);
//! threads are started on demand and kept.

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex};

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct State {
    queue: VecDeque<Job>,
    idle: usize,
    threads: usize,
    shutdown: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    cv: Condvar,
}

/// A pool of up to `max` commit threads.
pub struct CommitPool {
    shared: Arc<Shared>,
    max: usize,
}

impl CommitPool {
    pub fn new(max: usize) -> Self {
        Self {
            shared: Arc::new(Shared::default()),
            max: max.max(1),
        }
    }

    /// Threads started so far.
    pub fn threads(&self) -> usize {
        self.shared.state.lock().map(|s| s.threads).unwrap_or(0)
    }

    /// Runs `job` on a pool thread, starting one when none is idle and the pool is below `max`.
    pub fn run(&self, job: Box<dyn FnOnce() + Send>) {
        let mut st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        st.queue.push_back(job);
        if st.idle == 0 && st.threads < self.max {
            let shared = self.shared.clone();
            let n = st.threads;
            let spawned = std::thread::Builder::new()
                .name(format!("am-commit-{n}"))
                .spawn(move || worker(&shared));
            if spawned.is_ok() {
                st.threads += 1;
                return;
            }
            // No thread: run it here (still correct, only not off this thread).
            let job = st.queue.pop_back();
            drop(st);
            if let Some(j) = job {
                let _ = catch_unwind(AssertUnwindSafe(j));
            }
            return;
        }
        self.shared.cv.notify_one();
    }
}

fn worker(shared: &Shared) {
    loop {
        let job = {
            let mut st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(j) = st.queue.pop_front() {
                    break Some(j);
                }
                if st.shutdown {
                    break None;
                }
                st.idle += 1;
                st = shared.cv.wait(st).unwrap_or_else(|e| e.into_inner());
                st.idle -= 1;
            }
        };
        match job {
            Some(j) => {
                let _ = catch_unwind(AssertUnwindSafe(j));
            }
            None => return,
        }
    }
}

impl Drop for CommitPool {
    fn drop(&mut self) {
        if let Ok(mut st) = self.shared.state.lock() {
            st.shutdown = true;
        }
        self.shared.cv.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn runs_jobs_in_parallel_up_to_max() {
        let pool = CommitPool::new(4);
        let (tx, rx) = mpsc::channel();
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        for i in 0..4 {
            let (tx, gate) = (tx.clone(), gate.clone());
            pool.run(Box::new(move || {
                let (m, cv) = &*gate;
                let mut open = m.lock().unwrap();
                while !*open {
                    open = cv.wait(open).unwrap();
                }
                tx.send(i).unwrap();
            }));
        }
        assert_eq!(pool.threads(), 4, "four blocked jobs, four threads");
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        let mut got: Vec<i32> = (0..4).map(|_| rx.recv().unwrap()).collect();
        got.sort();
        assert_eq!(got, vec![0, 1, 2, 3]);
    }
}
