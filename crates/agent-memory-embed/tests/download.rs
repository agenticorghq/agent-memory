//! SC-9, the download half (plan A5), against a local HTTP fixture server that this test starts:
//! never the real model host. A mid-stream failure resumes by range; a corrupted byte or a size
//! overrun installs nothing; a mirror serving other bytes is refused; `--from` works offline; the
//! content-addressed cache and its modes; the unload and reload of the managed embedder.
#![forbid(unsafe_code)]
#![cfg(feature = "download")]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_memory_embed::cache::{cache_id, CacheError, ModelCache};
use agent_memory_embed::download::{download, DownloadError, Options};
use agent_memory_embed::{Manifest, GRANITE_R2};

// ---- the fixture model ---------------------------------------------------------------------------

fn bytes(seed: u8, n: usize) -> Vec<u8> {
    let mut x = u64::from(seed).wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1);
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

struct Fixture {
    manifest: Manifest,
    files: Vec<(&'static str, Vec<u8>)>,
}

fn fixture(tag: u8) -> Fixture {
    let files: Vec<(&'static str, Vec<u8>)> = vec![
        ("config.json", bytes(tag, 1_216)),
        ("model.safetensors", bytes(tag + 1, 600_000)),
        ("tokenizer.json", bytes(tag + 2, 120_000)),
    ];
    let mf: Vec<agent_memory_embed::manifest::ModelFile> = files
        .iter()
        .map(|(n, b)| agent_memory_embed::manifest::ModelFile {
            name: n,
            size: b.len() as u64,
            blake3: Box::leak(blake3::hash(b).to_hex().to_string().into_boxed_str()),
        })
        .collect();
    let manifest = Manifest {
        model: "fixture-model",
        repo: "fixture/model",
        revision: "rev0",
        files: Box::leak(mf.into_boxed_slice()),
        ..GRANITE_R2
    };
    Fixture { manifest, files }
}

// ---- the fixture server --------------------------------------------------------------------------

#[derive(Default)]
struct Script {
    files: HashMap<String, Vec<u8>>,
    /// Paths whose first response stops after this many bytes (Content-Length says more).
    cut_first: HashMap<String, usize>,
    /// Paths served with their first byte flipped.
    corrupt: Vec<String>,
    /// Paths served with this many extra bytes after the real content.
    overrun: HashMap<String, usize>,
    /// Every request: path and Range header.
    log: Vec<(String, Option<String>)>,
    cut_done: Vec<String>,
}

struct Server {
    base: String,
    script: Arc<Mutex<Script>>,
    connections: Arc<AtomicU64>,
}

impl Server {
    fn start(fx: &Fixture, prefix: &str) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let mut script = Script::default();
        for (n, b) in &fx.files {
            script.files.insert(
                format!("/{prefix}{}/resolve/{}/{n}", fx.manifest.repo, fx.manifest.revision),
                b.clone(),
            );
        }
        let script = Arc::new(Mutex::new(script));
        let connections = Arc::new(AtomicU64::new(0));
        let (s2, c2) = (script.clone(), connections.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                c2.fetch_add(1, Ordering::SeqCst);
                let s3 = s2.clone();
                std::thread::spawn(move || {
                    let _ = serve(stream, &s3);
                });
            }
        });
        Server {
            base: format!(
                "http://{addr}{}",
                if prefix.is_empty() {
                    String::new()
                } else {
                    format!("/{}", prefix.trim_end_matches('/'))
                }
            ),
            script,
            connections,
        }
    }
}

