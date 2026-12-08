//! `model install --from` and `download = "manual"` make no connection: the process-wide counter of
//! connection attempts stays at zero (the server's manual-mode test also runs in a network
//! namespace). Its own test binary, so no other test's downloads count.
#![forbid(unsafe_code)]
#![cfg(feature = "download")]

use std::sync::atomic::Ordering;

use agent_memory_embed::cache::ModelCache;
use agent_memory_embed::download::CONNECTION_ATTEMPTS;
use agent_memory_embed::manifest::ModelFile;
use agent_memory_embed::{Manifest, GRANITE_R2};

#[test]
fn installing_from_a_directory_makes_no_connection() {
    let data = vec![3u8; 5_000];
    let files: Vec<ModelFile> = ["config.json", "model.safetensors", "tokenizer.json"]
        .iter()
        .map(|n| ModelFile {
            name: n,
            size: data.len() as u64,
            blake3: Box::leak(blake3::hash(&data).to_hex().to_string().into_boxed_str()),
        })
        .collect();
    let m = Manifest {
        files: Box::leak(files.into_boxed_slice()),
        ..GRANITE_R2
    };
    let src = std::env::temp_dir().join(format!("am-offline-src-{}", std::process::id()));
    let root = std::env::temp_dir().join(format!("am-offline-root-{}", std::process::id()));
    std::fs::create_dir_all(&src).unwrap();
    for f in m.files {
        std::fs::write(src.join(f.name), &data).unwrap();
    }
    let cache = ModelCache::new(&root);
    cache.install_from(&m, &src, &mut |_, _| {}).unwrap();
    assert!(cache.is_installed(&m));
    assert_eq!(CONNECTION_ATTEMPTS.load(Ordering::SeqCst), 0, "--from makes no connection");
    agent_memory_embed::cache::remove_dir_readonly(&root.join(agent_memory_embed::cache::cache_id(&m)));
    let _ = std::fs::remove_dir_all(src);
    let _ = std::fs::remove_dir_all(root);
}
