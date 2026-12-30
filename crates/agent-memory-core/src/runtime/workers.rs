//! The pipeline worker pool (ingestion §3.5, server and CLI §3): `N` threads serve the agents'
//! stage jobs round-robin, one claim round per turn, so one busy agent cannot starve the others.
//! Within an agent, jobs run by priority (`100 + 800 · S`, `admin` and `person` sources +100;
//! the claim orders by it).
//!
//! An agent is queued once however often it is notified; a notification that arrives while a
//! worker runs the agent's round makes the agent run again. After a round that claimed jobs the
//! agent goes to the back of the queue. The first time the pool meets an agent it releases the
//! leases an earlier process left behind (lease reclaim at start), so interrupted jobs run again
//! at once instead of after their lease expires.
//!
//! Embedding is done by the pipeline threads but gated to `embedding.background_threads` at a
//! time ([`Gate`]), so a pool of several workers cannot starve the foreground query embedder.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::engine::Engine;
use crate::pipeline::due::Due;
use crate::runtime::lanes::Priority;
use crate::storage::{AgentId, JobKind, Store};

/// Hears a failed round: the agent and the error.
type ErrorHook = Arc<dyn Fn(&str, &crate::error::ApiError) + Send + Sync>;

/// A counting semaphore.
pub struct Gate {
    state: Mutex<usize>,
    cv: Condvar,
    limit: usize,
}

/// Held while a gated section runs.
pub struct GateGuard<'a>(&'a Gate);

impl Gate {
    pub fn new(limit: usize) -> Self {
        Self {
            state: Mutex::new(0),
            cv: Condvar::new(),
            limit: limit.max(1),
        }
    }

    pub fn enter(&self) -> GateGuard<'_> {
        let mut n = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while *n >= self.limit {
            n = self.cv.wait(n).unwrap_or_else(|e| e.into_inner());
        }
        *n += 1;
        GateGuard(self)
    }

    /// Sections running now.
    pub fn active(&self) -> usize {
        *self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for GateGuard<'_> {
    fn drop(&mut self) {
        let mut n = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        *n -= 1;
        self.0.cv.notify_one();
    }
}

#[derive(Default)]
struct State {
    /// Agents waiting for a turn, in order.
    order: VecDeque<AgentId>,
    /// The agents in `order`.
    queued: HashSet<AgentId>,
    /// Agents a worker is running now.
    running: HashSet<AgentId>,
    /// Notified while running: run again.
    again: HashSet<AgentId>,
    /// Agents that need a round at a certain time, whoever asks for one before.
    later: HashMap<AgentId, Instant>,
    /// Agents met since the start (lease reclaim done).
    seen: HashSet<AgentId>,
    stop: bool,
}

impl State {
    /// Queues the agents whose time has come; returns how long it is until the next one's.
    fn queue_due(&mut self) -> Option<Duration> {
        let now = Instant::now();
        let due: Vec<AgentId> = self.later.iter().filter(|(_, at)| **at <= now).map(|(a, _)| a.clone()).collect();
        for a in &due {
            self.later.remove(a);
            if self.running.contains(a) {
                self.again.insert(a.clone());
            } else if self.queued.insert(a.clone()) {
                self.order.push_back(a.clone());
            }
        }
        self.later.values().min().map(|at| at.saturating_duration_since(now))
    }
}

struct Shared {
    engine: Arc<Engine>,
    state: Mutex<State>,
    cv: Condvar,
    rounds: AtomicU64,
    failing: AtomicBool,
}

/// The pool; stopping it waits for the rounds in flight.
pub struct PipelinePool {
    shared: Arc<Shared>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    on_error: ErrorHook,
    /// What the sweep knows of the agents' next jobs.
    due: Mutex<Due>,
}

impl PipelinePool {
    /// Starts `workers` threads (at least 1). `on_error` hears a failed round (the server logs it).
    pub fn start(
        engine: Arc<Engine>,
        workers: usize,
        on_error: impl Fn(&str, &crate::error::ApiError) + Send + Sync + 'static,
    ) -> PipelinePool {
        let shared = Arc::new(Shared {
            engine,
            state: Mutex::new(State::default()),
            cv: Condvar::new(),
            rounds: AtomicU64::new(0),
            failing: AtomicBool::new(false),
        });
        let on_error: ErrorHook = Arc::new(on_error);
        let threads = (0..workers.max(1))
            .map(|i| {
                let sh = shared.clone();
                let on_error = on_error.clone();
                std::thread::Builder::new()
                    .name(format!("pipeline-{i}"))
                    .spawn(move || worker(sh, on_error))
                    .expect("spawn a pipeline worker")
            })
            .collect();
        PipelinePool {
            shared,
            threads: Mutex::new(threads),
            on_error,
            due: Mutex::default(),
        }
    }

