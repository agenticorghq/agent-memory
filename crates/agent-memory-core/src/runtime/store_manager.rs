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
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Condvar, Mutex};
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

/// The descriptor and memory arithmetic of storage §7.2, from the process' `RLIMIT_NOFILE`.
///
/// A writer uses 3 descriptors (`memory.db`, `-wal`, `-shm`), design B's WAL-sync stage 1 more, each
/// open reader 2, plus at most 1 deferred `memory.db` descriptor per store: `5` per store plus `2`
/// per reader, and `max_open` is lowered to `(nofile - reserve - 2 x readers) / 5`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FleetPlan {
    pub max_open: usize,
    /// Reader connections kept in the process: `max_open / 2`.
    pub readers: usize,
    /// Descriptors the plan can use at its peak, `reserve` included.
    pub descriptors: u64,
    /// `max_open` was lowered to fit `RLIMIT_NOFILE`.
    pub lowered: bool,
    /// The fixed page-cache split: readers 1.5 MiB each, writers 256 KiB each.
    pub page_cache_bytes: u64,
    /// Parsed schema, about 0.5 MiB per connection.
    pub schema_bytes: u64,
}

/// Descriptors per open store (writer 3, the WAL-sync stage 1, one deferred) and per reader.
pub const FDS_PER_STORE: u64 = 5;
pub const FDS_PER_READER: u64 = 2;
/// Descriptors the server keeps for sockets, listeners, logs and the model files.
pub const FD_RESERVE: u64 = 256;
const WRITER_CACHE: u64 = 256 << 10;
const READER_CACHE: u64 = 1536 << 10;
const SCHEMA_PER_CONN: u64 = 512 << 10;

impl FleetPlan {
    /// The plan for `requested` open stores under a descriptor limit; `Err` when the limit cannot
    /// hold even one store (the server refuses to start, with the numbers in the message).
    pub fn new(requested: usize, nofile: u64, reserve: u64) -> Result<FleetPlan, String> {
        let mut m = requested.max(1) as u64;
        let usable = nofile.saturating_sub(reserve);
        let cost = |m: u64| FDS_PER_STORE * m + FDS_PER_READER * (m / 2);
        // The largest `max_open` whose stores and its `max_open / 2` readers fit.
        while m > 0 && cost(m) > usable {
            m = m.min(usable / (FDS_PER_STORE + FDS_PER_READER / 2)).min(m - 1);
        }
        if m == 0 {
            return Err(format!(
                "RLIMIT_NOFILE is {nofile}, too low for the store manager (it needs {reserve} descriptors of reserve and about 6 per open store): raise the limit"
            ));
        }
        let readers = m / 2;
        Ok(FleetPlan {
            max_open: m as usize,
            readers: readers as usize,
            descriptors: reserve + FDS_PER_STORE * m + FDS_PER_READER * readers,
            lowered: (m as usize) < requested.max(1),
            page_cache_bytes: m * WRITER_CACHE + readers * READER_CACHE,
            schema_bytes: (m + readers) * SCHEMA_PER_CONN,
        })
    }

    /// The memory the pools can hold at their peak (page cache and parsed schemas).
    pub fn rss_bytes(&self) -> u64 {
        self.page_cache_bytes + self.schema_bytes
    }
}

struct Entry {
    store: Arc<dyn Store>,
    /// The registry record, valid while `epoch` is the manager's and `rec_at` is within the TTL.
    rec: StoreRecord,
    epoch: u64,
    rec_at: Instant,
    /// `Arc::strong_count` of the handle when nobody but the manager (and the backend, for the
    /// memory backend) holds it: more than this means a request, a lane or a read has it.
    base: usize,
    last: u64,
    /// The latest request, for the mmap hold.
    used: Instant,
    /// The latest use by the caller's clock (`touch`), for idle close.
    last_ms: Option<Millis>,
    uses: u32,
    mmap: bool,
    /// When the store's pending-memories counter was last set from the real count (open counts).
    reconciled: Instant,
}

#[derive(Default)]
struct State {
    map: HashMap<AgentId, Entry>,
    tick: u64,
    opening: HashSet<AgentId>,
    closing: HashSet<AgentId>,
    mmap_count: usize,
    /// Promotions and demotions so far (each one is a `Store::tune` that changes the setting).
    mmap_changes: u64,
}

struct Shared {
    state: Mutex<State>,
    cv: Condvar,
    trim: Mutex<Option<TrimHook>>,
}

