//! The reader pool of the fleet (storage §7.2, P1a-A3): up to `readers_per_store` read-only
//! connections per open store, **pooled globally**: the process keeps at most `reader_pool`
//! (default `max_open / 2`) reader connections, kept with the most recently used stores. A store
//! that needs a reader when the global budget is spent takes the idle connection of the least
//! recently used other store; with every reader in use it waits up to 100 ms (a Recall up to 1 s), then answers `Busy`.
//! Recall snapshots have a lower per-store cap so they leave room for ordinary readers.
//! Recalls that wait for a store go in the order they came, and a new one doesn't pass them.
//!
//! Lock order: the budget's lock, then pool locks. Checkout waits on the budget's condition
//! variable with all pool locks released and neither reader capacity nor a Recall slot held.

use std::collections::{BTreeSet, HashMap};
use std::ops::Deref;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use agent_memory_core::storage::{StoreError, StoreErrorKind, READER_BUSY_MESSAGE, READER_WAIT};
use rusqlite::Connection;

#[derive(Default)]
struct BudgetInner {
    /// Reader connections alive in the process (idle and in use).
    live: usize,
    pools: HashMap<u64, Weak<PoolShared>>,
    #[cfg(test)]
    waiting: usize,
}

/// The process-wide reader budget.
pub struct ReaderBudget {
    max: usize,
    inner: Mutex<BudgetInner>,
    cv: Condvar,
    tick: AtomicU64,
    opened: AtomicU64,
    next_id: AtomicU64,
}

impl ReaderBudget {
    pub fn new(max: usize) -> Arc<Self> {
        Arc::new(Self {
            max: max.max(1),
            inner: Mutex::new(BudgetInner::default()),
            cv: Condvar::new(),
            tick: AtomicU64::new(0),
            opened: AtomicU64::new(0),
            next_id: AtomicU64::new(0),
        })
    }

    /// Occupied slots, including temporary maintenance reservations.
    pub fn live(&self) -> usize {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).live
    }

    /// Reader connections opened so far (a reopen after a close counts again; tests, status).
    pub fn opens(&self) -> u64 {
        self.opened.load(Ordering::Relaxed)
    }

    pub fn max(&self) -> usize {
        self.max
    }

    fn pool(self: &Arc<Self>, per_store: usize) -> Arc<PoolShared> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let p = Arc::new(PoolShared {
            id,
            per_store: per_store.max(1),
            budget: self.clone(),
            last_use: AtomicU64::new(self.tick.fetch_add(1, Ordering::Relaxed)),
            state: Mutex::new(PoolState::default()),
        });
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pools
            .insert(id, Arc::downgrade(&p));
        p
    }

    /// Close an idle reader so its global slot can be reused.
    fn evict_idle(g: &BudgetInner, me: u64, deadline: Instant) -> bool {
        while Instant::now() < deadline {
            let mut best: Option<(u64, Arc<PoolShared>)> = None;
            for w in g.pools.values() {
                let Some(p) = w.upgrade() else { continue };
                if p.id == me {
                    continue;
                }
                let has_idle = !p.state.lock().unwrap_or_else(|e| e.into_inner()).idle.is_empty();
                if has_idle {
                    let last = p.last_use.load(Ordering::Relaxed);
                    if best.as_ref().is_none_or(|(l, _)| last < *l) {
                        best = Some((last, p));
                    }
                }
            }
            let Some((_, victim)) = best else {
                return false;
            };
            let taken = {
                let mut st = victim.state.lock().unwrap_or_else(|e| e.into_inner());
                let c = st.idle.pop();
                if c.is_some() {
                    st.live -= 1;
                }
                c
            };
            // Another reader may take the chosen connection without the budget lock.
            if let Some(c) = taken {
                drop(c);
                return true;
            }
        }
        false
    }

    fn reserve_slot(&self, g: &mut BudgetInner, me: u64, deadline: Instant) -> bool {
        if g.live == self.max {
            return Self::evict_idle(g, me, deadline);
        }
        g.live += 1;
        true
    }

    fn acquire<'p>(
        &self,
        pool: &'p PoolShared,
        kind: ReaderKind,
        deadline: Instant,
        mut recall_blocked: bool,
    ) -> Result<ReaderLease<'p>, StoreError> {
        let mut budget = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let turn = self.tick.fetch_add(1, Ordering::Relaxed);
        let _queued = (kind == ReaderKind::Recall).then(|| Queued::new(pool, turn));
        while Instant::now() < deadline {
            {
                let mut state = pool.state.lock().unwrap_or_else(|e| e.into_inner());
                if pool.admits(&state, kind, Some(turn)) {
                    if let Some(c) = state.idle.pop() {
                        return Ok(pool.lease(&mut state, kind, Some(c), recall_blocked));
                    }
                    if state.live < pool.per_store && self.reserve_slot(&mut budget, pool.id, deadline) {
                        state.live += 1;
                        return Ok(pool.lease(&mut state, kind, None, recall_blocked));
                    }
                } else {
                    recall_blocked = true;
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            #[cfg(test)]
            {
                budget.waiting += 1;
            }
            budget = self.cv.wait_timeout(budget, left).unwrap_or_else(|e| e.into_inner()).0;
            #[cfg(test)]
            {
                budget.waiting -= 1;
            }
        }
        Err(StoreError::new(StoreErrorKind::Busy, READER_BUSY_MESSAGE))
    }

    fn release(&self, n: usize) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.live = g.live.saturating_sub(n);
        self.cv.notify_all();
    }

    fn wake(&self) {
        let _g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        // A waiter may still be ineligible for a connection because of its store or its role.
        self.cv.notify_all();
    }
}

