//! The query pool (recall §3.5, server and CLI §9.2): query embeddings run here, on their own
//! threads, so no background batch blocks them. The caller gets a [`QueryHandle`] it can wait on
//! with a timeout; giving up does not cancel the work, which finishes and can fill the per-store
//! query-embedding cache, unless more than [`MAX_WAITING`] embeddings
//! wait on the pool: then a queued job whose caller has gone is dropped instead of run.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::ports::EmbedError;

mod cache;
pub use cache::{QueryCache, MAX_CACHED};
pub(crate) use cache::{QueryCacheTicket, SWEEP_INTERVAL};

/// Embeddings that may wait on the pool before abandoned ones are dropped.
pub const MAX_WAITING: usize = 4;

/// The outcome of one embedding.
pub type QueryResult = Result<Vec<f32>, EmbedError>;

/// A query embedding in flight.
pub struct QueryHandle {
    slot: Mutex<Option<QueryResult>>,
    cv: Condvar,
    abandoned: AtomicBool,
}

impl QueryHandle {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            slot: Mutex::new(None),
            cv: Condvar::new(),
            abandoned: AtomicBool::new(false),
        })
    }

    /// A handle that is done already (a cache hit).
    pub fn ready(v: Vec<f32>) -> Arc<Self> {
        let h = Self::new();
        h.finish(Ok(v));
        h
    }

    fn finish(&self, r: QueryResult) {
        *self.slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
        self.cv.notify_all();
    }

    /// The result if it is there now.
    pub fn poll(&self) -> Option<QueryResult> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Waits until `deadline` for the result; `None`: not done. The work goes on.
    pub fn wait_until(&self, deadline: Instant) -> Option<QueryResult> {
        let mut g = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(r) = g.clone() {
                return Some(r);
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            g = self.cv.wait_timeout(g, deadline - now).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Waits at most `timeout`.
    pub fn wait(&self, timeout: Duration) -> Option<QueryResult> {
        self.wait_until(Instant::now() + timeout)
    }

    /// The caller no longer waits: a queued job may be dropped when the pool is crowded.
    pub fn abandon(&self) {
        self.abandoned.store(true, Ordering::SeqCst);
    }
}

type Work = Box<dyn FnOnce() -> QueryResult + Send>;

struct Job {
    work: Work,
    handle: Arc<QueryHandle>,
}

struct Shared {
    queue: Mutex<(VecDeque<Job>, bool)>,
    cv: Condvar,
}

/// A small pool (2 threads by default) started on first use.
pub struct QueryPool {
    threads: usize,
    shared: Arc<Shared>,
    started: OnceLock<Mutex<Vec<JoinHandle<()>>>>,
}

impl QueryPool {
    pub fn new(threads: usize) -> Self {
        Self {
            threads: threads.max(1),
            shared: Arc::new(Shared {
                queue: Mutex::new((VecDeque::new(), false)),
                cv: Condvar::new(),
            }),
            started: OnceLock::new(),
        }
    }

    /// Queues `work`; the handle completes with its result.
    pub fn submit(&self, work: impl FnOnce() -> QueryResult + Send + 'static) -> Arc<QueryHandle> {
        self.started.get_or_init(|| {
            let hs = (0..self.threads)
                .map(|i| {
                    let sh = self.shared.clone();
                    std::thread::Builder::new()
                        .name(format!("query-embed-{i}"))
                        .spawn(move || worker(sh))
                        .expect("spawn a query embedding thread")
                })
                .collect();
            Mutex::new(hs)
        });
        let handle = QueryHandle::new();
        let mut q = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.0.push_back(Job {
            work: Box::new(work),
            handle: handle.clone(),
        });
        self.shared.cv.notify_one();
        handle
    }

    /// Embeddings waiting for a thread.
    pub fn waiting(&self) -> usize {
        self.shared.queue.lock().map(|q| q.0.len()).unwrap_or(0)
    }
}

fn worker(sh: Arc<Shared>) {
    loop {
        let job = {
            let mut q = sh.queue.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if q.1 {
                    return;
                }
                if let Some(j) = q.0.pop_front() {
                    // More than MAX_WAITING wait (this one included): an abandoned one is dropped.
                    if j.handle.abandoned.load(Ordering::SeqCst) && q.0.len() >= MAX_WAITING {
                        j.handle.finish(Err(EmbedError("dropped: the query pool is crowded".into())));
                        continue;
                    }
                    break j;
                }
                q = sh.cv.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job.work))
            .unwrap_or_else(|_| Err(EmbedError("the embedding panicked".into())));
        job.handle.finish(r);
    }
}

impl Drop for QueryPool {
    fn drop(&mut self) {
        {
            let mut q = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
            q.1 = true;
        }
        self.shared.cv.notify_all();
        if let Some(hs) = self.started.get() {
            for h in hs.lock().map(|mut h| std::mem::take(&mut *h)).unwrap_or_default() {
                let _ = h.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_job_still_finishes_and_a_crowded_pool_drops_abandoned_ones() {
        let pool = QueryPool::new(1);
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let rx = Arc::new(Mutex::new(rx));
        // Block the one thread.
        let r2 = rx.clone();
        let first = pool.submit(move || {
            let _ = r2.lock().unwrap().recv();
            Ok(vec![1.0])
        });
        // The caller gives up on it, but the work goes on.
        assert!(first.wait(Duration::from_millis(30)).is_none());
        // Six more queue behind it; the callers of the early ones give up.
        let rest: Vec<_> = (0..6).map(|i| pool.submit(move || Ok(vec![i as f32]))).collect();
        for h in &rest {
            h.abandon();
        }
        tx.send(()).unwrap();
        assert_eq!(
            first.wait(Duration::from_secs(2)).unwrap().unwrap(),
            vec![1.0],
            "the late one finished"
        );
        let outcomes: Vec<bool> = rest.iter().map(|h| h.wait(Duration::from_secs(2)).unwrap().is_ok()).collect();
        assert!(outcomes.iter().any(|ok| !ok), "some abandoned jobs were dropped: {outcomes:?}");
        assert!(outcomes.iter().any(|ok| *ok), "the last ones ran: {outcomes:?}");
    }
}
