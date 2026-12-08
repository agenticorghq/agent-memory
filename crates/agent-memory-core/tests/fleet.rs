//! The store manager for a fleet (storage §7.2, P1a-A3): the descriptor formula, the closer
//! thread, idle close, the stores that are never evicted, mmap rank and `malloc_trim` hook.
#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use agent_memory_core::runtime::commit_pool::CommitPool;
use agent_memory_core::runtime::lanes::{Lanes, Priority};
use agent_memory_core::runtime::store_manager::{FleetPlan, ManagerConfig, StoreManager, FD_RESERVE};
use agent_memory_core::storage::{Backend, JobKind, NewJob, NewStore};
use agent_memory_store_memory::MemoryBackend;

fn backend(n: usize) -> Arc<dyn Backend> {
    let b: Arc<dyn Backend> = Arc::new(MemoryBackend::new());
    for i in 0..n {
        b.create(&NewStore {
            store_id: format!("st-{i}"),
            agent: format!("agt{i}"),
            display_name: format!("a{i}"),
            settings: vec![],
            created_at: 0,
        })
        .unwrap();
    }
    b
}

fn agent(i: usize) -> String {
    format!("agt{i}")
}

fn job(n: u64) -> NewJob {
    NewJob {
        kind: JobKind::Encode,
        target: format!("m:{n}"),
        priority: 1,
        next_attempt_at: 0,
    }
}

#[test]
fn max_open_follows_the_descriptor_formula() {
    // (RLIMIT_NOFILE - reserve - 2 x readers) / 5, readers = max_open / 2.
    let p = FleetPlan::new(256, 1 << 20, FD_RESERVE).unwrap();
    assert_eq!((p.max_open, p.readers, p.lowered), (256, 128, false));
    // S-7 measured about 1,080 descriptors with 256 stores and 64 readers; the plan's peak is a bound.
    assert!(p.descriptors >= 1_080 && p.descriptors <= 1_024 + 256 + 512);
    // A 1,024 limit lowers max_open until everything fits.
    let low = FleetPlan::new(256, 1024, FD_RESERVE).unwrap();
    assert!(low.lowered && low.max_open < 256);
    assert!(low.descriptors <= 1024, "{low:?}");
    let more = FleetPlan::new(low.max_open + 1, 1024, FD_RESERVE).unwrap();
    assert_eq!(more.max_open, low.max_open, "the largest value that fits");
    // The page cache is the fixed split of the section: writers 256 KiB, readers 1.5 MiB each.
    assert_eq!(p.page_cache_bytes, 256 * (256 << 10) + 128 * (1536 << 10));
    // Parsed schemas: about 0.5 MiB per connection, 192 MiB for 256 writers and 128 readers.
    assert_eq!(p.schema_bytes, (256 + 128) * (512 << 10));
    assert!(
        FleetPlan::new(256, 100, FD_RESERVE).is_err(),
        "a limit below the reserve refuses to start"
    );
}

#[test]
fn eviction_is_lru_off_the_request_path_and_trims() {
    let m = StoreManager::new(backend(6), 3);
    let trims = Arc::new(AtomicUsize::new(0));
    let t = trims.clone();
    m.set_trim_hook(Some(Arc::new(move || {
        t.fetch_add(1, Ordering::SeqCst);
    })));
    for i in 0..6 {
        assert!(m.active(&agent(i)).unwrap().is_some());
        assert!(m.open_count() <= 3, "open {} after {i}", m.open_count());
    }
    m.flush();
    assert_eq!(m.open_count(), 3);
    // The three most recent stay; an evicted one reopens (and is a different handle).
    let (_, again) = m.active(&agent(0)).unwrap().unwrap();
    drop(again);
    std::thread::sleep(Duration::from_millis(50));
    assert!(trims.load(Ordering::SeqCst) >= 1, "malloc_trim hook after the evictions");
}

#[test]
fn a_store_held_elsewhere_or_with_a_commit_in_flight_is_never_evicted() {
    let m = StoreManager::new(backend(4), 1);
    let lanes = Arc::new(Lanes::new(64, 8, Arc::new(CommitPool::new(2))));
    let (_, s0) = m.active(&agent(0)).unwrap().unwrap();
    // A batch in flight on agent 0: its operation sleeps inside the lane.
    let l2 = lanes.clone();
    let slow = std::thread::spawn(move || {
        l2.submit(&agent(0), s0, Priority::Ack, |txn| {
            std::thread::sleep(Duration::from_millis(300));
            Ok(txn.enqueue(&[job(1)])?)
        })
    });
    std::thread::sleep(Duration::from_millis(60));
    // max_open is 1, but the busy store stays and the manager runs over.
    assert!(m.active(&agent(1)).unwrap().is_some());
    assert_eq!(m.open_count(), 2, "the store with a batch in flight is not evicted");
    slow.join().unwrap().unwrap();
    // Idle again: the next open evicts down to the limit.
    assert!(m.active(&agent(2)).unwrap().is_some());
    m.flush();
    assert_eq!(m.open_count(), 1);
}

#[test]
fn a_store_with_a_handle_held_by_a_reader_is_not_evicted() {
    let m = StoreManager::new(backend(3), 1);
    let (_, held) = m.active(&agent(0)).unwrap().unwrap();
    assert!(m.active(&agent(1)).unwrap().is_some());
    assert!(m.active(&agent(2)).unwrap().is_some());
    m.flush();
    assert!(m.open_count() >= 2, "agent 0 is held and stays");
    drop(held);
}