#[derive(Default)]
struct PoolState {
    idle: Vec<Connection>,
    /// Connections idle, in use or opening.
    live: usize,
    recall: usize,
    /// The Recalls that wait for a slot, by the budget's clock when they came.
    queue: BTreeSet<u64>,
}

/// A Recall in its store's queue, until it has a slot or gives up.
struct Queued<'p>(&'p PoolShared, u64);

impl<'p> Queued<'p> {
    fn new(pool: &'p PoolShared, turn: u64) -> Self {
        pool.state.lock().unwrap_or_else(|e| e.into_inner()).queue.insert(turn);
        Self(pool, turn)
    }
}

impl Drop for Queued<'_> {
    fn drop(&mut self) {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner()).queue.remove(&self.1);
        // The next one may have looked while this one was still before it. It has the budget's lock when it looks again.
        self.0.budget.cv.notify_all();
    }
}

struct PoolShared {
    id: u64,
    per_store: usize,
    budget: Arc<ReaderBudget>,
    last_use: AtomicU64,
    state: Mutex<PoolState>,
}

impl PoolShared {
    fn recall_limit(&self) -> usize {
        self.per_store.saturating_sub(1).max(1)
    }

    /// Whether a reader may go now. A Recall goes after those with an earlier `turn`, and after all that wait if it has none.
    fn admits(&self, state: &PoolState, kind: ReaderKind, turn: Option<u64>) -> bool {
        let first = || state.queue.first().is_none_or(|first| turn.is_some_and(|turn| turn <= *first));
        kind == ReaderKind::Ordinary || (state.recall < self.recall_limit() && first())
    }

    fn lease(&self, state: &mut PoolState, kind: ReaderKind, conn: Option<Connection>, recall_blocked: bool) -> ReaderLease<'_> {
        state.recall += usize::from(kind == ReaderKind::Recall);
        // A sole Recall slot reflects contention only when this checkout found it occupied.
        let pressured = kind == ReaderKind::Recall && (recall_blocked || (state.recall > 1 && state.recall == self.recall_limit()));
        ReaderLease {
            pool: self,
            kind,
            conn,
            pressured,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReaderKind {
    Ordinary,
    Recall,
}

/// Holds both the reader slot and (for Recall) the long-read permit.
pub(crate) struct ReaderLease<'p> {
    pool: &'p PoolShared,
    kind: ReaderKind,
    conn: Option<Connection>,
    pub(crate) pressured: bool,
}

impl Deref for ReaderLease<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        self.conn.as_ref().expect("checked-out reader")
    }
}

