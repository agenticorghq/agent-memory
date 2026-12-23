//! The server's few threads-and-queues pieces (no async runtime): a worker pool for calls, a
//! per-connection serial queue that keeps a connection's writes in order, a timer thread for call
//! deadlines, and the state machine that makes "exactly one `Result` per call" true when a
//! `Cancel` or a deadline races the call's own completion.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use agent_memory_core::runtime::workers::join_by;

type Job = Box<dyn FnOnce() + Send + 'static>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// A fixed pool of worker threads.
pub struct Pool {
    tx: Mutex<Option<Sender<Job>>>,
    workers: Mutex<Vec<std::thread::JoinHandle<()>>>,
}

impl Pool {
    pub fn new(threads: usize, name: &str) -> Arc<Pool> {
        let (tx, rx) = channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        let workers = (0..threads.max(1))
            .map(|i| {
                let rx: Arc<Mutex<Receiver<Job>>> = rx.clone();
                std::thread::Builder::new()
                    .name(format!("{name}-{i}"))
                    .spawn(move || loop {
                        let job = lock(&rx).recv();
                        match job {
                            Ok(job) => job(),
                            Err(_) => break,
                        }
                    })
                    .expect("spawn a worker thread")
            })
            .collect();
        Arc::new(Pool {
            tx: Mutex::new(Some(tx)),
            workers: Mutex::new(workers),
        })
    }

    pub fn submit(&self, job: impl FnOnce() + Send + 'static) {
        if let Some(tx) = lock(&self.tx).as_ref() {
            let _ = tx.send(Box::new(job));
        }
    }

    /// Stops accepting jobs, lets the queued ones run and joins the workers, but doesn't wait beyond `until`.
    pub fn shutdown(&self, until: Instant) {
        lock(&self.tx).take();
        let workers: Vec<_> = lock(&self.workers).drain(..).collect();
        join_by(workers, until);
    }
}

/// Jobs that must run one at a time, in order (a connection's writes), on the shared pool.
#[derive(Default)]
pub struct SerialQueue {
    inner: Mutex<(VecDeque<Job>, bool)>,
}

impl SerialQueue {
    pub fn push(self: &Arc<Self>, pool: &Arc<Pool>, job: impl FnOnce() + Send + 'static) {
        let mut g = lock(&self.inner);
        g.0.push_back(Box::new(job));
        if g.1 {
            return;
        }
        g.1 = true;
        drop(g);
        let me = self.clone();
        let pool2 = pool.clone();
        pool.submit(move || me.drain(&pool2));
    }

    fn drain(self: &Arc<Self>, _pool: &Arc<Pool>) {
        loop {
            let job = {
                let mut g = lock(&self.inner);
                match g.0.pop_front() {
                    Some(j) => j,
                    None => {
                        g.1 = false;
                        return;
                    }
                }
            };
            job();
        }
    }
}

/// Where a call is: queued, running, or already answered.
#[derive(Debug)]
pub struct CallState {
    state: AtomicU8,
    /// A write: once running it is never answered early (a committed write answers its success).
    pub write: bool,
}

const QUEUED: u8 = 0;
const RUNNING: u8 = 1;
const ANSWERED: u8 = 2;

impl CallState {
    pub fn new(write: bool) -> Arc<CallState> {
        Arc::new(CallState {
            state: AtomicU8::new(QUEUED),
            write,
        })
    }

    fn cas(&self, from: u8, to: u8) -> bool {
        self.state.compare_exchange(from, to, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }

    /// Whether the call has been answered (a streaming call stops sending when it was cancelled).
    pub fn is_answered(&self) -> bool {
        self.state.load(Ordering::SeqCst) == ANSWERED
    }

    /// The worker takes the call; false when it was answered while it waited.
    pub fn start(&self) -> bool {
        self.cas(QUEUED, RUNNING)
    }

    /// The worker has the result; true when it is still the call's to send.
    pub fn finish(&self) -> bool {
        self.cas(RUNNING, ANSWERED)
    }

    /// A `Cancel` or a deadline wants to answer now: possible while queued, and for a read while
    /// running. True means the caller sends the one `Result`.
    pub fn claim_early(&self) -> bool {
        self.cas(QUEUED, ANSWERED) || (!self.write && self.cas(RUNNING, ANSWERED))
    }
}

/// Counts calls in flight and blocks the reader at the limit (back-pressure: the server stops
/// reading the connection).
pub struct Slots {
    n: Mutex<usize>,
    cv: Condvar,
    max: usize,
    peak: AtomicUsize,
}

impl Slots {
    pub fn new(max: usize) -> Slots {
        Slots {
            n: Mutex::new(0),
            cv: Condvar::new(),
            max,
            peak: AtomicUsize::new(0),
        }
    }

    pub fn acquire(&self) {
        let mut n = lock(&self.n);
        while *n >= self.max {
            n = self.cv.wait(n).unwrap_or_else(|p| p.into_inner());
        }
        *n += 1;
        self.peak.fetch_max(*n, Ordering::Relaxed);
    }