    /// Queues the agent for a round (after a write, or by the sweep).
    pub fn notify(&self, agent: &str) {
        let mut st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.stop {
            return;
        }
        let agent = agent.to_string();
        if st.running.contains(&agent) {
            st.again.insert(agent);
        } else if st.queued.insert(agent.clone()) {
            st.order.push_back(agent);
        }
        self.shared.cv.notify_one();
    }

    /// Queues the agent the first time this process sees it.
    pub fn first_touch(&self, agent: &str) {
        let first = {
            let mut st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            st.seen.insert(agent.to_string())
        };
        if first {
            // Reclaim before the first round; a failure only delays the leases' expiry.
            if let Err(e) = release_stale_leases(&self.shared.engine, &agent.to_string()) {
                (self.on_error)(agent, &e);
            }
            self.notify(agent);
        }
    }

    /// Queues every agent this pool has met that has a job whose time has come (a retry, a lease that
    /// expired): the scheduler's periodic sweep. It opens no store that has nothing to do.
    pub fn sweep(&self) {
        let agents: Vec<AgentId> = self
            .shared
            .state
            .lock()
            .map(|s| s.seen.iter().cloned().collect())
            .unwrap_or_default();
        let mut kinds = crate::pipeline::claimable(&self.shared.engine);
        kinds.push(JobKind::ForgetPerson);
        let mut due = self.due.lock().unwrap_or_else(|e| e.into_inner());
        for a in agents {
            if due.is_due(&self.shared.engine, &a, &kinds).unwrap_or(false) {
                self.notify(&a);
            }
        }
    }