impl Drop for ReaderLease<'_> {
    fn drop(&mut self) {
        let reusable = self
            .conn
            .take()
            .filter(|c| c.is_autocommit() || c.execute_batch("ROLLBACK").is_ok());
        let freed = reusable.is_none();
        let p = self.pool;
        {
            let mut state = p.state.lock().unwrap_or_else(|e| e.into_inner());
            state.recall -= usize::from(self.kind == ReaderKind::Recall);
            if let Some(c) = reusable {
                state.idle.push(c);
            } else {
                state.live -= 1;
            }
        }
        if freed {
            p.budget.release(1);
        } else {
            p.budget.wake();
        }
    }
}

/// One store's readers.
pub struct ReaderPool {
    shared: Arc<PoolShared>,
}

impl ReaderPool {
    pub fn new(budget: &Arc<ReaderBudget>, per_store: usize) -> Self {
        Self {
            shared: budget.pool(per_store),
        }
    }

    /// Temporarily charge an auxiliary connection to unused process capacity.
    /// Never queue, evict a reader or take the last free slot for maintenance.
    pub(crate) fn try_spare(&self) -> Option<impl Drop + '_> {
        struct Spare<'a>(&'a ReaderBudget);
        impl Drop for Spare<'_> {
            fn drop(&mut self) {
                self.0.release(1);
            }
        }
        let budget = &self.shared.budget;
        let mut g = budget.inner.try_lock().ok()?;
        if g.live + 1 >= budget.max {
            return None;
        }
        g.live += 1;
        Some(Spare(budget))
    }

    fn touch(&self) {
        let t = self.shared.budget.tick.fetch_add(1, Ordering::Relaxed);
        self.shared.last_use.store(t, Ordering::Relaxed);
    }

    /// Called with the admission lease already held. Preserve overlap between
    /// lexical search and encoding when a lone Recall has room. Near the cap,
    /// keep one more slot available while another Recall is in progress.
    pub(crate) fn prefers_split_recall(&self) -> bool {
        let pool = &self.shared;
        if pool.per_store == 1 || pool.budget.max() == 1 {
            return true;
        }
        // This is a hint only. Never queue for a lock to decide whether to yield.
        pool.state
            .try_lock()
            .map_or(true, |s| s.recall > 1 && pool.recall_limit().saturating_sub(s.recall) <= 1)
    }

    /// A pooled connection, or a new one from `open` when the store and the process are below
    /// their limits, or one freed within 100 ms; else `Busy`.
    pub fn take(&self, kind: ReaderKind, open: impl FnOnce() -> Result<Connection, StoreError>) -> Result<ReaderLease<'_>, StoreError> {
        self.take_with_wait(kind, READER_WAIT, open)
    }

    pub(crate) fn take_with_wait(
        &self,
        kind: ReaderKind,
        wait: Duration,
        open: impl FnOnce() -> Result<Connection, StoreError>,
    ) -> Result<ReaderLease<'_>, StoreError> {
        let deadline = Instant::now() + wait;
        let p = &self.shared;
        self.touch();
        // An idle connection at this store needs only its local lock.
        let recall_blocked = {
            let mut state = p.state.lock().unwrap_or_else(|e| e.into_inner());
            let admits = p.admits(&state, kind, None);
            if admits {
                if let Some(c) = state.idle.pop() {
                    return Ok(p.lease(&mut state, kind, Some(c), false));
                }
            }
            !admits
        };
        let mut lease = p.budget.acquire(p, kind, deadline, recall_blocked)?;
        if lease.conn.is_none() {
            lease.conn = Some(open()?);
            p.budget.opened.fetch_add(1, Ordering::Relaxed);
        }
        Ok(lease)
    }

    /// Keeps the idle connections for which `keep` answers true (it may change them in place) and
    /// closes the others.
    pub fn retain_idle(&self, keep: impl Fn(&Connection) -> bool) {
        let p = &self.shared;
        let n = {
            let mut g = p.state.lock().unwrap_or_else(|e| e.into_inner());
            let before = g.idle.len();
            g.idle.retain(|c| keep(c));
            let n = before - g.idle.len();
            g.live -= n;
            n
        };
        if n > 0 {
            p.budget.release(n);
        }
    }

    /// This store's reader connections alive now.
    pub fn live(&self) -> usize {
        self.shared.state.lock().unwrap_or_else(|e| e.into_inner()).live
    }
}

