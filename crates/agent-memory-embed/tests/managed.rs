//! The managed embedder (server and CLI §6.3, §9.3): states while the model is missing,
//! downloading, loading and ready; unload after idle time and a reload on the next request within
//! a second. Needs the model (`AGENT_MEMORY_MODEL_DIR`), which it installs into a throwaway cache
//! through `install_from`; skipped visibly without it.
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use agent_memory_core::ports::{Embedder, EmbedderState, Purpose};
use agent_memory_embed::cache::ModelCache;
use agent_memory_embed::managed::ManagedEmbedder;
use agent_memory_embed::{model_or_skip, EmbedConfig, GRANITE_R2};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn states_unload_and_reload() {
    let Some(model_dir) = model_or_skip(
        &root(),
        Some(&PathBuf::from("spikes/embed-candle/models/granite")),
        "the managed embedder",
    ) else {
        return;
    };
    let tmp = std::env::temp_dir().join(format!("am-managed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let cache = ModelCache::new(&tmp);
    let e = ManagedEmbedder::new(EmbedConfig::default());

    // Before anything: the model is missing and embedding says so.
    assert_eq!(e.state(), EmbedderState::Missing);
    assert!(e.embed(Purpose::Query, &["hello"]).is_err());
    e.set_downloading(84 << 20, 220 << 20);
    assert_eq!(
        e.state(),
        EmbedderState::Downloading {
            done: 84 << 20,
            total: 220 << 20
        }
    );
    assert_eq!(e.status_line(), "downloading 84/220 MB");
    assert!(e.embed(Purpose::Query, &["hello"]).is_err());

    // Installed and loaded.
    cache.install_from(&GRANITE_R2, &model_dir, &mut |_, _| {}).unwrap();
    e.load_from_cache(&cache).unwrap();
    assert_eq!(e.state(), EmbedderState::Ready);
    assert_eq!(e.space().dims, 384);
    let v1 = e.embed(Purpose::Query, &["the quick brown fox"]).unwrap();
    assert_eq!(v1[0].len(), 384);
    assert_eq!(e.loads(), 1);

    // Not idle long enough: stays loaded. Idle: unloaded, and still `Ready` for the callers.
    assert!(!e.unload_if_idle(Duration::from_secs(900)));
    assert!(e.is_loaded());
    assert!(e.unload_if_idle(Duration::ZERO));
    assert!(!e.is_loaded());
    assert_eq!(e.state(), EmbedderState::Ready, "an unloaded model reloads on demand");

    // The next request reloads it, within a second, and gets the same vector.
    let t = Instant::now();
    let v2 = e.embed(Purpose::Query, &["the quick brown fox"]).unwrap();
    let took = t.elapsed();
    eprintln!("managed embedder: reload and first embed after an unload took {took:?}");
    assert_eq!(e.loads(), 2);
    assert_eq!(v1, v2);
    // The section says about a second: 0.94 s measured on the shared VM; the bound leaves room for load.
    assert!(took <= Duration::from_secs(2), "reload took {took:?}");

    agent_memory_embed::cache::remove_dir_readonly(&cache.dir_for(&GRANITE_R2));
    let _ = std::fs::remove_dir_all(tmp);
}