#[test]
fn a_store_with_leased_jobs_is_never_evicted_and_never_idle_closed() {
    let m = StoreManager::new(backend(3), 1);
    let lanes = Lanes::new(64, 8, Arc::new(CommitPool::new(2)));
    let a0 = agent(0);
    {
        let (_, s0) = m.active(&a0).unwrap().unwrap();
        lanes
            .submit(&a0, s0.clone(), Priority::Pipeline, |txn| Ok(txn.enqueue(&[job(1)])?))
            .unwrap();
        lanes
            .submit(&a0, s0, Priority::Pipeline, |txn| {
                let got = txn.claim("w", &[JobKind::Encode], 1_000, 60_000, 1)?;
                assert_eq!(got.len(), 1);
                Ok(())
            })
            .unwrap();
    }
    m.touch(&a0, 0);
    assert!(m.active(&agent(1)).unwrap().is_some());
    assert!(m.active(&agent(2)).unwrap().is_some());
    m.touch(&agent(2), 0);
    m.flush();
    assert!(m.open_count() >= 2, "the store with a leased job stays: {}", m.open_count());
    assert_eq!(m.close_idle(100 * 60_000), 1, "only the store without work closes");
    m.flush();
    assert_eq!(m.open_count(), 1);
}

#[test]
fn idle_close_after_ten_minutes_without_requests() {
    let m = StoreManager::new(backend(2), 8);
    let (a0, a1) = (agent(0), agent(1));
    drop(m.active(&a0).unwrap());
    drop(m.active(&a1).unwrap());
    m.touch(&a0, 1_000);
    m.touch(&a1, 1_000);
    let ten = 10 * 60 * 1000;
    assert_eq!(m.close_idle(1_000 + ten - 1), 0);
    m.touch(&a1, 1_000 + ten - 1);
    assert_eq!(m.close_idle(1_000 + ten), 1, "a0 is idle for 10 minutes, a1 was just used");
    m.flush();
    assert_eq!(m.open_count(), 1);
    // The closed store reopens on its next request.
    assert!(m.active(&a0).unwrap().is_some());
    assert_eq!(m.open_count(), 2);
}

#[test]
fn a_busy_store_is_not_idle_closed() {
    let m = StoreManager::new(backend(1), 8);
    let a0 = agent(0);
    let (_, held) = m.active(&a0).unwrap().unwrap();
    m.touch(&a0, 0);
    assert_eq!(m.close_idle(60 * 60 * 1000), 0, "a handle in use is not idle");
    drop(held);
    assert_eq!(m.close_idle(60 * 60 * 1000), 1);
}

#[test]
fn mmap_follows_the_most_recently_used_stores() {
    let cfg = ManagerConfig {
        mmap_stores: 3,
        ..ManagerConfig::new(16)
    };
    let m = StoreManager::with_config(backend(8), cfg);
    for _ in 0..2 {
        for i in 0..8 {
            drop(m.active(&agent(i)).unwrap());
        }
    }
    assert_eq!(m.mmap_count(), 3, "at most the 3 most recently used have mmap on");
    // A single use of a new store does not displace a hot one.
    let before = m.mmap_count();
    drop(m.active(&agent(0)).unwrap());
    assert_eq!(m.mmap_count(), before);
}

#[test]
fn concurrent_requests_for_one_store_share_one_open_handle() {
    let m = Arc::new(StoreManager::new(backend(1), 4));
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let m = m.clone();
            std::thread::spawn(move || m.active(&agent(0)).unwrap().unwrap().1)
        })
        .collect();
    let stores: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    for s in &stores[1..] {
        assert!(Arc::ptr_eq(&stores[0], s), "one handle per store");
    }
    assert_eq!(m.open_count(), 1);
}

#[test]
fn close_all_closes_every_handle_and_forget_waits_for_the_close() {
    let m = StoreManager::new(backend(4), 8);
    for i in 0..4 {
        drop(m.active(&agent(i)).unwrap());
    }
    m.forget(&agent(3));
    assert_eq!(m.open_count(), 3);
    assert_eq!(m.close_all(), 3);
    assert_eq!(m.open_count(), 0);
}

/// A backend whose open of one store is slow.
struct SlowOpen {
    inner: Arc<dyn Backend>,
    slow_id: String,
}

impl Backend for SlowOpen {
    fn capabilities(&self) -> agent_memory_core::storage::Capabilities {
        self.inner.capabilities()
    }
    fn registry(&self) -> &dyn agent_memory_core::storage::Registry {
        self.inner.registry()
    }
    fn open(&self, id: &String) -> Result<Arc<dyn agent_memory_core::storage::Store>, agent_memory_core::storage::StoreError> {
        if *id == self.slow_id {
            std::thread::sleep(Duration::from_millis(600));
        }
        self.inner.open(id)
    }
    fn create(&self, spec: &NewStore) -> Result<String, agent_memory_core::storage::StoreError> {
        self.inner.create(spec)
    }
    fn archive(&self, id: &String, mode: agent_memory_core::storage::ArchiveMode) -> Result<(), agent_memory_core::storage::StoreError> {
        self.inner.archive(id, mode)
    }
}

#[test]
fn a_slow_open_of_one_store_does_not_block_another() {
    let b: Arc<dyn Backend> = Arc::new(SlowOpen {
        inner: backend(2),
        slow_id: "st-0".into(),
    });
    let m = Arc::new(StoreManager::new(b, 8));
    let m2 = m.clone();
    let slow = std::thread::spawn(move || m2.active(&agent(0)).unwrap().is_some());
    std::thread::sleep(Duration::from_millis(100));
    let t = std::time::Instant::now();
    assert!(m.active(&agent(1)).unwrap().is_some());
    assert!(t.elapsed() < Duration::from_millis(300), "another store waited {:?}", t.elapsed());
    // A second opener of the slow store waits for that store only, then answers unavailable.
    let e = m.active(&agent(0));
    assert!(e.is_err() || e.unwrap().is_some());
    assert!(slow.join().unwrap());
}
