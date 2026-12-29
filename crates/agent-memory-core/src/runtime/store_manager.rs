//! The store manager (storage §7.2): an LRU of open agent stores for a fleet. The registry decides
//! whether an agent exists and is active; the manager keeps the open handles.
//!
//! - **Eviction and idle close are off the request path**: the manager removes a victim from its
//!   map and hands it to the **closer thread**, which checkpoints (`TRUNCATE`) and closes it; an
//!   `active` call for an agent that is closing waits for that close, so one store never has two
//!   open handles. A few slots are kept free so an open never waits for a close.
//! - **Never evicted**: a store whose handle is held elsewhere (queued writes, a batch or a durable
//!   commit in flight, an open read: the lanes keep their `Arc` until the batch is answered) or
//!   whose pipeline holds leased jobs. Idle close also needs no ready jobs.
//! - **mmap** (16 MiB per connection) for up to 32 hot stores, set with `Store::tune`. Hysteresis: a store keeps
//!   mmap until another store needs the slot and it has been idle for `mmap_hold`; a fleet of more
//!   hot stores than slots does not trade the slots on every request (each trade is a `tune`).
//! - **The registry record is cached in the open entry** and used while no registry change has
//!   touched a record since it was read ([`RecordEpoch`], advanced by every `create`, `archive`,
//!   `detach`, `attach` and record-changing `apply` through this manager's backend), and for at most
//!   [`RECORD_TTL`] as a bound for a change made behind the manager's back. A request on an open
//!   store thus does not query the registry.
//! - **Opens run outside the manager's lock**; a request that finds the store being opened by
//!   another waits at most `open_wait_ms`, then answers `unavailable` (retryable), as for a store
//!   that is migrating on first open (§13).
//! - **`malloc_trim`** after a burst of closes, through a hook the server fills in (the platform
//!   crate owns the libc call).
//! - The descriptor and memory formulas of the section are in [`FleetPlan`].

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use agent_memory_proto::v1::ErrorCode;

use crate::error::ApiError;
use crate::runtime::record_epoch::{EpochBackend, RecordEpoch};
use crate::storage::{AgentId, AgentState, Backend, MigrationPlan, Millis, RegistryChange, Store, StoreRecord, StoreTuning};

/// `stores.last_used_at` is written at most this often per store, and on close (round 14).
pub const TOUCH_EVERY_MS: Millis = 10 * 60 * 1000;

/// A cached record is read again after this long, whatever the registry changes seen.
pub const RECORD_TTL: Duration = Duration::from_secs(5);

/// An agent's registry record with its open store.
pub type OpenStore = (StoreRecord, Arc<dyn Store>);

/// A store handed to the closer thread, and mmap changes to apply after the lock is released.
type ToClose = (AgentId, Arc<dyn Store>);
type Tunings = Vec<(Arc<dyn Store>, u64)>;

/// Called by the closer thread after a burst of closes (`malloc_trim`, storage §7.2).
pub type TrimHook = Arc<dyn Fn() + Send + Sync>;

/// Settings of the manager (storage §7.2).
#[derive(Debug, Clone)]
pub struct ManagerConfig {
    /// `stores.max_open`.
    pub max_open: usize,
    /// Slots kept free by evicting early, so an open never waits for a close.
    pub free_slots: usize,
    /// Stores with mmap on, at most (the hot ones).
    pub mmap_stores: usize,
    pub mmap_bytes: u64,
    /// A store with mmap on gives its slot to another only after this long without a request.
    pub mmap_hold: Duration,
    /// A cached registry record is read again after this long (a bound for a change made behind
    /// the manager's back).
    pub record_ttl: Duration,
    /// Idle close after this long without requests.
    pub idle_close_ms: Millis,
    /// How long a request waits for another's open of the same store before `unavailable`.
    pub open_wait_ms: u64,
}

