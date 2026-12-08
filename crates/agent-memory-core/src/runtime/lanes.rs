//! Writer lanes (storage §7.3): every write to an agent store goes through that agent's lane, so
//! one store has exactly one writer and different agents commit in parallel.
//!
//! The engine is synchronous, so a lane has no thread of its own: the caller that finds its lane
//! idle becomes the lane's runner and drains the queue in **group commits** (up to `max_batch`
//! operations, by priority, then arrival), one transaction per batch with a savepoint per
//! operation, so a refused or failing operation rolls back alone. Callers that find the lane busy
//! wait; their operation rides in the runner's next batch. The answer of each operation is
//! released only after its batch committed.
//!
//! **Durable commits, design A** (storage §7.3): a foreground batch's durable `COMMIT` is handed to
//! the [`CommitPool`] and the runner thread never waits on the fsync itself; the lane stays busy
//! until the commit returns (a store has one writer connection), the next batch forms meanwhile,
//! and the pool thread releases the batch's answers. Background batches (pipeline, maintenance)
//! commit on the lane with `synchronous = NORMAL` and nothing waits for their sync.

use std::collections::{HashMap, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex};

use crate::error::ApiError;
use crate::runtime::commit_pool::CommitPool;
use crate::storage::{AgentId, CommitStep, Revision, Store, WalTicket, WriteOpts, WriteTxn};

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

/// A batch committed under design B, waiting for its WAL sync (P1a-A4).
struct SyncSlot {
    id: u64,
    tickets: Vec<u64>,
    outcome: Option<Result<Revision, ApiError>>,
}

#[derive(Default)]
struct LaneState {
    queue: VecDeque<Queued>,
    running: bool,
    next_ticket: u64,
    done: HashMap<u64, Result<Revision, ApiError>>,
    /// Design B: batches committed and not yet answered, in commit order. Answers are released
    /// from the front only, so acknowledgements leave in commit order.
    syncing: VecDeque<SyncSlot>,
    sync_next: u64,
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
    pool: Arc<CommitPool>,
}

/// How a batch ended on the lane thread.
enum BatchEnd {
    Committed(Result<Revision, ApiError>),
    Durable(Box<dyn FnOnce() -> Result<Revision, crate::storage::StoreError> + Send>),
    /// Design B: committed `NORMAL`; the WAL-sync stage answers (P1a-A4).
    Synced(Revision, WalTicket),
}

impl Lanes {
    pub fn new(max_queue: usize, max_batch: usize, pool: Arc<CommitPool>) -> Self {
        Self {
            lanes: Mutex::new(HashMap::new()),
            stats: Mutex::new(LaneStats::default()),
            max_queue,
            max_batch: max_batch.max(1),
            pool,
        }
    }

    pub fn stats(&self) -> LaneStats {
        self.stats.lock().map(|s| *s).unwrap_or_default()
    }

    /// True when the agent's lane has nothing queued and no batch running (the background
    /// migrator yields to foreground work, storage §13).
    pub fn is_idle(&self, agent: &AgentId) -> bool {
        let lane = match self.lanes.lock() {
            Ok(l) => l.get(agent).cloned(),
            Err(_) => return false,
        };
        match lane {
            None => true,
            Some(l) => l
                .state
                .lock()
                .map(|s| !s.running && s.queue.is_empty() && s.syncing.is_empty())
                .unwrap_or(false),
        }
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
        let batch = self.wait(lane, ticket)?;
        let revision = batch?;
        let result = slot.lock().map_err(|_| ApiError::internal("lane slot"))?.take();
        match result {
            Some(Ok(v)) => Ok((v, revision)),
            Some(Err(e)) => Err(e),
            None => Err(ApiError::internal("a lane operation produced no result")),
        }
    }