struct Closer {
    tx: Mutex<Option<Sender<ToClose>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

/// Open stores, least recently used evicted beyond `max_open`.
pub struct StoreManager {
    backend: Arc<dyn Backend>,
    epoch: Arc<RecordEpoch>,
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
            state: Mutex::new(State::default()),
            cv: Condvar::new(),
            trim: Mutex::new(None),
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

    /// Records a use of an agent's store: the registry's `last_used_at` is written on the first
    /// use, then at most every 10 minutes, and on close; the open handle's idle clock restarts.
    pub fn touch(&self, agent: &AgentId, at: Millis) {
        if let Some(e) = lock(&self.shared.state).map.get_mut(agent) {
            e.last_ms = Some(e.last_ms.map_or(at, |l| l.max(at)));
        }
        let write = {
            let mut t = lock(&self.touched);
            match t.get_mut(agent) {
                Some((written, last)) => {
                    *last = (*last).max(at);
                    if at - *written >= TOUCH_EVERY_MS {
                        *written = at;
                        true
                    } else {
                        false
                    }
                }
                None => {
                    t.insert(agent.clone(), (at, at));
                    true
                }
            }
        };
        if write {
            let _ = self.backend.registry().apply(RegistryChange::Touch { agent: agent.clone(), at });
        }
    }