fn serve(mut s: TcpStream, script: &Mutex<Script>) -> std::io::Result<()> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = s.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let text = String::from_utf8_lossy(&buf).to_string();
    let path = text.lines().next().unwrap_or("").split(' ').nth(1).unwrap_or("").to_string();
    let range = text
        .lines()
        .find_map(|l| l.to_ascii_lowercase().strip_prefix("range: bytes=").map(|r| r.trim().to_string()));
    let (body, cut, status_ok) = {
        let mut sc = script.lock().unwrap();
        sc.log.push((path.clone(), range.clone()));
        let Some(content) = sc.files.get(&path).cloned() else {
            drop(sc);
            s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
            return Ok(());
        };
        let mut content = content;
        if sc.corrupt.contains(&path) {
            content[0] ^= 0xff;
        }
        if let Some(extra) = sc.overrun.get(&path) {
            content.extend(std::iter::repeat_n(7u8, *extra));
        }
        let cut = if !sc.cut_done.contains(&path) {
            sc.cut_first.get(&path).copied()
        } else {
            None
        };
        if cut.is_some() {
            sc.cut_done.push(path.clone());
        }
        (content, cut, true)
    };
    let _ = status_ok;
    let (start, status) = match range
        .as_deref()
        .and_then(|r| r.strip_suffix('-'))
        .and_then(|r| r.parse::<usize>().ok())
    {
        Some(st) if st < body.len() => (st, 206),
        _ => (0, 200),
    };
    let part = &body[start..];
    let mut head = format!("HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n", part.len());
    if status == 206 {
        head.push_str(&format!("Content-Range: bytes {start}-{}/{}\r\n", body.len() - 1, body.len()));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes())?;
    match cut {
        Some(n) => {
            s.write_all(&part[..n.min(part.len())])?;
            s.flush()?;
            // Drop the connection mid-body.
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
        None => {
            s.write_all(part)?;
        }
    }
    Ok(())
}

// ---- helpers -------------------------------------------------------------------------------------

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!("am-dl-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&p);
    p
}

fn fast(mirrors: Vec<String>, attempts: u32) -> Options {
    Options {
        mirrors,
        backoff: (Duration::from_millis(10), Duration::from_millis(40)),
        max_attempts: Some(attempts),
    }
}

fn path_of(fx: &Fixture, name: &str) -> String {
    format!("/{}/resolve/{}/{name}", fx.manifest.repo, fx.manifest.revision)
}

fn run(fx: &Fixture, cache: &ModelCache, opts: &Options) -> Result<PathBuf, DownloadError> {
    download(&fx.manifest, cache, opts, &mut |_| {}, &AtomicBool::new(false))
}

fn cleanup(p: &Path) {
    agent_memory_embed::cache::remove_dir_readonly(p);
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            agent_memory_embed::cache::remove_dir_readonly(&e.path());
        }
    }
    let _ = std::fs::remove_dir_all(p);
}

// ---- the tests -----------------------------------------------------------------------------------

#[test]
fn downloads_verifies_and_installs_atomically_with_the_modes_of_the_section() {
    let fx = fixture(10);
    let srv = Server::start(&fx, "");
    let root = tmp("ok");
    let cache = ModelCache::new(&root);
    let mut seen = Vec::new();
    let dir = download(
        &fx.manifest,
        &cache,
        &fast(vec![srv.base.clone()], 1),
        &mut |p| seen.push((p.done, p.total)),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(dir, root.join(cache_id(&fx.manifest)));
    assert!(cache.is_installed(&fx.manifest));
    cache.verify_installed(&fx.manifest).unwrap();
    let total: u64 = fx.files.iter().map(|f| f.1.len() as u64).sum();
    assert_eq!(seen.last().map(|x| x.1), Some(total));
    assert!(seen.iter().any(|(d, _)| *d > 0 && *d < total), "progress while streaming");
    // `0400` files in a `0500` directory; the partial directory is gone.
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o500);
    for (n, _) in &fx.files {
        assert_eq!(std::fs::metadata(dir.join(n)).unwrap().permissions().mode() & 0o777, 0o400, "{n}");
    }
    assert!(!cache.partial_dir_for(&fx.manifest).exists());
    // Installed: a second call makes no request.
    let before = srv.connections.load(Ordering::SeqCst);
    run(&fx, &cache, &fast(vec![srv.base.clone()], 1)).unwrap();
    assert_eq!(srv.connections.load(Ordering::SeqCst), before);
    cleanup(&root);
}

#[test]
fn an_injected_mid_stream_failure_resumes_by_range() {
    let fx = fixture(20);
    let srv = Server::start(&fx, "");
    let w = path_of(&fx, "model.safetensors");
    srv.script.lock().unwrap().cut_first.insert(w.clone(), 250_000);
    let root = tmp("resume");
    let cache = ModelCache::new(&root);
    run(&fx, &cache, &fast(vec![srv.base.clone()], 4)).unwrap();
    assert!(cache.is_installed(&fx.manifest));
    cache.verify_installed(&fx.manifest).unwrap();
    let log = srv.script.lock().unwrap().log.clone();
    let reqs: Vec<_> = log.iter().filter(|(p, _)| *p == w).collect();
    assert!(reqs.len() >= 2, "the weights were requested again: {reqs:?}");
    let resumed = reqs.iter().filter_map(|(_, r)| r.as_ref()).any(|r| {
        r.strip_suffix('-')
            .and_then(|n| n.parse::<u64>().ok())
            .is_some_and(|n| n > 0 && n <= 250_000)
    });
    assert!(resumed, "a Range request from the bytes already on disk: {reqs:?}");
    cleanup(&root);
}