    pub fn release(&self) {
        let mut n = lock(&self.n);
        *n = n.saturating_sub(1);
        self.cv.notify_all();
    }

    pub fn in_flight(&self) -> usize {
        *lock(&self.n)
    }

    /// The most calls that were in flight at once.
    pub fn peak(&self) -> usize {
        self.peak.load(Ordering::Relaxed)
    }

    /// Waits until nothing is in flight or `timeout` passes; true when idle.
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut n = lock(&self.n);
        while *n > 0 {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            n = self.cv.wait_timeout(n, deadline - now).unwrap_or_else(|p| p.into_inner()).0;
        }
        true
    }
}

/// Identifies a timer, to cancel it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TimerKey {
    at: Instant,
    seq: u64,
}

/// Runs closures at instants, on one thread (call deadlines).
pub struct Timers {
    heap: Mutex<(BTreeMap<TimerKey, Job>, u64, bool)>,
    cv: Condvar,
}

impl Timers {
    pub fn start() -> Arc<Timers> {
        let t = Arc::new(Timers {
            heap: Mutex::new((BTreeMap::new(), 0, false)),
            cv: Condvar::new(),
        });
        let t2 = t.clone();
        std::thread::Builder::new()
            .name("timers".into())
            .spawn(move || t2.run())
            .expect("spawn the timer thread");
        t
    }

    /// Runs `job` at `at`; the key cancels it.
    pub fn at(&self, at: Instant, job: impl FnOnce() + Send + 'static) -> TimerKey {
        let mut g = lock(&self.heap);
        g.1 += 1;
        let key = TimerKey { at, seq: g.1 };
        g.0.insert(key, Box::new(job));
        self.cv.notify_all();
        key
    }

    /// Drops a timer that has not fired (a finished call's deadline); false when it already ran.
    pub fn cancel(&self, key: TimerKey) -> bool {
        lock(&self.heap).0.remove(&key).is_some()
    }

    /// Timers waiting to fire.
    pub fn pending(&self) -> usize {
        lock(&self.heap).0.len()
    }

    pub fn stop(&self) {
        lock(&self.heap).2 = true;
        self.cv.notify_all();
    }

    fn run(&self) {
        let mut g = lock(&self.heap);
        loop {
            if g.2 {
                return;
            }
            let now = Instant::now();
            match g.0.keys().next().map(|k| k.at) {
                Some(at) if at <= now => {
                    if let Some((_, job)) = g.0.pop_first() {
                        drop(g);
                        job();
                        g = lock(&self.heap);
                    }
                }
                Some(at) => g = self.cv.wait_timeout(g, at - now).unwrap_or_else(|p| p.into_inner()).0,
                None => g = self.cv.wait(g).unwrap_or_else(|p| p.into_inner()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    #[test]
    fn serial_queue_keeps_order_while_the_pool_runs_others() {
        let pool = Pool::new(4, "t");
        let q = Arc::new(SerialQueue::default());
        let seen = Arc::new(Mutex::new(Vec::new()));
        for i in 0..200 {
            let seen = seen.clone();
            q.push(&pool, move || lock(&seen).push(i));
        }
        let slots = Slots::new(1);
        slots.acquire();
        let done = Arc::new(AtomicU32::new(0));
        let d = done.clone();
        pool.submit(move || {
            d.fetch_add(1, Ordering::SeqCst);
        });
        pool.shutdown(Instant::now() + Duration::from_secs(10));
        assert_eq!(*lock(&seen), (0..200).collect::<Vec<_>>());
        assert_eq!(done.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn exactly_one_answer_per_call() {
        let read = CallState::new(false);
        assert!(read.start());
        assert!(read.claim_early(), "a running read may be cancelled");
        assert!(!read.finish(), "then its own result is dropped");
        let write = CallState::new(true);
        assert!(write.start());
        assert!(!write.claim_early(), "a running write is never answered early");
        assert!(write.finish());
        let queued = CallState::new(true);
        assert!(queued.claim_early(), "a queued write may be cancelled");
        assert!(!queued.start(), "and then never runs");
    }

    #[test]
    fn slots_block_at_the_limit_and_timers_fire_in_order() {
        let slots = Arc::new(Slots::new(2));
        slots.acquire();
        slots.acquire();
        let s = slots.clone();
        let t = std::thread::spawn(move || {
            s.acquire();
            s.peak()
        });
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(slots.in_flight(), 2, "the third acquire waits");
        slots.release();
        assert_eq!(t.join().unwrap(), 2);
        assert!(!slots.wait_idle(Duration::from_millis(10)));
        slots.release();
        slots.release();
        assert!(slots.wait_idle(Duration::from_millis(10)));
        let timers = Timers::start();
        let order = Arc::new(Mutex::new(Vec::new()));
        let now = Instant::now();
        for (i, ms) in [(2, 60u64), (1, 20), (3, 100)] {
            let order = order.clone();
            timers.at(now + Duration::from_millis(ms), move || lock(&order).push(i));
        }
        std::thread::sleep(Duration::from_millis(200));
        timers.stop();
        assert_eq!(*lock(&order), vec![1, 2, 3]);
    }
}
