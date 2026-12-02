//! Writer lanes (storage §7.3): every write to an agent store goes through that agent's lane, so
//! one store has exactly one writer and different agents commit in parallel.
//!
//! The engine is synchronous, so a lane has no thread of its own: the caller that finds its lane
//! idle becomes the lane's runner and drains the queue in **group commits** (up to `max_batch`
//! operations, by priority, then arrival), one transaction per batch with a savepoint per
//! operation, so a refused or failing operation rolls back alone. Callers that find the lane busy
//! wait; their operation rides in the runner's next batch. The answer of each operation is
//! released only after its batch committed.

use std::collections::{HashMap, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex};

use crate::error::ApiError;
use crate::storage::{AgentId, Revision, Store, WriteOpts, WriteTxn};

/// Priorities inside a lane (storage §7.3): acknowledgements first, then other foreground
/// writes, then pipeline stage commits, then maintenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Maintenance = 0,
    Pipeline = 1,
    Foreground = 2,
    Ack = 3,
}

type Op = Box<dyn FnOnce(&mut dyn WriteTxn) -> bool + Send>;

struct Queued {
    ticket: u64,
    priority: Priority,
    store: Arc<dyn Store>,
    op: Op,
}

#[derive(Default)]
struct LaneState {
    queue: VecDeque<Queued>,
    running: bool,
    next_ticket: u64,
    done: HashMap<u64, Result<Revision, ApiError>>,
}

#[derive(Default)]
struct Lane {
    state: Mutex<LaneState>,
    cv: Condvar,
}

/// Counters for tests and status.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LaneStats {
    pub batches: u64,
    pub ops: u64,
}

/// The lanes of every agent.
pub struct Lanes {
    lanes: Mutex<HashMap<AgentId, Arc<Lane>>>,
    stats: Mutex<LaneStats>,
    max_queue: usize,
    max_batch: usize,
}

impl Lanes {
    pub fn new(max_queue: usize, max_batch: usize) -> Self {
        Self {
            lanes: Mutex::new(HashMap::new()),
            stats: Mutex::new(LaneStats::default()),
            max_queue,
            max_batch: max_batch.max(1),
        }
    }

    pub fn stats(&self) -> LaneStats {
        self.stats.lock().map(|s| *s).unwrap_or_default()
    }

    fn lane(&self, agent: &AgentId) -> Result<Arc<Lane>, ApiError> {
        let mut lanes = self.lanes.lock().map_err(|_| ApiError::internal("lanes lock"))?;
        Ok(lanes.entry(agent.clone()).or_default().clone())
    }

    /// Runs `op` in the agent's lane and returns its result with the batch's revision, once the
    /// batch is committed. An `Err` from `op` rolls back that operation only.
    pub fn submit<T: Send + 'static>(
        &self,
        agent: &AgentId,
        store: Arc<dyn Store>,
        priority: Priority,
        op: impl FnOnce(&mut dyn WriteTxn) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<(T, Revision), ApiError> {
        let slot: Arc<Mutex<Option<Result<T, ApiError>>>> = Arc::new(Mutex::new(None));
        let out = slot.clone();
        let boxed: Op = Box::new(move |txn: &mut dyn WriteTxn| {
            let r = op(txn);
            let ok = r.is_ok();
            if let Ok(mut s) = out.lock() {
                *s = Some(r);
            }
            ok
        });
        let lane = self.lane(agent)?;
        let ticket = {
            let mut st = lane.state.lock().map_err(|_| ApiError::internal("lane lock"))?;
            if st.queue.len() >= self.max_queue {
                return Err(ApiError::busy(100));
            }
            st.next_ticket += 1;
            let ticket = st.next_ticket;
            st.queue.push_back(Queued {
                ticket,
                priority,
                store,
                op: boxed,
            });
            ticket
        };
        let batch = self.wait(&lane, ticket)?;
        let revision = batch?;
        let result = slot.lock().map_err(|_| ApiError::internal("lane slot"))?.take();
        match result {
            Some(Ok(v)) => Ok((v, revision)),
            Some(Err(e)) => Err(e),
            None => Err(ApiError::internal("a lane operation produced no result")),
        }
    }

    /// Waits for `ticket`, running batches whenever the lane is idle.
    fn wait(&self, lane: &Lane, ticket: u64) -> Result<Result<Revision, ApiError>, ApiError> {
        let mut st = lane.state.lock().map_err(|_| ApiError::internal("lane lock"))?;
        loop {
            if let Some(r) = st.done.remove(&ticket) {
                return Ok(r);
            }
            if st.running {
                st = lane.cv.wait(st).map_err(|_| ApiError::internal("lane lock"))?;
                continue;
            }
            st.running = true;
            let batch = take_batch(&mut st.queue, self.max_batch);
            drop(st);
            let tickets: Vec<u64> = batch.iter().map(|q| q.ticket).collect();
            let n = batch.len() as u64;
            let outcome = catch_unwind(AssertUnwindSafe(|| run_batch(batch)))
                .unwrap_or_else(|_| Err(ApiError::internal("a lane operation panicked")));
            if let Ok(mut s) = self.stats.lock() {
                s.batches += 1;
                s.ops += n;
            }
            st = lane.state.lock().map_err(|_| ApiError::internal("lane lock"))?;
            for t in tickets {
                st.done.insert(t, outcome.clone());
            }
            st.running = false;
            lane.cv.notify_all();
        }
    }
}

/// The next batch: highest priority first, arrival order within a priority.
fn take_batch(queue: &mut VecDeque<Queued>, max: usize) -> Vec<Queued> {
    let mut all: Vec<Queued> = queue.drain(..).collect();
    all.sort_by(|a, b| b.priority.cmp(&a.priority).then(a.ticket.cmp(&b.ticket)));
    let rest = if all.len() > max { all.split_off(max) } else { Vec::new() };
    let mut rest = rest;
    rest.sort_by_key(|q| q.ticket);
    queue.extend(rest);
    all
}

/// One transaction for the batch, a savepoint per operation.
fn run_batch(batch: Vec<Queued>) -> Result<Revision, ApiError> {
    let Some(store) = batch.first().map(|q| q.store.clone()) else {
        return Err(ApiError::internal("empty batch"));
    };
    let background = batch.iter().all(|q| q.priority <= Priority::Pipeline);
    let mut txn = store.write(WriteOpts { background })?;
    for q in batch {
        let sp = txn.savepoint()?;
        if !(q.op)(&mut *txn) {
            txn.rollback_to(sp)?;
        }
    }
    Ok(txn.commit()?)
}