#[test]
fn a_corrupted_byte_installs_nothing() {
    let fx = fixture(30);
    let srv = Server::start(&fx, "");
    let w = path_of(&fx, "model.safetensors");
    srv.script.lock().unwrap().corrupt.push(w);
    let root = tmp("corrupt");
    let cache = ModelCache::new(&root);
    let e = run(&fx, &cache, &fast(vec![srv.base.clone()], 2)).unwrap_err();
    assert!(matches!(e, DownloadError::GaveUp(_)), "{e}");
    assert!(!cache.dir_for(&fx.manifest).exists(), "nothing was installed");
    assert!(!cache.is_installed(&fx.manifest));
    let part = cache.partial_dir_for(&fx.manifest);
    assert!(
        !part.join("model.safetensors").exists() && !part.join("model.safetensors.part").exists(),
        "the corrupt file was deleted"
    );
    cleanup(&root);
}

#[test]
fn a_size_overrun_is_refused_at_once_and_installs_nothing() {
    let fx = fixture(40);
    let srv = Server::start(&fx, "");
    let w = path_of(&fx, "model.safetensors");
    srv.script.lock().unwrap().overrun.insert(w, 50_000);
    let root = tmp("overrun");
    let cache = ModelCache::new(&root);
    let e = run(&fx, &cache, &fast(vec![srv.base.clone()], 2)).unwrap_err();
    assert!(matches!(e, DownloadError::GaveUp(ref m) if m.contains("more than")), "{e}");
    assert!(!cache.dir_for(&fx.manifest).exists());
    let part = cache.partial_dir_for(&fx.manifest);
    for n in ["model.safetensors", "model.safetensors.part"] {
        if let Ok(m) = std::fs::metadata(part.join(n)) {
            assert!(m.len() <= 600_000, "nothing past the pinned size was kept");
        }
    }
    assert!(!part.join("model.safetensors").exists(), "no finished weights from an overrun");
    cleanup(&root);
}

#[test]
fn a_mirror_serving_other_bytes_is_refused_and_the_next_one_used() {
    let fx = fixture(50);
    let bad = Server::start(&fx, "");
    bad.script.lock().unwrap().corrupt.push(path_of(&fx, "model.safetensors"));
    let good = Server::start(&fx, "");
    let root = tmp("mirror");
    let cache = ModelCache::new(&root);
    run(&fx, &cache, &fast(vec![bad.base.clone(), good.base.clone()], 2)).unwrap();
    cache.verify_installed(&fx.manifest).unwrap();
    assert!(
        bad.script.lock().unwrap().log.iter().any(|(p, _)| p.ends_with("model.safetensors")),
        "the bad mirror was tried first"
    );
    assert!(good
        .script
        .lock()
        .unwrap()
        .log
        .iter()
        .any(|(p, _)| p.ends_with("model.safetensors")));
    cleanup(&root);
}

#[test]
fn a_mirror_that_is_down_falls_through_and_http_mirrors_must_be_loopback() {
    let fx = fixture(60);
    let good = Server::start(&fx, "");
    let root = tmp("down");
    let cache = ModelCache::new(&root);
    // A closed port first (connection refused), then the good one.
    run(&fx, &cache, &fast(vec!["http://127.0.0.1:1".into(), good.base.clone()], 2)).unwrap();
    assert!(cache.is_installed(&fx.manifest));
    let e = run(&fixture(61), &cache, &fast(vec!["http://example.com".into()], 1)).unwrap_err();
    assert!(matches!(e, DownloadError::BadMirror(_)), "{e}");
    cleanup(&root);
}

#[test]
fn a_cancel_stops_the_download() {
    let fx = fixture(70);
    let root = tmp("cancel");
    let cache = ModelCache::new(&root);
    let cancel = AtomicBool::new(true);
    let e = download(
        &fx.manifest,
        &cache,
        &fast(vec!["http://127.0.0.1:1".into()], 5),
        &mut |_| {},
        &cancel,
    )
    .unwrap_err();
    assert!(matches!(e, DownloadError::Cancelled), "{e}");
    cleanup(&root);
}

// ---- --from, offline ----------------------------------------------------------------------------

