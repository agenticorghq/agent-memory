//! Fleet smoke (plan A3): 2,000 small stores through a store manager of 256 open handles (a
//! smaller fleet by default, see `sizes`). File
//! descriptors and memory stay within the formulas of storage §7.2, and a store with queued
//! writes or leased jobs is never evicted. One test per file: it counts this process' descriptors.
#![forbid(unsafe_code)]
#![allow(non_snake_case)]

use std::sync::Arc;
use std::time::Instant;

use agent_memory_core::runtime::commit_pool::CommitPool;
use agent_memory_core::runtime::lanes::{Lanes, Priority};
use agent_memory_core::runtime::store_manager::{FleetPlan, StoreManager, FDS_PER_READER, FDS_PER_STORE};
use agent_memory_core::storage::*;
use agent_memory_store_sqlite::{SqliteBackend, SqliteConfig};

fn fds() -> u64 {
    std::fs::read_dir("/proc/self/fd").map(|d| d.count() as u64).unwrap_or(0)
}

/// Resident set size in bytes.
fn rss() -> u64 {
    std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split_whitespace().nth(1).and_then(|v| v.parse::<u64>().ok()))
        .map(|p| p * 4096)
        .unwrap_or(0)
}

/// 2,000 stores through 256 handles with `AGENT_MEMORY_FLEET_FULL=1` (about a minute in a debug
/// build); a smaller fleet of the same shape (400 through 64) by default.
fn sizes() -> (usize, usize) {
    if std::env::var_os("AGENT_MEMORY_FLEET_FULL").is_some() {
        (2_000, 256)
    } else {
        (400, 64)
    }
}

#[test]
fn a_fleet_of_small_stores_through_a_few_open_handles() {
    let (STORES, MAX_OPEN) = sizes();
    let root = std::env::temp_dir().join(format!("am-fleet-smoke-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let plan = FleetPlan::new(MAX_OPEN, 1 << 20, 0).unwrap();
    let mut cfg = SqliteConfig::new(&root);
    cfg.reader_pool = plan.readers;
    let backend = Arc::new(SqliteBackend::open(cfg).unwrap());
    let t = Instant::now();
    for n in 0..STORES {
        backend
            .create(&NewStore {
                store_id: format!("st-{n}"),
                agent: format!("agt{n:04}"),
                display_name: format!("a{n}"),
                settings: vec![],
                created_at: 0,
            })
            .unwrap();
    }
    let created = t.elapsed();

    let m = StoreManager::new(backend.clone(), MAX_OPEN);
    let lanes = Lanes::new(64, 16, Arc::new(CommitPool::new(8)));
    let (fd0, rss0) = (fds(), rss());
    let (mut fd_peak, mut open_peak) = (0u64, 0usize);
    let t = Instant::now();
    for n in 0..STORES {
        let agent = format!("agt{n:04}");
        let (_, store) = m.active(&agent).unwrap().unwrap();
        // A read on every store (a reader opens), a write on every tenth.
        store.read().unwrap().revision().unwrap();
        if n % 10 == 0 {
            lanes
                .submit(&agent, store.clone(), Priority::Ack, |txn| {
                    Ok(txn.enqueue(&[NewJob {
                        kind: JobKind::Encode,
                        target: "m:1".into(),
                        priority: 1,
                        next_attempt_at: 0,
                    }])?)
                })
                .unwrap();
        }
        // A store with a leased job must never be evicted: lease one in store 7.
        if n == 7 {
            lanes
                .submit(&agent, store.clone(), Priority::Pipeline, |txn| {
                    Ok(txn.enqueue(&[NewJob {
                        kind: JobKind::Link,
                        target: "m:2".into(),
                        priority: 1,
                        next_attempt_at: 0,
                    }])?)
                })
                .unwrap();
            lanes
                .submit(&agent, store.clone(), Priority::Pipeline, |txn| {
                    assert_eq!(txn.claim("w", &[JobKind::Link], 1, 3_600_000, 1)?.len(), 1);
                    Ok(())
                })
                .unwrap();
        }
        drop(store);
        fd_peak = fd_peak.max(fds());
        open_peak = open_peak.max(m.open_count());
    }
    let walked = t.elapsed();
    m.flush();
    let (fd1, rss1) = (fds(), rss());

    // Descriptors within the formula: 5 per open store and 2 per pooled reader, plus what the
    // process had open before, plus a few closing stores and the leased one.
    let formula = fd0 + FDS_PER_STORE * (MAX_OPEN as u64 + 8) + FDS_PER_READER * plan.readers as u64 + 16;
    eprintln!(
        "fleet smoke: {STORES} stores created in {created:?}, walked in {walked:?}; open peak {open_peak}, fds before {fd0}, peak {fd_peak}, after {fd1} (formula bound {formula}); rss {} MiB -> {} MiB (budget {} MiB)",
        rss0 >> 20,
        rss1 >> 20,
        plan.rss_bytes() >> 20
    );
    assert!(open_peak <= MAX_OPEN + 8, "open handles {open_peak}");
    assert!(fd_peak <= formula, "descriptors {fd_peak} over the formula {formula}");
    assert!(
        rss1.saturating_sub(rss0) <= plan.rss_bytes() + (64 << 20),
        "RSS grew {} MiB, budget {} MiB",
        rss1.saturating_sub(rss0) >> 20,
        plan.rss_bytes() >> 20
    );
    assert!(backend.reader_budget().live() <= plan.readers, "readers within the pool");
    // The leased store is still open.
    let (_, seven) = m.active(&"agt0007".to_string()).unwrap().unwrap();
    assert_eq!(seven.read().unwrap().pipeline_depth().unwrap().leased_jobs, 1);
    drop(seven);
    // Idle close: the first sweep starts every handle's idle clock, the second finds them idle.
    m.close_idle(0);
    assert!(m.close_idle(i64::MAX / 2) > 0);
    m.flush();
    assert!(m.open_count() >= 1, "the store with a leased job is not idle-closed");
    let left = m.open_count();
    assert_eq!(m.close_all(), left);
    assert_eq!(m.open_count(), 0);
    let _ = std::fs::remove_dir_all(root);
}