impl ManagerConfig {
    pub fn new(max_open: usize) -> Self {
        let max_open = max_open.max(1);
        Self {
            max_open,
            free_slots: (max_open / 32).min(8),
            mmap_stores: 32,
            // SQLite maps the same file separately for each connection.
            // Keep the four default readers within 64 MiB between them.
            mmap_bytes: 16 << 20,
            mmap_hold: Duration::from_secs(30),
            record_ttl: RECORD_TTL,
            idle_close_ms: 10 * 60 * 1000,
            open_wait_ms: 250,
        }
    }
}

pub use crate::runtime::fleet_plan::{FleetPlan, FDS_PER_READER, FDS_PER_STORE, FD_RESERVE};

struct Entry {
    store: Arc<dyn Store>,
    /// The registry record, valid while `epoch` is the manager's and `rec_at` is within the TTL.
    rec: StoreRecord,
    epoch: u64,
    rec_at: Instant,
    /// `Arc::strong_count` of the handle when nobody but the manager (and the backend, for the
    /// memory backend) holds it: more than this means a request, a lane or a read has it.
    base: usize,
    last: AtomicU64,
    /// Latest request in monotonic ns since `Shared::origin`, for the mmap hold.
    used_ns: AtomicU64,
    /// Latest use by the caller's clock (`touch`), for idle close (`i64::MIN` = unset).
    last_ms: AtomicI64,
    /// Last `touch` written to the registry (`i64::MIN` = none), and latest observed use.
    touch_written: AtomicI64,
    touch_last: AtomicI64,
    uses: AtomicU32,
    mmap: AtomicBool,
    /// Last `reconcile_pending` in monotonic ns since `Shared::origin`.
    reconciled_ns: AtomicU64,
}

#[derive(Default)]
struct State {
    opening: HashSet<AgentId>,
    closing: HashSet<AgentId>,
}

struct Shared {
    /// Read-mostly open store map; lock order is always `state` -> `entries` on writers.
    entries: RwLock<HashMap<AgentId, Arc<Entry>>>,
    state: Mutex<State>,
    cv: Condvar,
    trim: Mutex<Option<TrimHook>>,
    origin: Instant,
    tick: AtomicU64,
    mmap_count: AtomicUsize,
    /// Earliest monotonic ns an mmap holder could satisfy `mmap_hold` (`0` = check now).
    mmap_next_check_ns: AtomicU64,
    mmap_changes: AtomicU64,
}

struct Closer {
    tx: Mutex<Option<Sender<ToClose>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

/// Open stores, least recently used evicted beyond `max_open`.
pub struct StoreManager {
    backend: Arc<dyn Backend>,
    pub(crate) epoch: Arc<RecordEpoch>,
    cfg: ManagerConfig,
    shared: Arc<Shared>,
    closer: Closer,
    /// Per agent: when `last_used_at` was last written, and the latest use since.
    touched: Mutex<HashMap<AgentId, (Millis, Millis)>>,
    /// The background migrator's position (agent id).
    migrate_cursor: Mutex<Option<AgentId>>,
}

/// What one pass of the background migrator did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MigrateProgress {
    /// Stores that had at least one step applied.
    pub stores: u32,
    pub steps: u32,
    /// Stores skipped because their lane was busy (taken on the next sweep).
    pub skipped_busy: u32,
    /// The sweep reached the end of the registry: nothing is behind, or all were visited.
    pub swept: bool,
}