    /// Writes the latest use of a store that is closing.
    fn touch_on_close(&self, agent: &AgentId) {
        let last = lock(&self.touched).remove(agent);
        if let Some((written, last)) = last {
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
            if let Some(e) = g.map.get_mut(agent) {
                (e.rec, e.epoch, e.rec_at) = (rec.clone(), epoch, Instant::now());
                let (store, tune) = self.hit(&mut g, agent);
                drop(g);
                self.apply_tuning(tune);
                return Ok(Some((rec, store)));
            }
            if g.closing.contains(agent) {
                // A close is short (0.8 ms p50, 16 ms p95, S-7); wait for it, never reopen beside it.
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
        g.tick += 1;
        let tick = g.tick;
        // Our `store` is the handle's only holder besides the backend's own, if it keeps one.
        let base = Arc::strong_count(&store);
        g.map.insert(
            agent.clone(),
            Entry {
                store: store.clone(),
                rec: rec.clone(),
                epoch,
                rec_at: Instant::now(),
                base,
                last: tick,
                used: Instant::now(),
                last_ms: None,
                uses: 1,
                mmap: false,
                reconciled: Instant::now(),
            },
        );
        let tune = self.promote(&mut g, agent);
        drop(g);
        self.apply_tuning(tune);
        self.evict_to(self.cfg.max_open.saturating_sub(self.cfg.free_slots).max(1), Some(agent));
        Ok(Some((rec, store)))
    }

    /// The open store of `agent` with its cached record, if the record is still good.
    fn cached(&self, agent: &AgentId, epoch: u64) -> Option<OpenStore> {
        let mut g = lock(&self.shared.state);
        let e = g.map.get(agent)?;
        if e.epoch != epoch || e.rec_at.elapsed() >= self.cfg.record_ttl {
            return None;
        }
        let rec = e.rec.clone();
        let (store, tune) = self.hit(&mut g, agent);
        drop(g);
        self.apply_tuning(tune);
        Some((rec, store))
    }

    /// A use of an open store: the LRU tick, the use count and the mmap rank.
    fn hit(&self, g: &mut State, agent: &AgentId) -> (Arc<dyn Store>, Tunings) {
        g.tick += 1;
        let tick = g.tick;
        let store = {
            let e = g.map.get_mut(agent).expect("checked by the caller");
            e.last = tick;
            e.used = Instant::now();
            e.uses = e.uses.saturating_add(1);
            e.store.clone()
        };
        let tune = self.promote(g, agent);
        (store, tune)
    }

    /// Up to `mmap_stores` hot stores have mmap on. A store is promoted on its second use, so a
    /// flood of single-use stores does not churn the hot ones; when the slots are taken, the least
    /// recently used holder gives its slot up only if it has been idle for `mmap_hold` (otherwise
    /// the newcomer waits, and is promoted by a later request once a slot has gone idle).
    fn promote(&self, g: &mut State, agent: &AgentId) -> Tunings {
        let mut tune = Vec::new();
        let Some(e) = g.map.get(agent) else { return tune };
        if e.mmap || e.uses < 2 || self.cfg.mmap_stores == 0 {
            return tune;
        }
        let last = e.last;
        if g.mmap_count >= self.cfg.mmap_stores {
            let hold = self.cfg.mmap_hold;
            let victim = g
                .map
                .iter()
                .filter(|(_, v)| v.mmap)
                .min_by_key(|(_, v)| v.last)
                .map(|(k, v)| (k.clone(), v.last, v.used.elapsed() >= hold));
            match victim {
                Some((k, l, idle)) if l < last && idle => {
                    if let Some(v) = g.map.get_mut(&k) {
                        v.mmap = false;
                        tune.push((v.store.clone(), 0));
                        g.mmap_changes += 1;
                    }
                    g.mmap_count -= 1;
                }
                _ => return tune,
            }
        }
        if let Some(e) = g.map.get_mut(agent) {
            e.mmap = true;
            tune.push((e.store.clone(), self.cfg.mmap_bytes));
            g.mmap_count += 1;
            g.mmap_changes += 1;
        }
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
                let g = lock(&self.shared.state);
                if g.map.len() <= limit {
                    return;
                }
                let mut idle: Vec<_> = g
                    .map
                    .iter()
                    .filter(|(k, e)| Some(*k) != keep && Arc::strong_count(&e.store) == e.base)
                    .map(|(k, e)| (k.clone(), e.store.clone(), e.last))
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
            let ok = g
                .map
                .get(agent)
                .is_some_and(|e| e.last == last && Arc::strong_count(&e.store) == e.base + 1 && Arc::ptr_eq(&e.store, store));
            if !ok {
                None
            } else {
                let e = g.map.remove(agent).expect("checked");
                if e.mmap {
                    g.mmap_count -= 1;
                }
                g.closing.insert(agent.clone());
                Some(e)
            }
        };
        let Some(e) = removed else { return false };
        self.touch_on_close(agent);
        // Our `store` clone and the entry's are the last two references: the closer gets one,
        // the other drops with the caller.
        self.send_to_closer(agent.clone(), e.store);
        true
    }

    /// Idle close (storage §7.2): stores not used for `idle_close_ms` and with no jobs pending are
    /// checkpointed (`TRUNCATE`) and closed on the closer thread. `now` is the caller's clock.
    /// Returns how many were handed to the closer.
    pub fn close_idle(&self, now: Millis) -> usize {
        let candidates: Vec<(AgentId, Arc<dyn Store>, u64)> = {
            let mut g = lock(&self.shared.state);
            let mut out = Vec::new();
            for (k, e) in g.map.iter_mut() {
                // A handle never touched gets its idle clock from the first sweep.
                let seen = *e.last_ms.get_or_insert(now);
                if now - seen >= self.cfg.idle_close_ms && Arc::strong_count(&e.store) == e.base {
                    out.push((k.clone(), e.store.clone(), e.last));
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
        let due: Vec<Arc<dyn Store>> = {
            let mut g = lock(&self.shared.state);
            let now = Instant::now();
            g.map
                .values_mut()
                .filter(|e| now.duration_since(e.reconciled) >= every)
                .take(max)
                .map(|e| {
                    e.reconciled = now;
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
        self.touch_on_close(agent);
        let removed = {
            let mut g = lock(&self.shared.state);
            let e = g.map.remove(agent);
            if let Some(e) = &e {
                if e.mmap {
                    g.mmap_count -= 1;
                }
                g.closing.insert(agent.clone());
            }
            e
        };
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
        let all: Vec<(AgentId, Entry)> = {
            let mut g = lock(&self.shared.state);
            g.mmap_count = 0;
            let all: Vec<_> = g.map.drain().collect();
            for (k, _) in &all {
                g.closing.insert(k.clone());
            }
            all
        };
        let n = all.len();
        for (agent, e) in all {
            self.touch_on_close(&agent);
            let _ = e.store.close();
            drop(e);
            lock(&self.shared.state).closing.remove(&agent);
        }
        self.shared.cv.notify_all();
        self.flush();
        n
    }

    pub fn open_count(&self) -> usize {
        lock(&self.shared.state).map.len()
    }

    /// Open stores with mmap on (status, tests).
    pub fn mmap_count(&self) -> usize {
        lock(&self.shared.state).mmap_count
    }

    /// How many times the manager changed a store's mmap setting, on or off (tests, status).
    pub fn mmap_changes(&self) -> u64 {
        lock(&self.shared.state).mmap_changes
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
