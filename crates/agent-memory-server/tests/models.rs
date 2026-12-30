//! SC-9, the server half (plan A5): the model manager over a local HTTP fixture server that serves
//! the real model files from `AGENT_MEMORY_MODEL_DIR` (never the real model host). Download on
//! demand with progress in `model list` and `hello`, degraded recall until ready, `model install
//! --from`, `use`, `gc`, and the unload after idle with its reload.
#![forbid(unsafe_code)]
#![cfg(feature = "embed")]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::dispatch::Caller;
use agent_memory_core::ports::SystemClock;
use agent_memory_embed::{model_or_skip, GRANITE_R2};
use agent_memory_proto::v1::*;
use agent_memory_server::gateway::{ConnInfo, Credential, Payload};
use agent_memory_server::init::{self, InitOptions};
use agent_memory_server::model::{DownloadMode, ModelsConfig};
use agent_memory_server::{BackendChoice, Layout, Running, ServeConfig, Settings};
use prost::Message;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn model_dir() -> Option<PathBuf> {
    model_or_skip(
        &root(),
        Some(&PathBuf::from("spikes/embed-candle/models/granite")),
        "the model manager tests",
    )
}

// ---- a fixture server that serves the model files, slowly ---------------------------------------

struct Fixture {
    base: String,
    connections: Arc<AtomicU64>,
}

fn fixture(dir: &Path, pause: Duration) -> Fixture {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let connections = Arc::new(AtomicU64::new(0));
    let (dir, c2) = (dir.to_path_buf(), connections.clone());
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            c2.fetch_add(1, Ordering::SeqCst);
            let dir = dir.clone();
            std::thread::spawn(move || {
                let _ = serve(s, &dir, pause);
            });
        }
    });
    Fixture { base, connections }
}

fn serve(mut s: TcpStream, dir: &Path, pause: Duration) -> std::io::Result<()> {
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
    let name = path.rsplit('/').next().unwrap_or("");
    let Ok(body) = std::fs::read(dir.join(name)) else {
        return s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    };
    s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes())?;
    for part in body.chunks(256 << 10) {
        s.write_all(part)?;
        if !pause.is_zero() {
            std::thread::sleep(pause);
        }
    }
    Ok(())
}

// ---- a server and calls to it -------------------------------------------------------------------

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