impl Drop for ReaderPool {
    fn drop(&mut self) {
        let p = &self.shared;
        let n = {
            let mut g = p.state.lock().unwrap_or_else(|e| e.into_inner());
            let n = g.idle.len();
            g.idle.clear();
            n
        };
        let mut b = p.budget.inner.lock().unwrap_or_else(|e| e.into_inner());
        b.pools.remove(&p.id);
        b.live = b.live.saturating_sub(n);
        p.budget.cv.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    fn checkout(pool: &ReaderPool, kind: ReaderKind) -> ReaderLease<'_> {
        pool.take(kind, || Ok(Connection::open_in_memory().unwrap())).unwrap()
    }

    fn wait_for_sleepers(budget: &ReaderBudget, count: usize) {
        let deadline = Instant::now() + READER_WAIT;
        loop {
            if budget.inner.lock().unwrap().waiting >= count {
                return;
            }
            assert!(Instant::now() < deadline, "expected {count} reader waiters");
            thread::yield_now();
        }
    }

    #[test]
    fn returning_an_ordinary_reader_wakes_its_waiter_with_recalls_still_saturated() {
        let budget = ReaderBudget::new(4);
        let pool = ReaderPool::new(&budget, 2);
        let recall = checkout(&pool, ReaderKind::Recall);
        let ordinary = checkout(&pool, ReaderKind::Ordinary);
        thread::scope(|s| {
            let waiting_recall = s.spawn(|| drop(checkout(&pool, ReaderKind::Recall)));
            let waiting_ordinary = s.spawn(|| drop(checkout(&pool, ReaderKind::Ordinary)));
            wait_for_sleepers(&budget, 2);
            drop(ordinary);
            waiting_ordinary.join().unwrap();
            drop(recall);
            waiting_recall.join().unwrap();
        });
        assert_eq!(budget.opens(), 2);
    }