fn unavailable(retry_after_ms: u32) -> ApiError {
    let mut e = ApiError::new(ErrorCode::Unavailable, "the store is opening; retry");
    e.retry_after_ms = Some(retry_after_ms);
    e
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl StoreManager {
    pub fn new(backend: Arc<dyn Backend>, max_open: usize) -> Self {
        Self::with_config(backend, ManagerConfig::new(max_open))
    }

    pub fn with_config(backend: Arc<dyn Backend>, cfg: ManagerConfig) -> Self {
        // Every record-changing call through `backend()` advances the epoch the cache checks.
        let epoch = Arc::new(RecordEpoch::default());
        let backend: Arc<dyn Backend> = Arc::new(EpochBackend::new(backend, epoch.clone()));
        let shared = Arc::new(Shared {
            entries: RwLock::new(HashMap::new()),
            state: Mutex::new(State::default()),
            cv: Condvar::new(),
            trim: Mutex::new(None),
            origin: Instant::now(),
            tick: AtomicU64::new(0),
            mmap_count: AtomicUsize::new(0),
            mmap_next_check_ns: AtomicU64::new(0),
            mmap_changes: AtomicU64::new(0),
        });
        let (tx, rx) = channel::<ToClose>();
        let s2 = shared.clone();
        let thread = std::thread::Builder::new()
            .name("store-closer".into())
            .spawn(move || {
                let finish = |agent: AgentId, store: Arc<dyn Store>| {
                    // Checkpoint (TRUNCATE) and close; the handle drops here, freeing descriptors.
                    let _ = store.close();
                    drop(store);
                    lock(&s2.state).closing.remove(&agent);
                    s2.cv.notify_all();
                };
                while let Ok((agent, store)) = rx.recv() {
                    finish(agent, store);
                    while let Ok((agent, store)) = rx.try_recv() {
                        finish(agent, store);
                    }
                    let hook = lock(&s2.trim).clone();
                    if let Some(h) = hook {
                        h();
                    }
                }
            })
            .ok();
        Self {
            backend,
            epoch,
            cfg,
            shared,
            closer: Closer {
                tx: Mutex::new(Some(tx)),
                thread: Mutex::new(thread),
            },
            touched: Mutex::new(HashMap::new()),
            migrate_cursor: Mutex::new(None),
        }
    }

    pub fn config(&self) -> &ManagerConfig {
        &self.cfg
    }

    /// The hook the closer thread calls after a burst of closes (`malloc_trim`).
    pub fn set_trim_hook(&self, hook: Option<TrimHook>) {
        *lock(&self.shared.trim) = hook;
    }

    #[inline]
    fn now_ns(&self) -> u64 {
        self.shared.origin.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64
    }

    /// Records a use of an agent's store: the registry's `last_used_at` is written on the first
    /// use, then at most every 10 minutes, and on close; the open handle's idle clock restarts.
    pub fn touch(&self, agent: &AgentId, at: Millis) {
        if let Ok(entries) = self.shared.entries.read() {
            if let Some(e) = entries.get(agent) {
                e.last_ms.fetch_max(at, Ordering::Relaxed);
                e.touch_last.fetch_max(at, Ordering::Relaxed);
                let written = e.touch_written.load(Ordering::Relaxed);
                if written != i64::MIN && at.saturating_sub(written) < TOUCH_EVERY_MS {
                    return;
                }
            }
        }
        let (write, written_now) = {
            let mut t = lock(&self.touched);
            match t.get_mut(agent) {
                Some((written, last)) => {
                    *last = (*last).max(at);
                    if at - *written >= TOUCH_EVERY_MS {
                        *written = at;
                        (true, *written)
                    } else {
                        (false, *written)
                    }
                }
                None => {
                    t.insert(agent.clone(), (at, at));
                    (true, at)
                }
            }
        };
        if let Ok(entries) = self.shared.entries.read() {
            if let Some(e) = entries.get(agent) {
                e.touch_written.store(written_now, Ordering::Relaxed);
            }
        }
        if write {
            let _ = self.backend.registry().apply(RegistryChange::Touch { agent: agent.clone(), at });
        }
    }

    /// Writes the latest use of a store that is closing.
    fn touch_on_close(&self, agent: &AgentId, entry_last: i64) {
        let last = lock(&self.touched).remove(agent);
        if let Some((written, mut last)) = last {
            if entry_last != i64::MIN {
                last = last.max(entry_last);
            }
            if last > written {
                let _ = self.backend.registry().apply(RegistryChange::Touch {
                    agent: agent.clone(),
                    at: last,
                });
            }
        }
    }

    pub fn backend(&self) -> &Arc<dyn Backend> {
        &self.backend
    }

    /// The registry record of an agent, if it exists (any state).
    pub fn record(&self, agent: &AgentId) -> Result<Option<StoreRecord>, ApiError> {
        Ok(self.backend.registry().store_by_agent(agent)?)
    }

    /// An active agent's open store; `None` for an unknown or archived agent (callers answer
    /// `not_found`, storage §12).
    pub fn active(&self, agent: &AgentId) -> Result<Option<OpenStore>, ApiError> {
        // Read before the registry: a change that lands after this makes what we store stale at once.
        let epoch = self.epoch.get();
        if let Some(hit) = self.cached(agent, epoch) {
            return Ok(Some(hit));
        }
        let Some(rec) = self.record(agent)? else { return Ok(None) };
        if rec.state != AgentState::Active {
            return Ok(None);
        }
        let deadline = Instant::now() + Duration::from_millis(self.cfg.open_wait_ms);
        let mut g = lock(&self.shared.state);
        loop {
            let refreshed = {
                let mut entries = self.shared.entries.write().unwrap_or_else(|e| e.into_inner());
                entries.get(agent).cloned().map(|old| {
                    let now_ns = self.now_ns();
                    let tick = self.shared.tick.fetch_add(1, Ordering::Relaxed) + 1;
                    let uses = old.uses.load(Ordering::Relaxed).saturating_add(1);
                    let store = old.store.clone();
                    let next = Arc::new(Entry {
                        store: store.clone(),
                        rec: rec.clone(),
                        epoch,
                        rec_at: Instant::now(),
                        base: old.base,
                        last: AtomicU64::new(tick),
                        used_ns: AtomicU64::new(now_ns),
                        last_ms: AtomicI64::new(old.last_ms.load(Ordering::Relaxed)),
                        touch_written: AtomicI64::new(old.touch_written.load(Ordering::Relaxed)),
                        touch_last: AtomicI64::new(old.touch_last.load(Ordering::Relaxed)),
                        uses: AtomicU32::new(uses),
                        mmap: AtomicBool::new(old.mmap.load(Ordering::Relaxed)),
                        reconciled_ns: AtomicU64::new(old.reconciled_ns.load(Ordering::Relaxed)),
                    });
                    entries.insert(agent.clone(), next);
                    (store, now_ns)
                })
            };
            if let Some((store, now_ns)) = refreshed {
                let tune = self.promote_locked(agent, now_ns);
                drop(g);
                self.apply_tuning(tune);
                return Ok(Some((rec, store)));
            }
            if g.closing.contains(agent) {
                g = self
                    .shared
                    .cv
                    .wait_timeout(g, Duration::from_secs(5))
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
                continue;
            }
            if g.opening.contains(agent) {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(unavailable(100));
                }
                g = self.shared.cv.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
                continue;
            }
            g.opening.insert(agent.clone());
            break;
        }
        drop(g);
        // Open outside the lock: a cold open is 8-20 ms, a migrating one far more.
        let opened = self.backend.open(&rec.id);
        let mut g = lock(&self.shared.state);
        g.opening.remove(agent);
        self.shared.cv.notify_all();
        let store = opened?;
        let tick = self.shared.tick.fetch_add(1, Ordering::Relaxed) + 1;
        let now_ns = self.now_ns();
        let base = Arc::strong_count(&store);
        let touch_written = lock(&self.touched).get(agent).map_or(i64::MIN, |(w, _)| *w);
        self.shared.entries.write().unwrap_or_else(|e| e.into_inner()).insert(
            agent.clone(),
            Arc::new(Entry {
                store: store.clone(),
                rec: rec.clone(),
                epoch,
                rec_at: Instant::now(),
                base,
                last: AtomicU64::new(tick),
                used_ns: AtomicU64::new(now_ns),
                last_ms: AtomicI64::new(i64::MIN),
                touch_written: AtomicI64::new(touch_written),
                touch_last: AtomicI64::new(i64::MIN),
                uses: AtomicU32::new(1),
                mmap: AtomicBool::new(false),
                reconciled_ns: AtomicU64::new(now_ns),
            }),
        );
        let tune = self.promote_locked(agent, now_ns);
        drop(g);
        self.apply_tuning(tune);
        self.evict_to(self.cfg.max_open.saturating_sub(self.cfg.free_slots).max(1), Some(agent));
        Ok(Some((rec, store)))
    }

    /// The open store of `agent` with its cached record, if the record is still good.
    /// Warm hot path takes only a shared read lock on `entries` and zero exclusive mutexes.
    fn cached(&self, agent: &AgentId, epoch: u64) -> Option<OpenStore> {
        let (rec, store, need_promote, now_ns) = {
            let entries = self.shared.entries.read().unwrap_or_else(|e| e.into_inner());
            let e = entries.get(agent)?;
            if e.epoch != epoch || e.rec_at.elapsed() >= self.cfg.record_ttl {
                return None;
            }
            let store = e.store.clone();
            let rec = e.rec.clone();
            let now_ns = self.now_ns();
            e.used_ns.store(now_ns, Ordering::Relaxed);
            e.last
                .store(self.shared.tick.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
            let mut uses = e.uses.load(Ordering::Relaxed);
            if uses < 2 {
                uses = e.uses.fetch_add(1, Ordering::Relaxed).saturating_add(1);
            }
            let need_promote = !e.mmap.load(Ordering::Relaxed)
                && uses >= 2
                && self.cfg.mmap_stores > 0
                && (self.shared.mmap_count.load(Ordering::Relaxed) < self.cfg.mmap_stores || {
                    let next = self.shared.mmap_next_check_ns.load(Ordering::Relaxed);
                    next == 0 || now_ns >= next
                });
            (rec, store, need_promote, now_ns)
        };
        if need_promote {
            let tune = {
                let _g = lock(&self.shared.state);
                self.promote_locked(agent, now_ns)
            };
            self.apply_tuning(tune);
        }
        Some((rec, store))
    }

    /// Promotes `agent` to mmap while `shared.state` is locked (serializing slot trades).
    fn promote_locked(&self, agent: &AgentId, now_ns: u64) -> Tunings {
        let mut tune = Vec::new();
        let entries = self.shared.entries.read().unwrap_or_else(|e| e.into_inner());
        let Some(e) = entries.get(agent) else { return tune };
        if e.mmap.load(Ordering::Relaxed) || e.uses.load(Ordering::Relaxed) < 2 || self.cfg.mmap_stores == 0 {
            return tune;
        }
        let last = e.last.load(Ordering::Relaxed);
        if self.shared.mmap_count.load(Ordering::Relaxed) >= self.cfg.mmap_stores {
            let next = self.shared.mmap_next_check_ns.load(Ordering::Relaxed);
            if next != 0 && now_ns < next {
                return tune;
            }
            let hold_ns = self.cfg.mmap_hold.as_nanos().min(u128::from(u64::MAX)) as u64;
            let victim = entries
                .iter()
                .filter(|(_, v)| v.mmap.load(Ordering::Relaxed))
                .min_by_key(|(_, v)| v.last.load(Ordering::Relaxed))
                .map(|(_, v)| (v.clone(), v.last.load(Ordering::Relaxed), v.used_ns.load(Ordering::Relaxed)));
            match victim {
                Some((v, l, used_ns)) if l < last && now_ns.saturating_sub(used_ns) >= hold_ns => {
                    v.mmap.store(false, Ordering::Relaxed);
                    tune.push((v.store.clone(), 0));
                    self.shared.mmap_changes.fetch_add(1, Ordering::Relaxed);
                    self.shared.mmap_count.fetch_sub(1, Ordering::Relaxed);
                    self.shared.mmap_next_check_ns.store(0, Ordering::Relaxed);
                }
                Some((_, _, used_ns)) => {
                    self.shared
                        .mmap_next_check_ns
                        .store(used_ns.saturating_add(hold_ns).max(1), Ordering::Relaxed);
                    return tune;
                }
                None => return tune,
            }
        }
        e.mmap.store(true, Ordering::Relaxed);
        tune.push((e.store.clone(), self.cfg.mmap_bytes));
        self.shared.mmap_count.fetch_add(1, Ordering::Relaxed);
        self.shared.mmap_changes.fetch_add(1, Ordering::Relaxed);
        self.shared.mmap_next_check_ns.store(0, Ordering::Relaxed);
        tune
    }

    fn apply_tuning(&self, tune: Tunings) {
        for (store, mmap_bytes) in tune {
            let _ = store.tune(&StoreTuning { mmap_bytes });
        }
    }

    /// True when the store has jobs leased or (with `ready`) ready: such a store is not closed.
    fn has_work(store: &Arc<dyn Store>, ready: bool) -> bool {
        match store.read().and_then(|r| r.pipeline_depth()) {
            Ok(d) => d.leased_jobs > 0 || (ready && d.ready_jobs > 0),
            // A store that cannot be read is left alone rather than closed under a problem.
            Err(_) => true,
        }
    }

    /// Hands a removed entry to the closer thread (or closes it here when the thread is gone).
    fn send_to_closer(&self, agent: AgentId, store: Arc<dyn Store>) {
        let tx = lock(&self.closer.tx).clone();
        match tx {
            Some(tx) => {
                if let Err(e) = tx.send((agent.clone(), store)) {
                    let (agent, store) = e.0;
                    let _ = store.close();
                    lock(&self.shared.state).closing.remove(&agent);
                    self.shared.cv.notify_all();
                }
            }
            None => {
                let _ = store.close();
                lock(&self.shared.state).closing.remove(&agent);
                self.shared.cv.notify_all();
            }
        }
    }

    /// Evicts least recently used idle stores until at most `limit` are open. A store held
    /// elsewhere, or with leased jobs, stays; with none idle the manager runs over `limit`.
    fn evict_to(&self, limit: usize, keep: Option<&AgentId>) {
        loop {
            let candidates: Vec<(AgentId, Arc<dyn Store>, u64)> = {
                let entries = self.shared.entries.read().unwrap_or_else(|e| e.into_inner());
                if entries.len() <= limit {
                    return;
                }
                let mut idle: Vec<_> = entries
                    .iter()
                    .filter(|(k, e)| Some(*k) != keep && Arc::strong_count(&e.store) == e.base)
                    .map(|(k, e)| (k.clone(), e.store.clone(), e.last.load(Ordering::Relaxed)))
                    .collect();
                idle.sort_by_key(|c| c.2);
                idle.truncate(4);
                idle
            };
            if candidates.is_empty() {
                return;
            }
            let mut evicted = false;
            for (agent, store, last) in candidates {
                if Self::has_work(&store, false) {
                    continue;
                }
                if self.remove_if_idle(&agent, &store, last) {
                    evicted = true;
                    break;
                }
            }
            if !evicted {
                return;
            }
        }
    }

    /// Removes `agent` from the map into the closer if nobody used it since `last` and nobody else
    /// holds its handle (the caller's `store` clone is the second reference).
    fn remove_if_idle(&self, agent: &AgentId, store: &Arc<dyn Store>, last: u64) -> bool {
        let removed = {
            let mut g = lock(&self.shared.state);
            let mut entries = self.shared.entries.write().unwrap_or_else(|e| e.into_inner());
            let ok = entries.get(agent).is_some_and(|e| {
                e.last.load(Ordering::Relaxed) == last && Arc::strong_count(&e.store) == e.base + 1 && Arc::ptr_eq(&e.store, store)
            });
            if !ok {
                None
            } else {
                let e = entries.remove(agent).expect("checked");
                if e.mmap.load(Ordering::Relaxed) {
                    self.shared.mmap_count.fetch_sub(1, Ordering::Relaxed);
                    self.shared.mmap_next_check_ns.store(0, Ordering::Relaxed);
                }
                g.closing.insert(agent.clone());
                Some(e)
            }
        };
        let Some(e) = removed else { return false };
        self.touch_on_close(agent, e.touch_last.load(Ordering::Relaxed));
        let store = e.store.clone();
        drop(e);
        self.send_to_closer(agent.clone(), store);
        true
    }

    /// Idle close (storage §7.2): stores not used for `idle_close_ms` and with no jobs pending are
    /// checkpointed (`TRUNCATE`) and closed on the closer thread. `now` is the caller's clock.
    /// Returns how many were handed to the closer.
    pub fn close_idle(&self, now: Millis) -> usize {
        let candidates: Vec<(AgentId, Arc<dyn Store>, u64)> = {
            let entries = self.shared.entries.read().unwrap_or_else(|e| e.into_inner());
            let mut out = Vec::new();
            for (k, e) in entries.iter() {
                let mut seen = e.last_ms.load(Ordering::Relaxed);
                if seen == i64::MIN {
                    let _ = e.last_ms.compare_exchange(i64::MIN, now, Ordering::Relaxed, Ordering::Relaxed);
                    seen = e.last_ms.load(Ordering::Relaxed);
                }
                if now - seen >= self.cfg.idle_close_ms && Arc::strong_count(&e.store) == e.base {
                    out.push((k.clone(), e.store.clone(), e.last.load(Ordering::Relaxed)));
                }
            }
            out
        };
        let mut n = 0;
        for (agent, store, last) in candidates {
            if Self::has_work(&store, true) {
                continue;
            }
            if self.remove_if_idle(&agent, &store, last) {
                n += 1;
            }
        }
        n
    }

    /// Sets the pipeline counter of the open stores whose last count is `every` old from the real
    /// count (the housekeeping thread, every 30 s), at most `max` per call. Returns how many ran.
    pub fn reconcile_pending(&self, every: Duration, max: usize) -> usize {
        let now_ns = self.now_ns();
        let every_ns = every.as_nanos().min(u128::from(u64::MAX)) as u64;
        let due: Vec<Arc<dyn Store>> = {
            let entries = self.shared.entries.read().unwrap_or_else(|e| e.into_inner());
            entries
                .values()
                .filter(|e| now_ns.saturating_sub(e.reconciled_ns.load(Ordering::Relaxed)) >= every_ns)
                .take(max)
                .map(|e| {
                    e.reconciled_ns.store(now_ns, Ordering::Relaxed);
                    e.store.clone()
                })
                .collect()
        };
        for s in &due {
            let _ = s.reconcile_pending();
        }
        due.len()
    }

    /// Waits until the closer thread has closed everything handed to it.
    pub fn flush(&self) {
        let mut g = lock(&self.shared.state);
        while !g.closing.is_empty() {
            g = self
                .shared
                .cv
                .wait_timeout(g, Duration::from_millis(50))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// Drops an agent's handle (archive, purge): closed here, so the caller can move or remove the
    /// files at once.
    pub fn forget(&self, agent: &AgentId) {
        let removed = {
            let mut g = lock(&self.shared.state);
            let e = self.shared.entries.write().unwrap_or_else(|e| e.into_inner()).remove(agent);
            if let Some(e) = &e {
                if e.mmap.load(Ordering::Relaxed) {
                    self.shared.mmap_count.fetch_sub(1, Ordering::Relaxed);
                    self.shared.mmap_next_check_ns.store(0, Ordering::Relaxed);
                }
                g.closing.insert(agent.clone());
            }
            e
        };
        self.touch_on_close(agent, removed.as_ref().map_or(i64::MIN, |e| e.touch_last.load(Ordering::Relaxed)));
        if let Some(e) = removed {
            let _ = e.store.close();
            drop(e);
            lock(&self.shared.state).closing.remove(agent);
            self.shared.cv.notify_all();
        }
        // A close already queued for it must finish too.
        self.flush();
    }

    /// Closes every open store on this thread (graceful shutdown: each is checkpointed `TRUNCATE`).
    /// Returns how many were open.
    pub fn close_all(&self) -> usize {
        let all: Vec<(AgentId, Arc<Entry>)> = {
            let mut g = lock(&self.shared.state);
            self.shared.mmap_count.store(0, Ordering::Relaxed);
            self.shared.mmap_next_check_ns.store(0, Ordering::Relaxed);
            let all: Vec<_> = self.shared.entries.write().unwrap_or_else(|e| e.into_inner()).drain().collect();
            for (k, _) in &all {
                g.closing.insert(k.clone());
            }
            all
        };
        let n = all.len();
        for (agent, e) in all {
            self.touch_on_close(&agent, e.touch_last.load(Ordering::Relaxed));
            let _ = e.store.close();
            drop(e);
            lock(&self.shared.state).closing.remove(&agent);
        }
        self.shared.cv.notify_all();
        self.flush();
        n
    }

    /// The agents whose store is open: every one with a job in work is among them.
    pub fn open_agents(&self) -> Vec<AgentId> {
        self.shared
            .entries
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect()
    }

    pub fn open_count(&self) -> usize {
        self.shared.entries.read().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Open stores with mmap on (status, tests).
    pub fn mmap_count(&self) -> usize {
        self.shared.mmap_count.load(Ordering::Relaxed)
    }

    /// How many times the manager changed a store's mmap setting, on or off (tests, status).
    pub fn mmap_changes(&self) -> u64 {
        self.shared.mmap_changes.load(Ordering::Relaxed)
    }

    /// One bounded pass of the background migrator (storage §13): up to `max_stores` stores that
    /// are behind this build's schema get one step at a time, only while `idle(agent)` says their
    /// lane is idle (a foreground request waits for at most one step). A store that is busy is
    /// left for the next sweep. Call it from a low-priority thread at a rate cap.
    pub fn migrate_some(&self, max_stores: u32, idle: &dyn Fn(&AgentId) -> bool) -> Result<MigrateProgress, ApiError> {
        let after = lock(&self.migrate_cursor).clone();
        let agents = self.backend.pending_migrations(after.as_ref(), max_stores)?;
        let mut p = MigrateProgress::default();
        if agents.is_empty() {
            *lock(&self.migrate_cursor) = None;
            p.swept = true;
            return Ok(p);
        }
        for agent in &agents {
            *lock(&self.migrate_cursor) = Some(agent.clone());
            if !idle(agent) {
                p.skipped_busy += 1;
                continue;
            }
            let Some((_, store)) = self.active(agent)? else { continue };
            let mut any = false;
            loop {
                let r = store.migrate(&MigrationPlan { max_steps: 1 })?;
                if r.applied.is_empty() {
                    break;
                }
                any = true;
                p.steps += r.applied.len() as u32;
                if r.remaining == 0 {
                    break;
                }
                if !idle(agent) {
                    // Foreground work arrived: the rest waits for the next sweep.
                    p.skipped_busy += 1;
                    break;
                }
            }
            if any {
                p.stores += 1;
            }
        }
        Ok(p)
    }
}

impl Drop for StoreManager {
    fn drop(&mut self) {
        // Closes still queued finish before the manager goes: the thread ends when its channel does.
        lock(&self.closer.tx).take();
        if let Some(t) = lock(&self.closer.thread).take() {
            let _ = t.join();
        }
    }
}