fn start(_tag: &str, models: ModelsConfig) -> (Running, PathBuf) {
    static N: AtomicU64 = AtomicU64::new(0);
    let root = temp_base().join(format!("m{:x}-{:x}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let layout = Layout::new(root.join("data"));
    init::run(InitOptions {
        layout: layout.clone(),
        settings: Settings {
            tls_listen: "127.0.0.1:0".into(),
            socket: Some(root.join("run").join("s.sock").to_string_lossy().into_owned()),
        },
        owner_admin_key: false,
        service_admin: None,
        config_dir: Some(root.join("cfg")),
    })
    .expect("init");
    let mut cfg = ServeConfig::new(layout);
    cfg.backend = BackendChoice::Memory;
    cfg.clock = Arc::new(SystemClock);
    cfg.unix_socket = Some(Some(root.join("run").join("s.sock")));
    cfg.tls_listen = Some(None);
    cfg.models = Some(models);
    (agent_memory_server::start(cfg).expect("start"), root)
}

fn conn() -> ConnInfo {
    ConnInfo::in_process()
}

fn call<M: Message, R: Message + Default>(r: &Running, method: &str, req: &M) -> (R, Option<Error>) {
    let bytes = req.encode_to_vec();
    let reply = r.gateway.call(
        &conn(),
        &Credential::Trusted(Caller::admin("adm_test")),
        method,
        Payload::Binary(&bytes),
    );
    let mut v: R = R::decode(reply.response.as_slice()).unwrap();
    let err = {
        // Every response has `error` as field 2.
        #[derive(Clone, PartialEq, Message)]
        struct E {
            #[prost(message, optional, tag = "2")]
            error: Option<Error>,
        }
        E::decode(reply.response.as_slice()).unwrap().error
    };
    let _ = &mut v;
    (v, err)
}

fn list(r: &Running) -> ModelInfo {
    let (resp, e): (ModelListResponse, _) = call(
        r,
        "ModelList",
        &ModelListRequest {
            meta: None,
            input: Some(ModelListInput {}),
        },
    );
    assert!(e.is_none(), "{e:?}");
    resp.data.unwrap().models.into_iter().next().unwrap()
}

fn wait_state(r: &Running, want: &str, secs: u64) -> ModelInfo {
    let t = Instant::now();
    loop {
        let i = list(r);
        if i.state.starts_with(want) {
            return i;
        }
        assert!(
            t.elapsed() < Duration::from_secs(secs),
            "waited for {want:?}, the model is {:?}",
            i.state
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn models(mirror: Option<&str>, mode: DownloadMode) -> ModelsConfig {
    ModelsConfig {
        download: mode,
        mirrors: mirror.map(|m| vec![m.to_string()]).unwrap_or_default(),
        backoff: (Duration::from_millis(20), Duration::from_millis(100)),
        unload_after: Duration::from_secs(900),
        tick: Duration::from_millis(50),
    }
}

fn hello_vector(r: &Running) -> String {
    agent_memory_server::ops::hello_output(&r.gateway, None)
        .capabilities
        .unwrap()
        .vector
}

fn create_agent(r: &Running) -> String {
    let (resp, e): (AgentCreateResponse, _) = call(
        r,
        "AgentCreate",
        &AgentCreateRequest {
            meta: None,
            input: Some(AgentCreateInput {
                display_name: "models".into(),
                ..Default::default()
            }),
        },
    );
    assert!(e.is_none(), "{e:?}");
    resp.data.unwrap().agent.unwrap().agent_id
}

fn recall_degraded(r: &Running, agent: &str) -> Vec<String> {
    let (resp, e): (RecallResponse, _) = call(
        r,
        "Recall",
        &RecallRequest {
            meta: Some(RequestMeta {
                agent: agent.into(),
                ..Default::default()
            }),
            input: Some(RecallInput {
                query: Some("what did the team decide about the database".into()),
                ..Default::default()
            }),
        },
    );
    assert!(e.is_none(), "{e:?}");
    resp.meta.unwrap().degraded
}

fn cleanup(r: Running, root: PathBuf) {
    r.shutdown();
    for e in std::fs::read_dir(root.join("data/models")).into_iter().flatten().flatten() {
        agent_memory_embed::cache::remove_dir_readonly(&e.path());
    }
    let _ = std::fs::remove_dir_all(root);
}

// ---- the tests ----------------------------------------------------------------------------------

#[test]
fn download_on_demand_with_progress_and_degraded_recall_until_ready() {
    let Some(dir) = model_dir() else { return };
    let fx = fixture(&dir, Duration::from_millis(2));
    let (r, root) = start("auto", models(Some(&fx.base), DownloadMode::Auto));
    let agent = create_agent(&r);

    // Downloading: `model list` and `hello` say so with byte counts, and recall degrades.
    let info = wait_state(&r, "downloading", 20);
    assert_eq!(info.bytes_total, GRANITE_R2.files.iter().map(|f| f.size).sum::<u64>());
    assert!(info.state.contains("MB"), "{}", info.state);
    assert!(hello_vector(&r).starts_with("downloading"), "{}", hello_vector(&r));
    let degraded = recall_degraded(&r, &agent);
    assert!(degraded.iter().any(|d| d == "vector_downloading"), "{degraded:?}");
    let first = list(&r).bytes_done;
    std::thread::sleep(Duration::from_millis(100));
    assert!(list(&r).bytes_done >= first, "progress does not go back");

    // Ready: installed in the content-addressed cache, loaded, recall no longer degraded.
    let info = wait_state(&r, "ready", 120);
    assert_eq!(info.bytes_done, info.bytes_total);
    assert_eq!(info.weights_hash, GRANITE_R2.file("model.safetensors").unwrap().blake3);
    assert!(info.licence.contains("Apache-2.0"));
    assert!(root
        .join("data/models")
        .join(&info.weights_hash)
        .join("model.safetensors")
        .is_file());
    assert_eq!(hello_vector(&r), "ready");
    // (An empty store has no active embedding space yet, so `vector_unavailable` may remain.)
    let after = recall_degraded(&r, &agent);
    assert!(
        after.iter().all(|d| d != "vector_downloading" && d != "vector_loading"),
        "{after:?}"
    );
    let e = r.gateway.engine.embedder().expect("an embedder");
    assert_eq!(e.embed(agent_memory_core::ports::Purpose::Query, &["hello"]).unwrap()[0].len(), 384);
    assert!(fx.connections.load(Ordering::SeqCst) >= 3, "one request per file");
    cleanup(r, root);
}

#[test]
fn install_from_a_directory_works_offline_then_use_and_gc() {
    let Some(dir) = model_dir() else { return };
    // `download = "manual"`, a mirror that would be contacted if anything tried.
    let fx = fixture(&dir, Duration::ZERO);
    let (r, root) = start("manual", models(Some(&fx.base), DownloadMode::Manual));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(list(&r).state, "missing");
    assert_eq!(hello_vector(&r), "missing");
    assert_eq!(fx.connections.load(Ordering::SeqCst), 0, "manual mode makes no connection");

    let (out, e): (ModelInstallResponse, _) = call(
        &r,
        "ModelInstall",
        &ModelInstallRequest {
            meta: None,
            input: Some(ModelInstallInput {
                from: Some(dir.to_string_lossy().into_owned()),
                ..Default::default()
            }),
        },
    );
    assert!(e.is_none(), "{e:?}");
    assert!(out.data.unwrap().model.is_some());
    assert_eq!(wait_state(&r, "ready", 60).state, "ready");
    assert_eq!(fx.connections.load(Ordering::SeqCst), 0, "--from makes no connection");

    // `use` an unknown model: not_found; the installed one: ok. A corrupt `--from` installs nothing.
    let (_, e): (ModelUseResponse, _) = call(
        &r,
        "ModelUse",
        &ModelUseRequest {
            meta: None,
            input: Some(ModelUseInput { name: "nope".into() }),
        },
    );
    assert_eq!(e.map(|e| e.code), Some(ErrorCode::NotFound as i32));
    let (u, e): (ModelUseResponse, _) = call(
        &r,
        "ModelUse",
        &ModelUseRequest {
            meta: None,
            input: Some(ModelUseInput {
                name: GRANITE_R2.model.into(),
            }),
        },
    );
    assert!(e.is_none(), "{e:?}");
    assert_eq!(u.data.unwrap().agents_queued, 0);
    let bad = root.join("empty");
    std::fs::create_dir_all(&bad).unwrap();
    let (_, e): (ModelInstallResponse, _) = call(
        &r,
        "ModelInstall",
        &ModelInstallRequest {
            meta: None,
            input: Some(ModelInstallInput {
                from: Some(bad.to_string_lossy().into_owned()),
                ..Default::default()
            }),
        },
    );
    assert_eq!(
        e.map(|e| e.code),
        Some(ErrorCode::InvalidInput as i32),
        "a source without the files is refused"
    );

    // gc keeps the model in use; a stale partial download goes.
    let stale = root.join("data/models/.partial/deadbeef");
    std::fs::create_dir_all(&stale).unwrap();
    std::fs::write(stale.join("x.part"), b"half").unwrap();
    let (g, e): (ModelGcResponse, _) = call(
        &r,
        "ModelGc",
        &ModelGcRequest {
            meta: None,
            input: Some(ModelGcInput {}),
        },
    );
    assert!(e.is_none(), "{e:?}");
    assert_eq!(g.data.unwrap().removed, 1);
    assert!(!stale.exists());
    assert_eq!(list(&r).state, "ready");
    cleanup(r, root);
}

#[test]
fn the_model_unloads_after_idle_time_and_reloads_on_the_next_request() {
    let Some(dir) = model_dir() else { return };
    let mut cfg = models(None, DownloadMode::Manual);
    cfg.unload_after = Duration::from_millis(300);
    let fx = fixture(&dir, Duration::ZERO);
    let _ = fx;
    let (r, root) = start("unload", cfg);
    let (_, e): (ModelInstallResponse, _) = call(
        &r,
        "ModelInstall",
        &ModelInstallRequest {
            meta: None,
            input: Some(ModelInstallInput {
                from: Some(dir.to_string_lossy().into_owned()),
                ..Default::default()
            }),
        },
    );
    assert!(e.is_none(), "{e:?}");
    wait_state(&r, "ready", 60);
    let svc = r.gateway.models.clone().expect("a model service");
    let t = Instant::now();
    while svc.is_loaded() {
        assert!(t.elapsed() < Duration::from_secs(10), "the idle model was not unloaded");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(list(&r).state, "ready", "unloaded, and still ready for callers");
    let e = r.gateway.engine.embedder().unwrap();
    let t = Instant::now();
    let v = e.embed(agent_memory_core::ports::Purpose::Query, &["after the unload"]).unwrap();
    eprintln!("reload through the server took {:?}", t.elapsed());
    assert_eq!(v[0].len(), 384);
    assert!(svc.is_loaded() || svc.loads() >= 2);
    cleanup(r, root);
}

// ---- no connection in manual mode, checked in a network namespace --------------------------------

const NETNS_INNER: &str = "AM_MODELS_NETNS_INNER";

/// Inside an empty network namespace (no interface, not even loopback): a manual server never tries
/// to connect, an automatic one does (and fails), so the check can see the difference.
fn netns_inner() {
    use agent_memory_embed::download::CONNECTION_ATTEMPTS;
    let dead = "http://127.0.0.1:9";
    let (r, root) = start("netns-manual", models(Some(dead), DownloadMode::Manual));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(list(&r).state, "missing", "manual mode only waits for an install");
    assert_eq!(CONNECTION_ATTEMPTS.load(Ordering::SeqCst), 0, "manual mode attempted a connection");
    cleanup(r, root);
    // The control: automatic mode does try, and the failure shows in `status`.
    let (r, root) = start("netns-auto", models(Some(dead), DownloadMode::Auto));
    let t = Instant::now();
    while CONNECTION_ATTEMPTS.load(Ordering::SeqCst) == 0 {
        assert!(t.elapsed() < Duration::from_secs(10), "automatic mode never tried to connect");
        std::thread::sleep(Duration::from_millis(20));
    }
    cleanup(r, root);
}

#[test]
fn manual_download_makes_no_connection_in_an_empty_network_namespace() {
    if std::env::var_os(NETNS_INNER).is_some() {
        netns_inner();
        return;
    }
    let exe = std::env::current_exe().unwrap();
    let out = std::process::Command::new("unshare")
        .arg("-n")
        .arg(exe)
        .args([
            "--exact",
            "manual_download_makes_no_connection_in_an_empty_network_namespace",
            "--nocapture",
        ])
        .env(NETNS_INNER, "1")
        .output();
    match out {
        Ok(o) if o.status.success() => {}
        Ok(o) if String::from_utf8_lossy(&o.stderr).contains("unshare:") => {
            eprintln!(
                "SKIPPED: cannot create a network namespace here: {}",
                String::from_utf8_lossy(&o.stderr)
            );
        }
        Ok(o) => panic!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)),
        Err(e) => eprintln!("SKIPPED: no unshare: {e}"),
    }
}
