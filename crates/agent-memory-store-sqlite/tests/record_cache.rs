//! P1b capacity fix 3: `StoreManager::active` keeps the agent's registry record in its open entry
//! instead of querying the registry on every request, and every registry change that can touch a
//! record invalidates it at once (no stale read after `agent delete`, `detach`, ...).
//!
//! The cache is shown by changing the registry *behind the manager's back* (through the raw backend,
//! which does not advance the manager's epoch): the manager keeps answering from its cache until the
//! TTL. The invalidations are shown by making the same changes through `manager.backend()`, as the
//! engine and the admin API do: the very next `active` call sees them, with the store still open.
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use agent_memory_core::runtime::store_manager::{ManagerConfig, StoreManager};
use agent_memory_core::storage::*;
use agent_memory_store_sqlite::{SqliteBackend, SqliteConfig};

fn root(tag: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!("am-rec-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&p);
    p
}

fn new_store(b: &dyn Backend, agent: &str) -> StoreId {
    b.create(&NewStore {
        store_id: format!("st-{agent}"),
        agent: agent.into(),
        display_name: format!("name of {agent}"),
        settings: vec![],
        created_at: 7,
    })
    .unwrap()
}

struct Fx {
    raw: Arc<SqliteBackend>,
    m: StoreManager,
    root: PathBuf,
}

fn fx(tag: &str, ttl: Duration) -> Fx {
    let root = root(tag);
    let raw = Arc::new(SqliteBackend::open(SqliteConfig::new(&root)).unwrap());
    let cfg = ManagerConfig {
        record_ttl: ttl,
        ..ManagerConfig::new(8)
    };
    let m = StoreManager::with_config(raw.clone(), cfg);
    Fx { raw, m, root }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn set_state(b: &dyn Backend, agent: &str, state: AgentState) {
    b.registry()
        .apply(RegistryChange::SetState {
            agent: agent.into(),
            state,
        })
        .unwrap();
}

fn active(m: &StoreManager, agent: &str) -> Option<StoreRecord> {
    m.active(&agent.to_string()).unwrap().map(|(rec, _)| rec)
}

#[test]
fn the_record_is_cached_while_the_store_is_open() {
    let f = fx("cached", Duration::from_secs(60));
    new_store(f.raw.as_ref(), "agt_a");
    let first = active(&f.m, "agt_a").unwrap();
    assert_eq!(first.display_name, "name of agt_a");
    // The registry says archived behind the manager's back: the open entry still answers.
    set_state(f.raw.as_ref(), "agt_a", AgentState::Archived);
    assert_eq!(active(&f.m, "agt_a").unwrap(), first, "served from the entry, no registry query");
    // Changes that never touch a record (a use time, credentials, indexes) do not invalidate either.
    f.m.backend()
        .registry()
        .apply(RegistryChange::Touch {
            agent: "agt_a".into(),
            at: 5,
        })
        .unwrap();
    assert!(active(&f.m, "agt_a").is_some(), "a touch keeps the cache");
    // A record-changing call through the manager's backend does.
    set_state(f.m.backend().as_ref(), "agt_a", AgentState::Archived);
    assert!(active(&f.m, "agt_a").is_none());
}

#[test]
fn a_cached_record_expires() {
    let f = fx("ttl", Duration::from_millis(100));
    new_store(f.raw.as_ref(), "agt_a");
    assert!(active(&f.m, "agt_a").is_some());
    set_state(f.raw.as_ref(), "agt_a", AgentState::Archived);
    assert!(active(&f.m, "agt_a").is_some());
    std::thread::sleep(Duration::from_millis(150));
    assert!(
        active(&f.m, "agt_a").is_none(),
        "a change made behind the manager's back shows after the TTL"
    );
}

#[test]
fn a_registry_state_change_invalidates() {
    let f = fx("state", Duration::from_secs(60));
    new_store(f.raw.as_ref(), "agt_a");
    let b = f.m.backend().clone();
    assert!(active(&f.m, "agt_a").is_some());
    for state in [AgentState::Archived, AgentState::Detached] {
        set_state(b.as_ref(), "agt_a", state);
        assert!(active(&f.m, "agt_a").is_none(), "{state:?}");
        set_state(b.as_ref(), "agt_a", AgentState::Active);
        let rec = active(&f.m, "agt_a").unwrap();
        assert_eq!(rec.state, AgentState::Active);
    }
}

#[test]
fn archive_delete_and_a_new_agent_of_the_same_name_invalidate() {
    let f = fx("archive", Duration::from_secs(60));
    let b = f.m.backend().clone();
    let id = new_store(b.as_ref(), "agt_a");
    let old = active(&f.m, "agt_a").unwrap();
    // `agent delete`: archived (no forget in between: the open entry must not answer).
    b.archive(&id, ArchiveMode::Archive).unwrap();
    assert!(active(&f.m, "agt_a").is_none(), "archived");
    // Restored from `trash/` (`agent attach`): active again at once.
    let trashed = std::fs::read_dir(f.root.join("trash")).unwrap().flatten().next().unwrap().path();
    f.m.forget(&"agt_a".to_string());
    b.attach(&trashed, Some(&"agt_a".to_string())).unwrap();
    assert_eq!(active(&f.m, "agt_a").unwrap().state, AgentState::Active, "attached back");
    // `agent delete --purge`: the record is gone.
    let id2 = new_store(b.as_ref(), "agt_b");
    assert!(active(&f.m, "agt_b").is_some());
    b.archive(&id2, ArchiveMode::Purge).unwrap();
    assert!(active(&f.m, "agt_b").is_none(), "purged");
    // The same agent id created again is the new record, not the cached one.
    f.m.forget(&"agt_b".to_string());
    let id3 = b
        .create(&NewStore {
            store_id: "st-agt_b-2".into(),
            agent: "agt_b".into(),
            display_name: "second life".into(),
            settings: vec![],
            created_at: 9,
        })
        .unwrap();
    let rec = active(&f.m, "agt_b").unwrap();
    assert_eq!((rec.id.clone(), rec.display_name.as_str()), (id3, "second life"));
    assert_ne!(old.id, rec.id);
}

#[test]
fn detach_and_attach_invalidate() {
    let f = fx("move", Duration::from_secs(60));
    let b = f.m.backend().clone();
    let id = new_store(b.as_ref(), "agt_a");
    assert!(active(&f.m, "agt_a").is_some());
    let path = b.detach(&id).unwrap();
    assert!(active(&f.m, "agt_a").is_none(), "detached, the handle still open in the manager");
    f.m.forget(&"agt_a".to_string());
    assert!(active(&f.m, "agt_a").is_none());
    let rec = b.attach(&path, Some(&"agt_a".to_string())).unwrap();
    f.m.forget(&"agt_a".to_string());
    let back = active(&f.m, "agt_a").unwrap();
    assert_eq!((back.state, back.id), (AgentState::Active, rec.id));
}
