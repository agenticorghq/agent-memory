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
//!
//! **Slicing** (P1a A2, storage §7.3): a background operation submitted with
//! [`Lanes::submit_sliced`] works through its items one at a time; while foreground work waits,
//! its batch ends after [`SLICE`] (5 ms) and the rest of the items ride in the next batch, so a
//! foreground acknowledgement waits for at most one short background slice.

use std::collections::{HashMap, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

use crate::error::ApiError;
use crate::runtime::commit_pool::CommitPool;
use crate::storage::{AgentId, CommitStep, Revision, Store, WalTicket, WriteOpts, WriteTxn};

/// Priorities inside a lane (storage §7.3): acknowledgements first, then other foreground
/// writes, then pipeline stage commits, then maintenance, then the side effects of reads
/// (ingestion §3.8: the lowest, below maintenance).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    SideEffect = 0,
    Maintenance = 1,
    Pipeline = 2,
    Foreground = 3,
    Ack = 4,
}

/// How long a background batch runs while foreground work waits (storage §7.3: ≤ 5 ms).
pub const SLICE: Duration = Duration::from_millis(5);

type Op = Box<dyn FnOnce(&mut dyn WriteTxn) -> bool + Send>;

/// One call of a sliced operation: it has done one item and more remain, or it is finished
/// (`true`: keep its writes, `false`: roll back this batch's part of them).
enum Slice {
    More,
    Done(bool),
}
type SlicedOp = Box<dyn FnMut(&mut dyn WriteTxn) -> Slice + Send>;

enum Work {
    Once(Op),
    Sliced(SlicedOp),
}