    /// Waits for `ticket`, running batches whenever the lane is idle.
    fn wait(&self, lane: Arc<Lane>, ticket: u64) -> Result<Result<Revision, ApiError>, ApiError> {
        let mut st = lane.state.lock().map_err(|_| ApiError::internal("lane lock"))?;
        loop {
            if let Some(r) = st.done.remove(&ticket) {
                return Ok(r);
            }
            if st.running || st.queue.is_empty() {
                st = lane.cv.wait(st).map_err(|_| ApiError::internal("lane lock"))?;
                continue;
            }
            st.running = true;
            let batch = take_batch(&mut st.queue, self.max_batch);
            drop(st);
            let tickets: Vec<u64> = batch.iter().map(|q| q.ticket).collect();
            // The batch's store stays referenced until its answers are released, so the store
            // manager never evicts a store with a commit in flight (storage §7.2).
            let keep = batch.first().map(|q| q.store.clone());
            if let Ok(mut s) = self.stats.lock() {
                s.batches += 1;
                s.ops += tickets.len() as u64;
            }
            let end = catch_unwind(AssertUnwindSafe(|| run_batch(batch)))
                .unwrap_or_else(|_| BatchEnd::Committed(Err(ApiError::internal("a lane operation panicked"))));
            match end {
                BatchEnd::Committed(outcome) => {
                    // The store is idle again before the answers leave: the next request sees it evictable.
                    drop(keep);
                    release(&lane, &tickets, outcome);
                }
                BatchEnd::Synced(revision, wal) => {
                    // The store's writer is free at once: its next batch commits while this one
                    // syncs. The answers leave in commit order, after the sync.
                    let id = {
                        let mut st = lane.state.lock().map_err(|_| ApiError::internal("lane lock"))?;
                        let id = st.sync_next;
                        st.sync_next += 1;
                        st.syncing.push_back(SyncSlot {
                            id,
                            tickets,
                            outcome: None,
                        });
                        st.running = false;
                        lane.cv.notify_all();
                        id
                    };
                    let lane2 = lane.clone();
                    self.pool.run(Box::new(move || {
                        let outcome = catch_unwind(AssertUnwindSafe(|| wal.stage.wait_durable(wal.seq)))
                            .unwrap_or_else(|_| {
                                Err(crate::storage::StoreError::new(
                                    crate::storage::StoreErrorKind::Io,
                                    "wal sync panicked",
                                ))
                            })
                            .map(|()| revision)
                            .map_err(ApiError::from);
                        // The store is idle again before the answers leave: the next request sees it evictable.
                        drop(keep);
                        finish_sync(&lane2, id, outcome);
                    }));
                }
                BatchEnd::Durable(commit) => {
                    let lane2 = lane.clone();
                    self.pool.run(Box::new(move || {
                        let outcome = catch_unwind(AssertUnwindSafe(commit))
                            .unwrap_or_else(|_| {
                                Err(crate::storage::StoreError::new(
                                    crate::storage::StoreErrorKind::Io,
                                    "commit panicked",
                                ))
                            })
                            .map_err(ApiError::from);
                        // The store is idle again before the answers leave: the next request sees it evictable.
                        drop(keep);
                        release(&lane2, &tickets, outcome);
                    }));
                }
            }
            st = lane.state.lock().map_err(|_| ApiError::internal("lane lock"))?;
        }
    }
}

/// Records a synced batch's outcome and answers every batch at the front of the lane's queue
/// whose sync is done, in commit order.
fn finish_sync(lane: &Lane, id: u64, outcome: Result<Revision, ApiError>) {
    let mut st = lane.state.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(slot) = st.syncing.iter_mut().find(|s| s.id == id) {
        slot.outcome = Some(outcome);
    }
    while st.syncing.front().is_some_and(|s| s.outcome.is_some()) {
        if let Some(slot) = st.syncing.pop_front() {
            let outcome = slot.outcome.unwrap_or_else(|| Err(ApiError::internal("no outcome")));
            for t in slot.tickets {
                st.done.insert(t, outcome.clone());
            }
        }
    }
    lane.cv.notify_all();
}

/// Answers a batch's operations and frees the lane for its next batch.
fn release(lane: &Lane, tickets: &[u64], outcome: Result<Revision, ApiError>) {
    let mut st = lane.state.lock().unwrap_or_else(|e| e.into_inner());
    for t in tickets {
        st.done.insert(*t, outcome.clone());
    }
    st.running = false;
    lane.cv.notify_all();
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

/// One transaction for the batch, a savepoint per operation; a foreground batch's durable commit
/// is returned for the commit pool.
fn run_batch(batch: Vec<Queued>) -> BatchEnd {
    let Some(store) = batch.first().map(|q| q.store.clone()) else {
        return BatchEnd::Committed(Err(ApiError::internal("empty batch")));
    };
    let background = batch.iter().all(|q| q.priority <= Priority::Pipeline);
    let run = || -> Result<CommitStep, ApiError> {
        let mut txn = store.write(WriteOpts { background })?;
        for q in batch {
            let sp = txn.savepoint()?;
            if !(q.op)(&mut *txn) {
                txn.rollback_to(sp)?;
            }
        }
        Ok(txn.prepare_commit()?)
    };
    match run() {
        Ok(CommitStep::Committed(rev)) => BatchEnd::Committed(Ok(rev)),
        Ok(CommitStep::Durable(commit)) => BatchEnd::Durable(commit),
        Ok(CommitStep::Synced { revision, wal }) => BatchEnd::Synced(revision, wal),
        Err(e) => BatchEnd::Committed(Err(e)),
    }
}