    /// The agents this pool has met since it started.
    pub fn seen(&self) -> Vec<AgentId> {
        self.shared
            .state
            .lock()
            .map(|s| s.seen.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Agents waiting or running.
    pub fn backlog(&self) -> usize {
        self.shared.state.lock().map(|s| s.queued.len() + s.running.len()).unwrap_or(0)
    }

    /// Rounds run so far.
    pub fn rounds(&self) -> u64 {
        self.shared.rounds.load(Ordering::SeqCst)
    }

    /// Whether the last round failed (the next success clears it).
    pub fn failing(&self) -> bool {
        self.shared.failing.load(Ordering::SeqCst)
    }

    /// Waits until no agent is queued or running (tests, shutdown), up to `timeout`.
    pub fn idle(&self, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            if self.backlog() == 0 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        self.backlog() == 0
    }

    /// Stops the workers after the rounds in flight; queued agents are dropped (their jobs stay
    /// in the stores and run after the next start).
    pub fn stop(&self) {
        self.halt();
        for t in self.take_threads() {
            let _ = t.join();
        }
    }

    /// [`Self::stop`], without waiting for a round that takes longer than `until`: its jobs run again.
    pub fn stop_by(&self, until: Instant) {
        self.halt();
        join_by(self.take_threads(), until);
    }

    fn take_threads(&self) -> Vec<JoinHandle<()>> {
        self.threads.lock().map(|mut t| std::mem::take(&mut *t)).unwrap_or_default()
    }

    fn halt(&self) {
        {
            let mut st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            st.stop = true;
            st.order.clear();
            st.queued.clear();
            st.later.clear();
        }
        self.shared.cv.notify_all();
    }
}

impl Drop for PipelinePool {
    fn drop(&mut self) {
        self.stop();
    }
}

/// When a move to one space goes on after a fault, if no round comes before.
const RETRY: Duration = Duration::from_secs(60);

fn worker(sh: Arc<Shared>, on_error: ErrorHook) {
    loop {
        let agent = {
            let mut st = sh.state.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if st.stop {
                    return;
                }
                let rest = st.queue_due();
                if let Some(a) = st.order.pop_front() {
                    st.queued.remove(&a);
                    st.running.insert(a.clone());
                    if rest.is_some() {
                        // This round may be long: another worker watches the time.
                        sh.cv.notify_one();
                    }
                    break a;
                }
                st = match rest {
                    Some(rest) => sh.cv.wait_timeout(st, rest).unwrap_or_else(|e| e.into_inner()).0,
                    None => sh.cv.wait(st).unwrap_or_else(|e| e.into_inner()),
                };
            }
        };
        let ran = crate::pipeline::worker_round(&sh.engine, &agent);
        // Apart from the jobs, so that a fault in it holds up none of them.
        let moved = match ran {
            Ok(_) => crate::pipeline::spaces::turn(&sh.engine, &agent),
            Err(_) => Ok(None),
        };
        sh.rounds.fetch_add(1, Ordering::SeqCst);
        let fault = ran.as_ref().err().or(moved.as_ref().err());
        sh.failing.store(fault.is_some(), Ordering::SeqCst);
        if let Some(e) = fault {
            on_error(&agent, e);
        }
        let more = ran.is_ok_and(|n| n > 0);
        let next = moved.unwrap_or_else(|_| Some(Instant::now() + RETRY));
        let mut st = sh.state.lock().unwrap_or_else(|e| e.into_inner());
        st.running.remove(&agent);
        let again = st.again.remove(&agent);
        if st.stop {
            continue;
        }
        if let Some(at) = next {
            st.later.insert(agent.clone(), at);
        }
        if (more || again) && st.queued.insert(agent.clone()) {
            st.order.push_back(agent);
            sh.cv.notify_one();
        }
    }
}

/// Waits until `until` for `threads` to end, and leaves the others to end with the process. A model may think
/// for a minute; what it was asked is asked again after the next start.
pub fn join_by(threads: impl IntoIterator<Item = JoinHandle<()>>, until: Instant) {
    for t in threads {
        while !t.is_finished() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        if t.is_finished() {
            let _ = t.join();
        }
    }
}

/// Releases the leases of the in-process worker that an earlier process left in the store.
pub fn release_stale_leases(engine: &Engine, agent: &AgentId) -> Result<u64, crate::error::ApiError> {
    let Some((_, store)) = engine.stores.active(agent)? else {
        return Ok(0);
    };
    release(engine, agent, store, &[crate::pipeline::WORKER])
}

/// Releases the leases of every worker of this process, which is about to end.
pub(crate) fn release_all_leases(engine: &Engine, agent: &AgentId) -> Result<u64, crate::error::ApiError> {
    let Some((_, store)) = engine.stores.active(agent)? else {
        return Ok(0);
    };
    release(
        engine,
        agent,
        store,
        &[crate::pipeline::WORKER, crate::pipeline::distill::WORKER_ID],
    )
}

fn release(
    engine: &Engine,
    agent: &AgentId,
    store: Arc<dyn Store>,
    workers: &'static [&'static str],
) -> Result<u64, crate::error::ApiError> {
    let (n, _) = engine.lanes.submit(agent, store, Priority::Pipeline, move |txn| {
        let mut n = 0;
        for w in workers {
            n += txn.release_leases(w.as_ref())?;
        }
        Ok(n)
    })?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_rests_gets_a_turn_on_a_busy_server_too() {
        let (now, soon) = (Instant::now(), Duration::from_secs(60));
        let name = |a: &str| a.to_string();
        let mut st = State {
            order: [name("busy")].into(),
            queued: [name("busy")].into(),
            running: [name("runs")].into(),
            later: [(name("due"), now), (name("runs"), now), (name("rests"), now + soon)].into(),
            ..State::default()
        };
        let rest = st.queue_due().unwrap();
        assert!(rest <= soon && rest > soon / 2, "{rest:?}");
        assert_eq!(st.order, [name("busy"), name("due")]);
        assert!(st.again.contains("runs") && st.later.len() == 1);
    }

    #[test]
    fn the_gate_bounds_concurrent_sections() {
        let g = Arc::new(Gate::new(2));
        let peak = Arc::new(AtomicU64::new(0));
        let now = Arc::new(AtomicU64::new(0));
        let hs: Vec<_> = (0..8)
            .map(|_| {
                let (g, peak, now) = (g.clone(), peak.clone(), now.clone());
                std::thread::spawn(move || {
                    let _in = g.enter();
                    let n = now.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(n, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(10));
                    now.fetch_sub(1, Ordering::SeqCst);
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        assert!(peak.load(Ordering::SeqCst) <= 2);
        assert_eq!(g.active(), 0);
    }
}