struct Queued {
    ticket: u64,
    priority: Priority,
    store: Arc<dyn Store>,
    op: Work,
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
    /// Batches committed so far, also those that failed.
    written: u64,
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
    lanes: RwLock<HashMap<AgentId, Arc<Lane>>>,
    batches: AtomicU64,
    ops: AtomicU64,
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
            lanes: RwLock::new(HashMap::new()),
            batches: AtomicU64::new(0),
            ops: AtomicU64::new(0),
            max_queue,
            max_batch: max_batch.max(1),
            pool,
        }
    }

    pub fn stats(&self) -> LaneStats {
        LaneStats {
            batches: self.batches.load(Ordering::Relaxed),
            ops: self.ops.load(Ordering::Relaxed),
        }
    }

    /// Operations waiting in the agent's lane (side effects are dropped past 1,024, ingestion §3.8).
    pub fn queued(&self, agent: &AgentId) -> usize {
        let lane = match self.lanes.read() {
            Ok(l) => l.get(agent).cloned(),
            Err(_) => return 0,
        };
        lane.and_then(|l| l.state.lock().ok().map(|s| s.queue.len())).unwrap_or(0)
    }

    /// True when the agent's lane has nothing queued and no batch running (the background
    /// migrator yields to foreground work, storage §13).
    pub fn is_idle(&self, agent: &AgentId) -> bool {
        let lane = match self.lanes.read() {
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

    /// Changes with every batch that this process commits to the agent's store, once the batch can be read.
    pub fn written(&self, agent: &AgentId) -> u64 {
        let lane = self.lanes.read().unwrap_or_else(|e| e.into_inner()).get(agent).cloned();
        lane.map_or(0, |l| l.state.lock().unwrap_or_else(|e| e.into_inner()).written)
    }

    fn lane(&self, agent: &AgentId) -> Result<Arc<Lane>, ApiError> {
        if let Some(lane) = self.lanes.read().map_err(|_| ApiError::internal("lanes lock"))?.get(agent) {
            return Ok(lane.clone());
        }
        let mut lanes = self.lanes.write().map_err(|_| ApiError::internal("lanes lock"))?;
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
        let boxed = Work::Once(Box::new(move |txn: &mut dyn WriteTxn| {
            let r = op(txn);
            let ok = r.is_ok();
            if let Ok(mut s) = out.lock() {
                *s = Some(r);
            }
            ok
        }));
        let revision = self.run(agent, store, priority, boxed)?;
        let result = slot.lock().map_err(|_| ApiError::internal("lane slot"))?.take();
        match result {
            Some(Ok(v)) => Ok((v, revision)),
            Some(Err(e)) => Err(e),
            None => Err(ApiError::internal("a lane operation produced no result")),
        }
    }

    /// Runs `step` once per item, in the agent's lane, as one operation that the lane may cut
    /// into slices: while foreground work waits, a background batch ends after [`SLICE`] and the
    /// remaining items run in the next batch (so each slice commits separately). `step` does its
    /// own per-item savepoints. Returns the items' results; the revision is the last slice's. A
    /// failing item fails the call; the slices already committed stay.
    pub fn submit_sliced<I: Send + 'static, T: Send + 'static>(
        &self,
        agent: &AgentId,
        store: Arc<dyn Store>,
        priority: Priority,
        items: Vec<I>,
        mut step: impl FnMut(&mut dyn WriteTxn, I) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<(Vec<T>, Revision), ApiError> {
        type Slot<T> = Arc<Mutex<(Vec<T>, Option<ApiError>)>>;
        let slot: Slot<T> = Arc::new(Mutex::new((Vec::new(), None)));
        let out = slot.clone();
        let mut rest: VecDeque<I> = items.into();
        let boxed = Work::Sliced(Box::new(move |txn: &mut dyn WriteTxn| {
            let Some(item) = rest.pop_front() else {
                return Slice::Done(true);
            };
            let r = step(txn, item);
            let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
            match r {
                Ok(v) => {
                    o.0.push(v);
                    if rest.is_empty() {
                        Slice::Done(true)
                    } else {
                        Slice::More
                    }
                }
                Err(e) => {
                    o.1 = Some(e);
                    Slice::Done(false)
                }
            }
        }));
        let revision = self.run(agent, store, priority, boxed)?;
        let mut o = slot.lock().map_err(|_| ApiError::internal("lane slot"))?;
        match o.1.take() {
            Some(e) => Err(e),
            None => Ok((std::mem::take(&mut o.0), revision)),
        }
    }

    fn run(&self, agent: &AgentId, store: Arc<dyn Store>, priority: Priority, work: Work) -> Result<Revision, ApiError> {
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
                op: work,
            });
            ticket
        };
        self.wait(lane, ticket)?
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
            self.batches.fetch_add(1, Ordering::Relaxed);
            self.ops.fetch_add(tickets.len() as u64, Ordering::Relaxed);
            let foreground_waiting = || {
                lane.state
                    .lock()
                    .map(|s| s.queue.iter().any(|q| q.priority >= Priority::Foreground))
                    .unwrap_or(false)
            };
            let (end, leftover) = match catch_unwind(AssertUnwindSafe(|| run_batch(batch, &foreground_waiting))) {
                Ok(r) => r,
                Err(_) => (
                    BatchEnd::Committed(Err(ApiError::internal("a lane operation panicked"))),
                    Vec::new(),
                ),
            };
            // Operations a slice left unfinished stay queued under their tickets.
            let tickets: Vec<u64> = tickets.into_iter().filter(|t| !leftover.iter().any(|q| q.ticket == *t)).collect();
            match end {
                BatchEnd::Committed(outcome) => {
                    // The store is idle again before the answers leave: the next request sees it evictable.
                    drop(keep);
                    release(&lane, &tickets, outcome, leftover);
                }
                BatchEnd::Synced(revision, wal) => {
                    // The store's writer is free at once: its next batch commits while this one
                    // syncs. The answers leave in commit order, after the sync.
                    let mine = tickets.contains(&ticket);
                    let (id, inline) = {
                        let mut st = lane.state.lock().map_err(|_| ApiError::internal("lane lock"))?;
                        let id = st.sync_next;
                        st.sync_next += 1;
                        st.written += 1;
                        st.syncing.push_back(SyncSlot {
                            id,
                            tickets,
                            outcome: None,
                        });
                        st.queue.extend(leftover);
                        st.running = false;
                        let inline = mine && st.queue.is_empty();
                        lane.cv.notify_all();
                        (id, inline)
                    };
                    if inline {
                        let outcome = {
                            let _permit = self.pool.acquire_permit();
                            catch_unwind(AssertUnwindSafe(|| wal.stage.wait_durable(wal.seq)))
                                .unwrap_or_else(|_| {
                                    Err(crate::storage::StoreError::new(
                                        crate::storage::StoreErrorKind::Io,
                                        "wal sync panicked",
                                    ))
                                })
                                .map(|()| revision)
                                .map_err(ApiError::from)
                        };
                        drop(keep);
                        finish_sync(&lane, id, outcome);
                    } else {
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
                }
                BatchEnd::Durable(commit) => {
                    // When this runner owns a ticket in the batch it must wait for `commit` anyway;
                    // executing inline under a commit-pool permit avoids pool mutex + futex hops.
                    if tickets.contains(&ticket) {
                        let outcome = {
                            let _permit = self.pool.acquire_permit();
                            catch_unwind(AssertUnwindSafe(commit))
                                .unwrap_or_else(|_| {
                                    Err(crate::storage::StoreError::new(
                                        crate::storage::StoreErrorKind::Io,
                                        "commit panicked",
                                    ))
                                })
                                .map_err(ApiError::from)
                        };
                        drop(keep);
                        release(&lane, &tickets, outcome, leftover);
                    } else {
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
                            release(&lane2, &tickets, outcome, leftover);
                        }));
                    }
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
fn release(lane: &Lane, tickets: &[u64], outcome: Result<Revision, ApiError>, leftover: Vec<Queued>) {
    let mut st = lane.state.lock().unwrap_or_else(|e| e.into_inner());
    for t in tickets {
        st.done.insert(*t, outcome.clone());
    }
    st.queue.extend(leftover);
    st.written += 1;
    st.running = false;
    lane.cv.notify_all();
}

/// The next batch: highest priority first, arrival order within a priority.
/// When foreground work is waiting, keep background ops out of the foreground durable transaction
/// so foreground acks never pay for background work or promote background writes to `FULL` sync.
fn take_batch(queue: &mut VecDeque<Queued>, max: usize) -> Vec<Queued> {
    let mut all: Vec<Queued> = queue.drain(..).collect();
    all.sort_by(|a, b| b.priority.cmp(&a.priority).then(a.ticket.cmp(&b.ticket)));
    let mut cut = all.len().min(max);
    if all.first().is_some_and(|q| q.priority >= Priority::Foreground) {
        if let Some(bg) = all[..cut].iter().position(|q| q.priority < Priority::Foreground) {
            cut = bg;
        }
    }
    let mut rest = if all.len() > cut { all.split_off(cut) } else { Vec::new() };
    rest.sort_by_key(|q| q.ticket);
    queue.extend(rest);
    all
}

/// One transaction for the batch, a savepoint per operation; a foreground batch's durable commit
/// is returned for the commit pool. A background batch with a sliced operation stops after
/// [`SLICE`] while `foreground_waiting`, returning what is left to run in a later batch.
fn run_batch(batch: Vec<Queued>, foreground_waiting: &dyn Fn() -> bool) -> (BatchEnd, Vec<Queued>) {
    let Some(store) = batch.first().map(|q| q.store.clone()) else {
        return (BatchEnd::Committed(Err(ApiError::internal("empty batch"))), Vec::new());
    };
    let background = batch.iter().all(|q| q.priority <= Priority::Pipeline);
    let has_foreground = batch.iter().any(|q| q.priority >= Priority::Foreground);
    // The background budget starts with the first background operation of the batch: foreground
    // operations run first (the batch is ordered by priority) and are quick.
    let mut bg_started: Option<Instant> = None;
    let mut leftover: Vec<Queued> = Vec::new();
    let run = |leftover: &mut Vec<Queued>| -> Result<CommitStep, ApiError> {
        let mut txn = store.write(WriteOpts { background })?;
        // Single non-sliced operation: skip SAVEPOINT sp1; a failing op rolls back via txn Drop.
        if batch.len() == 1 && matches!(batch[0].op, Work::Once(_)) {
            let Some(q) = batch.into_iter().next() else {
                unreachable!();
            };
            if let Work::Once(op) = q.op {
                if !op(&mut *txn) {
                    drop(txn);
                    return Ok(CommitStep::Committed(Revision(0)));
                }
            }
            return Ok(txn.prepare_commit()?);
        }
        let mut cut = false;
        for q in batch {
            if cut {
                leftover.push(q);
                continue;
            }
            let Queued {
                ticket,
                priority,
                store,
                op,
            } = q;
            let sp = txn.savepoint()?;
            match op {
                Work::Once(op) => {
                    if !op(&mut *txn) {
                        txn.rollback_to(sp)?;
                    }
                }
                Work::Sliced(mut f) => {
                    let started = *bg_started.get_or_insert_with(Instant::now);
                    let finished = loop {
                        match f(&mut *txn) {
                            Slice::Done(ok) => break Some(ok),
                            Slice::More => {
                                if priority <= Priority::Pipeline && started.elapsed() >= SLICE && (has_foreground || foreground_waiting())
                                {
                                    break None;
                                }
                            }
                        }
                    };
                    match finished {
                        Some(true) => {}
                        Some(false) => txn.rollback_to(sp)?,
                        None => {
                            cut = true;
                            leftover.push(Queued {
                                ticket,
                                priority,
                                store,
                                op: Work::Sliced(f),
                            });
                        }
                    }
                }
            }
        }
        Ok(txn.prepare_commit()?)
    };
    let end = match run(&mut leftover) {
        Ok(CommitStep::Committed(rev)) => BatchEnd::Committed(Ok(rev)),
        Ok(CommitStep::Durable(commit)) => BatchEnd::Durable(commit),
        Ok(CommitStep::Synced { revision, wal }) => BatchEnd::Synced(revision, wal),
        Err(e) => BatchEnd::Committed(Err(e)),
    };
    (end, leftover)
}