    fn recall_within(pool: &ReaderPool, seconds: u64) -> Result<ReaderLease<'_>, StoreError> {
        let open = || Ok(Connection::open_in_memory().unwrap());
        pool.take_with_wait(ReaderKind::Recall, Duration::from_secs(seconds), open)
    }

    #[test]
    fn recalls_that_wait_go_in_the_order_they_came() {
        let budget = ReaderBudget::new(8);
        let pool = ReaderPool::new(&budget, 2);
        let (order, held) = (Mutex::new(Vec::new()), checkout(&pool, ReaderKind::Recall));
        let recall = |name: &'static str, seconds: u64| {
            let lease = recall_within(&pool, seconds).unwrap();
            order.lock().unwrap().push(name);
            // Whoever is new while others wait goes last.
            thread::sleep(Duration::from_millis(5));
            drop(lease);
        };
        thread::scope(|s| {
            // How long each may wait makes no difference.
            for (i, (name, seconds)) in [("first", 30), ("second", 10), ("third", 20)].into_iter().enumerate() {
                let recall = &recall;
                s.spawn(move || recall(name, seconds));
                wait_for_sleepers(&budget, i + 1);
            }
            drop(held);
            s.spawn(|| recall("last", 5));
        });
        assert_eq!(*order.lock().unwrap(), ["first", "second", "third", "last"]);
    }

    #[test]
    fn a_recall_that_gave_up_does_not_block_the_next_one() {
        let budget = ReaderBudget::new(8);
        let pool = ReaderPool::new(&budget, 2);
        let held = checkout(&pool, ReaderKind::Recall);
        thread::scope(|s| {
            let gives_up = s.spawn(|| recall_within(&pool, 1).err());
            wait_for_sleepers(&budget, 1);
            let next = s.spawn(|| recall_within(&pool, 5).err());
            wait_for_sleepers(&budget, 2);
            assert_eq!(gives_up.join().unwrap().map(|e| e.kind), Some(StoreErrorKind::Busy));
            drop(held);
            assert_eq!(next.join().unwrap(), None);
        });
    }

    #[test]
    fn two_slots_that_come_free_together_serve_two_recalls() {
        let budget = ReaderBudget::new(8);
        let pool = ReaderPool::new(&budget, 3);
        for _ in 0..200 {
            let held = [checkout(&pool, ReaderKind::Recall), checkout(&pool, ReaderKind::Recall)];
            thread::scope(|s| {
                let waiting = [1, 2].map(|n| {
                    let recall = s.spawn(|| recall_within(&pool, 2));
                    wait_for_sleepers(&budget, n);
                    recall
                });
                drop(held);
                // Both are held to the end, so neither can be woken by the other's return.
                let leases = waiting.map(|recall| recall.join().unwrap());
                assert!(leases.iter().all(Result::is_ok), "a Recall slept next to a free slot");
            });
        }
    }

    #[test]
    fn a_local_return_wakes_a_waiter_even_when_the_global_budget_stays_full() {
        let budget = ReaderBudget::new(2);
        let pool = ReaderPool::new(&budget, 2);
        let other_pool = ReaderPool::new(&budget, 2);
        let ordinary = checkout(&pool, ReaderKind::Ordinary);
        let _other = checkout(&other_pool, ReaderKind::Recall);
        thread::scope(|s| {
            let waiter = s.spawn(|| drop(checkout(&pool, ReaderKind::Recall)));
            wait_for_sleepers(&budget, 1);
            drop(ordinary);
            waiter.join().unwrap();
        });
        assert_eq!(budget.opens(), 2, "the waiter should reuse the local connection");
    }

    #[test]
    fn a_return_at_another_store_wakes_a_waiter_for_global_capacity() {
        let budget = ReaderBudget::new(1);
        let pool = ReaderPool::new(&budget, 2);
        let other_pool = ReaderPool::new(&budget, 2);
        let ordinary = checkout(&pool, ReaderKind::Ordinary);
        thread::scope(|s| {
            let waiter = s.spawn(|| drop(checkout(&other_pool, ReaderKind::Recall)));
            wait_for_sleepers(&budget, 1);
            drop(ordinary);
            waiter.join().unwrap();
        });
        assert_eq!(pool.live(), 0);
        assert_eq!(other_pool.live(), 1);
        assert_eq!(budget.opens(), 2);
        assert_eq!(budget.live(), 1);
    }

    #[test]
    fn opening_errors_and_unwinds_return_both_slots() {
        let budget = ReaderBudget::new(1);
        let pool = ReaderPool::new(&budget, 1);
        let error = StoreError::new(StoreErrorKind::Io, "reader open error");
        let got = pool.take(ReaderKind::Recall, || Err(error.clone())).err();
        assert_eq!(got, Some(error));
        assert_eq!((budget.live(), pool.live()), (0, 0));
        let panic = std::panic::catch_unwind(|| {
            let _ = pool.take(ReaderKind::Recall, || panic!("reader open panic"));
        });
        assert!(panic.is_err());
        assert_eq!((budget.live(), pool.live()), (0, 0));
        let panic = std::panic::catch_unwind(|| {
            let reader = checkout(&pool, ReaderKind::Recall);
            reader.execute_batch("BEGIN").unwrap();
            panic!("reader transaction panic");
        });
        assert!(panic.is_err());
        let reader = checkout(&pool, ReaderKind::Recall);
        assert!(reader.is_autocommit(), "unwinding should roll the transaction back");
        assert_eq!(budget.opens(), 1);
    }
}
