//! P1b capacity fix 2: with more hot agents than mmap slots, the store manager does not trade the
//! slots on every request, and a store's reader connections are not closed and reopened (each reopen
//! parses the schema again and, in numbers, piled threads up on SQLite's malloc mutex).
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use agent_memory_core::runtime::store_manager::{ManagerConfig, StoreManager};
use agent_memory_core::storage::*;
use agent_memory_store_sqlite::{SqliteBackend, SqliteConfig};

const AGENTS: usize = 100;
const ROUNDS: usize = 12;

fn root(tag: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!(
        "am-mmap-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&p);
    p
}

fn agent(i: usize) -> String {
    format!("agt{i:03}")
}

fn fleet(r: &PathBuf) -> Arc<SqliteBackend> {
    let b = Arc::new(SqliteBackend::open(SqliteConfig::new(r)).unwrap());
    for i in 0..AGENTS {
        b.create(&NewStore {
            store_id: format!("st-{i:03}"),
            agent: agent(i),
            display_name: format!("A{i}"),
            settings: vec![],
            created_at: 0,
        })
        .unwrap();
    }
    b
}

/// Every request of every agent in turn: the manager's `active` and one read, as a request does.
fn round_robin(m: &StoreManager) {
    for _ in 0..ROUNDS {
        for i in 0..AGENTS {
            let (_, s) = m.active(&agent(i)).unwrap().unwrap();
            drop(s.read().unwrap());
        }
    }
}

#[test]
fn a_hundred_agents_round_robin_cause_almost_no_reader_reopens() {
    let r = root("hundred");
    let b = fleet(&r);
    let cfg = ManagerConfig {
        mmap_stores: 32,
        ..ManagerConfig::new(128)
    };
    let m = StoreManager::with_config(b.clone(), cfg);
    round_robin(&m);
    let opens = b.reader_budget().opens();
    // One reader per store, opened by its first read; none again.
    assert_eq!(
        opens, AGENTS as u64,
        "reader connections opened over {ROUNDS} rounds of {AGENTS} agents"
    );
    // The slots are filled once and then held: no trade per request.
    assert_eq!(m.mmap_count(), 32);
    assert_eq!(m.mmap_changes(), 32, "32 promotions, no demotion while every holder is in use");
    let _ = std::fs::remove_dir_all(r);
}

#[test]
fn a_promotion_changes_the_setting_in_place_and_keeps_the_reader() {
    let r = root("inplace");
    let b = fleet(&r);
    let m = StoreManager::with_config(b.clone(), ManagerConfig::new(128));
    let a = agent(0);
    let (_, s) = m.active(&a).unwrap().unwrap();
    drop(s.read().unwrap());
    assert_eq!(b.reader_budget().opens(), 1);
    // The second use promotes the store: its idle reader takes mmap without a reopen.
    drop(m.active(&a).unwrap());
    assert_eq!(m.mmap_count(), 1);
    drop(s.read().unwrap());
    assert_eq!(b.reader_budget().opens(), 1, "the reader was kept");
    let _ = std::fs::remove_dir_all(r);
}

#[test]
fn an_idle_holder_gives_its_slot_to_a_hot_store() {
    let r = root("idle");
    let b = fleet(&r);
    let cfg = ManagerConfig {
        mmap_stores: 2,
        mmap_hold: Duration::from_millis(150),
        ..ManagerConfig::new(16)
    };
    let m = StoreManager::with_config(b, cfg);
    // Stores 0 and 1 take the slots; store 2 is hot but the holders are not idle yet.
    for _ in 0..2 {
        for i in 0..3 {
            drop(m.active(&agent(i)).unwrap());
        }
    }
    assert_eq!((m.mmap_count(), m.mmap_changes()), (2, 2));
    std::thread::sleep(Duration::from_millis(200));
    // Store 2 keeps being used; the holders have been idle for longer than the hold.
    drop(m.active(&agent(2)).unwrap());
    assert_eq!((m.mmap_count(), m.mmap_changes()), (2, 4), "one demotion and one promotion");
    let _ = std::fs::remove_dir_all(r);
}