fn tar_of(fx: &Fixture, dir_prefix: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for (n, b) in &fx.files {
        let mut h = [0u8; 512];
        let name = format!("{dir_prefix}{n}");
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[100..107].copy_from_slice(b"0000644");
        h[124..135].copy_from_slice(format!("{:011o}", b.len()).as_bytes());
        h[156] = b'0';
        out.extend_from_slice(&h);
        out.extend_from_slice(b);
        out.extend(std::iter::repeat_n(0u8, (512 - b.len() % 512) % 512));
    }
    out.extend(std::iter::repeat_n(0u8, 1024));
    out
}

#[test]
fn from_a_directory_or_a_tar_archive_works_offline_and_verifies() {
    let fx = fixture(80);
    // No server is started and none is contacted (`tests/offline.rs` counts connections).
    let src = tmp("src");
    std::fs::create_dir_all(&src).unwrap();
    for (n, b) in &fx.files {
        std::fs::write(src.join(n), b).unwrap();
    }
    let root = tmp("from-dir");
    let cache = ModelCache::new(&root);
    let mut last = (0, 0);
    cache.install_from(&fx.manifest, &src, &mut |d, t| last = (d, t)).unwrap();
    assert_eq!(last.0, last.1);
    cache.verify_installed(&fx.manifest).unwrap();

    let root2 = tmp("from-tar");
    let cache2 = ModelCache::new(&root2);
    let tar = src.join("model.tar");
    std::fs::write(&tar, tar_of(&fx, "granite/")).unwrap();
    cache2.install_from(&fx.manifest, &tar, &mut |_, _| {}).unwrap();
    cache2.verify_installed(&fx.manifest).unwrap();

    // A corrupted file, a missing file and a size overrun in the source install nothing.
    std::fs::remove_file(src.join("model.tar")).unwrap();
    let root3 = tmp("from-bad");
    let cache3 = ModelCache::new(&root3);
    let mut bad = fx.files[1].1.clone();
    bad[10] ^= 1;
    std::fs::write(src.join("model.safetensors"), &bad).unwrap();
    assert!(matches!(
        cache3.install_from(&fx.manifest, &src, &mut |_, _| {}),
        Err(CacheError::Hash { file: "model.safetensors" })
    ));
    bad = fx.files[1].1.clone();
    bad.extend_from_slice(&[0u8; 10]);
    std::fs::write(src.join("model.safetensors"), &bad).unwrap();
    assert!(matches!(
        cache3.install_from(&fx.manifest, &src, &mut |_, _| {}),
        Err(CacheError::Size { .. })
    ));
    std::fs::remove_file(src.join("model.safetensors")).unwrap();
    assert!(matches!(
        cache3.install_from(&fx.manifest, &src, &mut |_, _| {}),
        Err(CacheError::Missing("model.safetensors"))
    ));
    assert!(!cache3.dir_for(&fx.manifest).exists() && !cache3.partial_dir_for(&fx.manifest).exists());
    for p in [&root, &root2, &root3] {
        cleanup(p);
    }
    let _ = std::fs::remove_dir_all(src);
}

#[test]
fn gc_keeps_what_is_named_and_removes_the_rest_with_partial_downloads() {
    let a = fixture(90);
    let b = fixture(95);
    let root = tmp("gc");
    let cache = ModelCache::new(&root);
    for fx in [&a, &b] {
        let src = tmp("gcsrc");
        std::fs::create_dir_all(&src).unwrap();
        for (n, d) in &fx.files {
            std::fs::write(src.join(n), d).unwrap();
        }
        cache.install_from(&fx.manifest, &src, &mut |_, _| {}).unwrap();
        let _ = std::fs::remove_dir_all(src);
    }
    std::fs::create_dir_all(cache.partial_dir_for(&fixture(99).manifest)).unwrap();
    std::fs::write(cache.partial_dir_for(&fixture(99).manifest).join("x.part"), b"half").unwrap();
    let rep = cache.gc(&[cache_id(&a.manifest).to_string()]);
    assert!(cache.is_installed(&a.manifest));
    assert!(!cache.dir_for(&b.manifest).exists());
    assert!(rep.removed.contains(&cache_id(&b.manifest).to_string()));
    assert!(rep.removed.iter().any(|r| r.starts_with(".partial/")));
    assert!(rep.bytes > 600_000);
    cache.set_active("fixture-model").unwrap();
    assert_eq!(cache.active().as_deref(), Some("fixture-model"));
    cleanup(&root);
}
