//! The reader pool of the fleet (storage §7.2, P1a-A3): up to `readers_per_store` read-only
//! connections per open store, **pooled globally**: the process keeps at most `reader_pool`
//! (default `max_open / 2`) reader connections, kept with the most recently used stores. A store
//! that needs a reader when the global budget is spent takes the idle connection of the least
//! recently used other store; with every reader in use it waits up to 100 ms, then answers `Busy`.
//!
//! Lock order: the budget's lock, then a pool's lock; a pool's own lock is never held while
//! calling into the budget.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use agent_memory_core::storage::{StoreError, StoreErrorKind};
use rusqlite::Connection;

/// How long a request waits for a reader (storage §7.2).
const WAIT: Duration = Duration::from_millis(100);

#[derive(Default)]
struct BudgetInner {
    /// Reader connections alive in the process (idle and in use).
    live: usize,
    pools: HashMap<u64, Weak<PoolShared>>,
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
            cv: Condvar::new(),
        });
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pools
            .insert(id, Arc::downgrade(&p));
        p
    }

    /// Reserves one global slot for `me`: a free one, or the idle connection of the least
    /// recently used other store (its slot is taken over); waits until `deadline` for one.
    fn reserve(&self, me: &PoolShared, deadline: Instant) -> Result<(), StoreError> {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if g.live < self.max {
                g.live += 1;
                return Ok(());
            }
            let mut best: Option<(u64, Arc<PoolShared>)> = None;
            for w in g.pools.values() {
                let Some(p) = w.upgrade() else { continue };
                if p.id == me.id {
                    continue;
                }
                let has_idle = p.state.try_lock().map(|s| !s.idle.is_empty()).unwrap_or(false);
                if has_idle {
                    let last = p.last_use.load(Ordering::Relaxed);
                    if best.as_ref().is_none_or(|(l, _)| last < *l) {
                        best = Some((last, p));
                    }
                }
            }
            if let Some((_, victim)) = best {
                let taken = {
                    let mut st = victim.state.lock().unwrap_or_else(|e| e.into_inner());
                    let c = st.idle.pop();
                    if c.is_some() {
                        st.live -= 1;
                    }
                    c
                };
                if let Some(c) = taken {
                    // The slot moves from the victim to the caller; `live` is unchanged.
                    drop(c);
                    return Ok(());
                }
                continue;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(StoreError::new(
                    StoreErrorKind::Busy,
                    agent_memory_core::storage::READER_BUSY_MESSAGE,
                ));
            }
            g = self
                .cv
                .wait_timeout(g, left.min(Duration::from_millis(5)))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    fn release(&self, n: usize) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.live = g.live.saturating_sub(n);
        self.cv.notify_all();
    }

    fn wake(&self) {
        let _g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        self.cv.notify_all();
    }
}

#[derive(Default)]
struct PoolState {
    idle: Vec<Connection>,
    /// Connections of this store alive (idle and in use).
    live: usize,
}

struct PoolShared {
    id: u64,
    per_store: usize,
    budget: Arc<ReaderBudget>,
    last_use: AtomicU64,
    state: Mutex<PoolState>,
    cv: Condvar,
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

    /// A pooled connection, or a new one from `open` when the store and the process are below
    /// their limits, or one freed within 100 ms; else `Busy`.
    pub fn take(&self, open: impl FnOnce() -> Result<Connection, StoreError>) -> Result<Connection, StoreError> {
        let p = &self.shared;
        self.touch();
        let deadline = Instant::now() + WAIT;
        let mut g = p.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(c) = g.idle.pop() {
                return Ok(c);
            }
            if g.live < p.per_store {
                g.live += 1;
                drop(g);
                let made = p
                    .budget
                    .reserve(p, deadline)
                    .and_then(|()| open().inspect_err(|_| p.budget.release(1)))
                    .inspect(|_| {
                        p.budget.opened.fetch_add(1, Ordering::Relaxed);
                    });
                if made.is_err() {
                    let mut g = p.state.lock().unwrap_or_else(|e| e.into_inner());
                    g.live -= 1;
                    p.cv.notify_one();
                }
                return made;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(StoreError::new(
                    StoreErrorKind::Busy,
                    agent_memory_core::storage::READER_BUSY_MESSAGE,
                ));
            }
            g = p.cv.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Returns a connection whose transaction ended cleanly.
    pub fn give_back(&self, c: Connection) {
        let p = &self.shared;
        p.state.lock().unwrap_or_else(|e| e.into_inner()).idle.push(c);
        p.cv.notify_one();
        p.budget.wake();
    }

    /// A connection that cannot be reused is dropped and its slots freed.
    pub fn discard(&self, c: Connection) {
        drop(c);
        let p = &self.shared;
        p.state.lock().unwrap_or_else(|e| e.into_inner()).live -= 1;
        p.cv.notify_one();
        p.budget.release(1);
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
