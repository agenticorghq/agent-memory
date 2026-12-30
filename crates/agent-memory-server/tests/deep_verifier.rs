//! When a server has the deep verifier read again: which settings turn it on, and what doesn't stop the server.
//!
//! `AGENT_MEMORY_MODEL_DIR=.. AGENT_MEMORY_VERIFIER_DIR=.. AGENT_MEMORY_DEEP_VERIFIER_DIR=.. cargo test --release --workspace
//! --test deep_verifier -- --ignored`
#![forbid(unsafe_code)]
#![cfg(feature = "embed")]

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::ports::SystemClock;
use agent_memory_embed::cache::ModelCache;
use agent_memory_embed::GRANITE_R2;
use agent_memory_server::config_file::FileConfig;
use agent_memory_server::init::{self, InitOptions};
use agent_memory_server::model::{DownloadMode, ModelsConfig};
use agent_memory_server::{BackendChoice, Layout, Running, ServeConfig, Settings};

const PAIR: (&str, &str) = ("Where is the spare key?", "The spare key is in the blue tin.");
const WAIT: Duration = Duration::from_secs(1);

fn dir(env: &str) -> PathBuf {
    PathBuf::from(std::env::var(env).unwrap_or_else(|_| panic!("{env} is not set")))
}

fn temp_base() -> PathBuf {
    std::env::var_os("TMPDIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let d = std::env::temp_dir();
            if d.as_os_str().is_empty() {
                PathBuf::from("/tmp")
            } else {
                d
            }
        })
}

/// A server whose `[recall]` names both verifiers and has `more`. `embedder`: what is in the model cache of the embedder.
fn start(_tag: &str, more: &str, embedder: impl Fn(&Path)) -> (Result<Running, String>, PathBuf) {
    static N: AtomicU64 = AtomicU64::new(0);
    let root = temp_base().join(format!("d{:x}-{:x}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&root);
    let layout = Layout::new(root.join("data"));
    let socket = root.join("run/s.sock");
    init::run(InitOptions {
        layout: layout.clone(),
        settings: Settings {
            tls_listen: "127.0.0.1:0".into(),
            socket: Some(socket.to_string_lossy().into_owned()),
        },
        owner_admin_key: false,
        service_admin: None,
        config_dir: Some(root.join("cfg")),
    })
    .expect("init");
    embedder(&in_cache(&root));
    let mut cfg = ServeConfig::new(layout);
    cfg.backend = BackendChoice::Memory;
    cfg.clock = Arc::new(SystemClock);
    cfg.unix_socket = Some(Some(socket));
    cfg.tls_listen = Some(None);
    cfg.models = Some(ModelsConfig {
        download: DownloadMode::Manual,
        ..Default::default()
    });
    let text = format!(
        "[recall]\nverifier_model_dir = {:?}\ndeep_verifier_model_dir = {:?}\n{more}\n",
        dir("AGENT_MEMORY_VERIFIER_DIR"),
        dir("AGENT_MEMORY_DEEP_VERIFIER_DIR"),
    );
    cfg.file = FileConfig::from_text(&text, "test").unwrap();
    (agent_memory_server::start(cfg), root)
}

fn in_cache(root: &Path) -> PathBuf {
    let dir = ModelCache::new(root.join("data/models")).dir_for(&GRANITE_R2);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn whole(to: &Path) {
    for f in GRANITE_R2.files {
        symlink(dir("AGENT_MEMORY_MODEL_DIR").canonicalize().unwrap().join(f.name), to.join(f.name)).unwrap();
    }
}

/// What the server's deep verifier says about a pair that it accepts. `None`: it has none.
fn reads_again(server: &Running) -> Option<Option<f32>> {
    let verifier = server.gateway.engine.verifier().expect("the first verifier");
    assert!(verifier.verify(&[PAIR]).unwrap()[0].support > 0.5);
    let scores = verifier.deeper()?.verify_within(&[PAIR], WAIT);
    Some(scores.ok().flatten().map(|s| s[0].support))
}

fn stop(server: Running, root: PathBuf) {
    server.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[ignore = "requires the embedder and both verifiers on disk"]
fn recall_that_checks_has_it_and_nobody_else() {
    let adapter = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../artifacts/second_stage_granite_r2.bin");
    let adapter = format!("verify_on_read = true\nsecond_stage_check = true\nsecond_stage_adapter = {adapter:?}");
    for (tag, more, on) in [
        ("on", "verify_on_read = true", true),
        ("off", "verify_on_read = false", false),
        ("adapter", adapter.as_str(), false),
    ] {
        let (server, root) = start(tag, more, whole);
        let server = server.unwrap();
        assert_eq!(server.gateway.engine.second_stage().is_some(), tag == "adapter", "{tag}");
        let read = reads_again(&server);
        assert_eq!(read.is_some(), on, "{tag}");
        assert!(read.is_none_or(|support| support.unwrap() > 0.5), "{tag}: {read:?}");
        stop(server, root);
    }
}

#[test]
#[ignore = "requires the embedder and both verifiers on disk"]
fn a_damaged_embedder_does_not_stop_the_server() {
    let damaged = |to: &Path| {
        whole(to);
        std::fs::remove_file(to.join("model.safetensors")).unwrap();
        std::fs::write(to.join("model.safetensors"), b"half").unwrap();
    };
    let (server, root) = start("damaged", "verify_on_read = true", damaged);
    let server = server.unwrap();
    assert_eq!(reads_again(&server), None);
    stop(server, root);
}

#[test]
#[ignore = "requires the embedder and both verifiers on disk"]
fn it_loads_once_the_embedder_is_there() {
    let (server, root) = start("later", "verify_on_read = true", |_| ());
    let server = server.unwrap();
    whole(&in_cache(&root));
    let started = Instant::now();
    while reads_again(&server) == Some(None) {
        assert!(started.elapsed() < Duration::from_secs(30), "it never loaded");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(reads_again(&server).unwrap().unwrap() > 0.5);
    stop(server, root);
}
