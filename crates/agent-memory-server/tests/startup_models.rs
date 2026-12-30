//! Start-up log warnings when the embedding or verifier model is missing.
#![forbid(unsafe_code)]
#![cfg(feature = "embed")]

use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const CHILD_ARGS_ENV: &str = "AM_STARTUP_MODELS_CHILD_ARGS";
const STATUS_CHILD_ROOT_ENV: &str = "AM_STARTUP_MODELS_STATUS_ROOT";

fn temp_root(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("am-startup-models-{tag}-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for d in ["config", "state", "run"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    std::fs::set_permissions(root.join("run"), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    root
}

/// Spawns this already-compiled `embed`-enabled test binary into `daemon_child_entry`, which
/// invokes `agent_memory_server::daemon::run` directly without a nested `cargo build` or touching
/// `<target>/<profile>/agent-memoryd`.
fn daemon_cmd(root: &Path, args: &[&str]) -> Command {
    let exe = std::env::current_exe().expect("current test executable");
    let mut c = Command::new(exe);
    c.args(["--exact", "daemon_child_entry", "--ignored", "--nocapture"])
        .env_clear()
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_RUNTIME_DIR", root.join("run"))
        .env("AGENT_MEMORY_DATA_ROOT", root.join("data"))
        .env(CHILD_ARGS_ENV, args.join("\n"));
    c
}

struct DaemonGuard {
    root: PathBuf,
    child: Option<Child>,
}

impl DaemonGuard {
    fn new(root: PathBuf) -> Self {
        Self { root, child: None }
    }

    fn stop_gracefully(&mut self, timeout: Duration) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let _ = Command::new("kill").args(["-TERM", &child.id().to_string()]).status();
        let deadline = Instant::now() + timeout;
        loop {
            if child.try_wait().unwrap().is_some() {
                return;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("daemon did not stop on SIGTERM");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for DaemonGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            if child.try_wait().ok().flatten().is_none() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
#[ignore = "helper entry point spawned by startup_log_warns_when_embedder_and_verifier_are_missing"]
fn daemon_child_entry() {
    let Some(raw) = std::env::var_os(CHILD_ARGS_ENV) else {
        return;
    };
    let args: Vec<OsString> = raw
        .to_string_lossy()
        .split('\n')
        .filter(|s| !s.is_empty())
        .map(OsString::from)
        .collect();
    std::process::exit(agent_memory_server::daemon::run(args));
}

#[test]
fn startup_log_warns_when_embedder_and_verifier_are_missing() {
    let mut guard = DaemonGuard::new(temp_root("manual"));

    let init = daemon_cmd(&guard.root, &["init", "--listen", "127.0.0.1:0"])
        .output()
        .expect("run init");
    assert!(init.status.success(), "init failed: {}", String::from_utf8_lossy(&init.stderr));

    let mut child = daemon_cmd(&guard.root, &["serve", "--download", "manual"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn serve");

    let stderr = child.stderr.take().unwrap();
    guard.child = Some(child);

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if tx.send(Ok(line)).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                    break;
                }
            }
        }
    });

    let mut log = String::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "timed out waiting for serving banner:\n{log}");
        match rx.recv_timeout(remaining) {
            Ok(Ok(line)) => {
                log.push_str(&line);
                if line.starts_with("agent-memoryd serving:") {
                    break;
                }
            }
            Ok(Err(e)) => panic!("read stderr failed: {e}\n{log}"),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                panic!("timed out waiting for serving banner:\n{log}");
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("daemon exited before serving:\n{log}");
            }
        }
    }

    guard.stop_gracefully(Duration::from_secs(8));

    assert!(
        log.contains("no embedding model is installed")
            && log.contains("words only")
            && log.contains(agent_memory_embed::GRANITE_R2.model)
            && log.contains("--model-dir"),
        "expected missing embedding model warning in start-up log:\n{log}"
    );
    assert!(
        log.contains("no verifier is installed")
            && log.contains("does not check its answers")
            && log.contains(agent_memory_embed::VERIFIER_V5_MULTILINGUAL.model),
        "expected missing verifier warning in start-up log:\n{log}"
    );
}

fn call_inproc<M: prost::Message, R: prost::Message + Default>(
    r: &agent_memory_server::Running,
    method: &str,
    req: &M,
) -> (R, Option<String>) {
    use agent_memory_core::Caller;
    use agent_memory_server::{ConnInfo, Credential, Payload};
    let bytes = req.encode_to_vec();
    let reply = r.gateway.call(
        &ConnInfo::in_process(),
        &Credential::Trusted(Caller::admin("adm_test")),
        method,
        Payload::Binary(&bytes),
    );
    (R::decode(reply.response.as_slice()).expect("decode response"), reply.rendered)
}

fn init_inproc_cfg(root: &Path, config_toml: &str) -> agent_memory_server::ServeConfig {
    use agent_memory_core::ports::SystemClock;
    use agent_memory_server::{init, BackendChoice, Layout, ServeConfig, Settings};
    let layout = Layout::new(root.join("data"));
    init::run(init::InitOptions {
        layout: layout.clone(),
        settings: Settings {
            tls_listen: "127.0.0.1:0".into(),
            socket: Some(root.join("run/s.sock").to_string_lossy().into_owned()),
        },
        owner_admin_key: false,
        service_admin: None,
        config_dir: Some(root.join("config")),
    })
    .expect("init");
    let cfg_path = root.join("config/config.toml");
    std::fs::write(&cfg_path, config_toml).unwrap();
    let file = agent_memory_server::config_file::FileConfig::load(&cfg_path, true).expect("parse config.toml");
    let mut cfg = ServeConfig::new(layout);
    cfg.backend = BackendChoice::Memory;
    cfg.clock = std::sync::Arc::new(SystemClock);
    cfg.unix_socket = Some(None);
    cfg.tls_listen = Some(None);
    cfg.file = file;
    cfg
}

#[test]
fn starts_without_optional_curator_logs_reports_status_and_recalls() {
    // 1. Subprocess start-up log with `[curator] mode = "local"` and no curator installed.
    let mut guard = DaemonGuard::new(temp_root("missing-curator-log"));
    let init = daemon_cmd(&guard.root, &["init", "--listen", "127.0.0.1:0"])
        .output()
        .expect("run init");
    assert!(init.status.success(), "init failed: {}", String::from_utf8_lossy(&init.stderr));

    let cfg_path = guard.root.join("config/curator-local.toml");
    std::fs::write(&cfg_path, "[curator]\nmode = \"local\"\n").unwrap();

    let mut child = daemon_cmd(
        &guard.root,
        &["serve", "--download", "manual", "--config", cfg_path.to_str().unwrap()],
    )
    .stdout(Stdio::null())
    .stderr(Stdio::piped())
    .spawn()
    .expect("spawn serve");

    let stderr = child.stderr.take().unwrap();
    guard.child = Some(child);

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if tx.send(Ok(line)).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                    break;
                }
            }
        }
    });

    let mut log = String::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "timed out waiting for serving banner:\n{log}");
        match rx.recv_timeout(remaining) {
            Ok(Ok(line)) => {
                log.push_str(&line);
                if line.starts_with("agent-memoryd serving:") {
                    break;
                }
            }
            Ok(Err(e)) => panic!("read stderr failed: {e}\n{log}"),
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("timed out waiting for serving banner:\n{log}"),
            Err(mpsc::RecvTimeoutError::Disconnected) => panic!("daemon exited before serving:\n{log}"),
        }
    }
    guard.stop_gracefully(Duration::from_secs(8));

    assert!(
        log.contains("no curator model is installed")
            && log.contains("not distilled")
            && log.contains(agent_memory_embed::CURATOR_0_5B_V3_Q8.model),
        "expected missing curator warning in start-up log:\n{log}"
    );

    // 2. Clean-env subprocess in-process server check: starts cleanly without host model env
    // vars (e.g. AGENT_MEMORY_CURATOR_DIR), reports missing curator in `status`, and Recall works.
    let root = temp_root("missing-curator-status");
    let exe = std::env::current_exe().expect("current test executable");
    let out = Command::new(exe)
        .args(["--exact", "missing_curator_status_child_entry", "--ignored", "--nocapture"])
        .env_clear()
        .env("HOME", &root)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_RUNTIME_DIR", root.join("run"))
        .env("AGENT_MEMORY_DATA_ROOT", root.join("data"))
        .env(STATUS_CHILD_ROOT_ENV, &root)
        .output()
        .expect("spawn status child");
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        out.status.success(),
        "missing_curator_status_child_entry failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
}

#[test]
#[ignore = "helper entry point spawned by starts_without_optional_curator_logs_reports_status_and_recalls"]
fn missing_curator_status_child_entry() {
    use agent_memory_proto::v1::{
        AgentCreateInput, AgentCreateRequest, AgentCreateResponse, RecallInput, RecallRequest, RecallResponse, RememberInput,
        RememberRequest, RememberResponse, Render, RequestMeta, StatusInput, StatusRequest, StatusResponse,
    };

    let Some(root) = std::env::var_os(STATUS_CHILD_ROOT_ENV).map(PathBuf::from) else {
        return;
    };
    let cfg = init_inproc_cfg(&root, "[curator]\nmode = \"local\"\n");
    let running = agent_memory_server::start(cfg).expect("server should start without optional curator");

    let (status, status_text): (StatusResponse, _) = call_inproc(
        &running,
        "Status",
        &StatusRequest {
            meta: Some(RequestMeta {
                render: Some(Render::Text as i32),
                ..Default::default()
            }),
            input: Some(StatusInput {}),
        },
    );
    assert!(status.error.is_none(), "status error: {:?}", status.error);
    let st = status.data.expect("status data");
    assert!(
        st.degraded.iter().any(|d| d == "curator_unavailable"),
        "expected curator_unavailable in degraded: {:?}",
        st.degraded
    );
    let curator_state = st
        .metrics
        .as_ref()
        .and_then(|m| m.curator.as_ref())
        .map(|c| c.curator_state.as_str());
    assert_eq!(curator_state, Some("missing"));
    let status_text = status_text.unwrap_or_default();
    assert!(
        status_text.contains("no curator model is installed") && status_text.contains(agent_memory_embed::CURATOR_0_5B_V3_Q8.model),
        "expected missing curator explanation in status text:\n{status_text}"
    );

    let (created, _): (AgentCreateResponse, _) = call_inproc(
        &running,
        "AgentCreate",
        &AgentCreateRequest {
            meta: None,
            input: Some(AgentCreateInput {
                display_name: "curator-optional".into(),
                ..Default::default()
            }),
        },
    );
    assert!(created.error.is_none(), "agent create: {:?}", created.error);
    let agent_id = created.data.unwrap().agent.unwrap().agent_id;

    let (rem, _): (RememberResponse, _) = call_inproc(
        &running,
        "Remember",
        &RememberRequest {
            meta: Some(RequestMeta {
                agent: agent_id.clone(),
                ..Default::default()
            }),
            input: Some(RememberInput {
                text: "The deployment server is located in Oslo.".into(),
                ..Default::default()
            }),
        },
    );
    assert!(rem.error.is_none(), "remember: {:?}", rem.error);

    let (rec, _): (RecallResponse, _) = call_inproc(
        &running,
        "Recall",
        &RecallRequest {
            meta: Some(RequestMeta {
                agent: agent_id,
                ..Default::default()
            }),
            input: Some(RecallInput {
                query: Some("Where is the deployment server located?".into()),
                ..Default::default()
            }),
        },
    );
    assert!(rec.error.is_none(), "recall: {:?}", rec.error);
    let items = rec.data.expect("recall data").memories;
    assert!(
        items.iter().any(|m| m.text.contains("Oslo")),
        "expected remembered fact in recall results: {items:?}"
    );

    running.shutdown();
}

#[test]
fn wrong_path_or_damaged_model_file_fails_startup_with_clear_error() {
    // 1. Explicit nonexistent curator path.
    let root = temp_root("bad-curator-path");
    let missing_dir = root.join("does-not-exist");
    let cfg = init_inproc_cfg(
        &root,
        &format!("[curator]\nmode = \"local\"\nmodel_dir = \"{}\"\n", missing_dir.display()),
    );
    let err = agent_memory_server::start(cfg).err().expect("nonexistent path must fail");
    assert!(
        err.contains("loading local curator from") && err.contains("no GGUF model file found"),
        "unexpected error for nonexistent curator path: {err}"
    );
    let _ = std::fs::remove_dir_all(&root);

    // 2. Wrongly named curator model file.
    let root = temp_root("wrong-name-curator");
    let bad_name_dir = root.join("curator-wrong-name");
    std::fs::create_dir_all(&bad_name_dir).unwrap();
    std::fs::write(bad_name_dir.join("wrong-name.gguf"), b"GGUF").unwrap();
    std::fs::write(bad_name_dir.join("tokenizer.json"), b"{}").unwrap();
    let cfg = init_inproc_cfg(
        &root,
        &format!("[curator]\nmode = \"local\"\nmodel_dir = \"{}\"\n", bad_name_dir.display()),
    );
    let err = agent_memory_server::start(cfg).err().expect("wrongly named model file must fail");
    assert!(
        err.contains("loading local curator from") && err.contains("expected model.gguf"),
        "unexpected error for wrongly named curator file: {err}"
    );
    let _ = std::fs::remove_dir_all(&root);

    // 3. Damaged curator model.gguf file (even with lazy loading / default unload_after > 0).
    let root = temp_root("damaged-curator-gguf");
    let damaged_dir = root.join("curator-damaged");
    std::fs::create_dir_all(&damaged_dir).unwrap();
    std::fs::write(damaged_dir.join("model.gguf"), b"not a valid gguf file").unwrap();
    std::fs::write(damaged_dir.join("tokenizer.json"), b"{}").unwrap();
    let cfg = init_inproc_cfg(
        &root,
        &format!("[curator]\nmode = \"local\"\nmodel_dir = \"{}\"\n", damaged_dir.display()),
    );
    let err = agent_memory_server::start(cfg).err().expect("damaged model.gguf must fail");
    assert!(
        err.contains("loading local curator from") && err.contains("gguf"),
        "unexpected error for damaged curator file: {err}"
    );
    let _ = std::fs::remove_dir_all(&root);

    // 4. Damaged verifier model.safetensors file.
    let root = temp_root("damaged-verifier-st");
    let bad_ver = root.join("verifier-damaged");
    std::fs::create_dir_all(&bad_ver).unwrap();
    std::fs::write(
        bad_ver.join("config.json"),
        r#"{
            "model_type": "bert",
            "hidden_act": "gelu",
            "vocab_size": 32,
            "hidden_size": 16,
            "num_hidden_layers": 1,
            "num_attention_heads": 2,
            "intermediate_size": 32,
            "max_position_embeddings": 64,
            "type_vocab_size": 2,
            "layer_norm_eps": 1e-12,
            "id2label": {"0": "absent", "1": "supports", "2": "contradicts", "3": "context_only", "4": "supersedes"}
        }"#,
    )
    .unwrap();
    std::fs::write(bad_ver.join("model.safetensors"), b"corrupt safetensors").unwrap();
    std::fs::write(bad_ver.join("tokenizer.json"), b"{}").unwrap();
    let cfg = init_inproc_cfg(
        &root,
        &format!(
            "[curator]\nmode = \"off\"\n[recall]\nverify_on_read = false\nverifier_model_dir = \"{}\"\n",
            bad_ver.display()
        ),
    );
    let err = agent_memory_server::start(cfg).err().expect("damaged verifier must fail");
    assert!(
        err.contains("loading semantic verifier from") && err.contains("model.safetensors"),
        "unexpected error for damaged verifier file: {err}"
    );
    let _ = std::fs::remove_dir_all(&root);

    // 5. Damaged verifier tokenizer.json under lazy loading (verify_on_read = false).
    let root = temp_root("damaged-verifier-tok");
    let bad_tok_ver = root.join("verifier-bad-tok");
    std::fs::create_dir_all(&bad_tok_ver).unwrap();
    std::fs::write(
        bad_tok_ver.join("config.json"),
        r#"{
            "model_type": "bert",
            "hidden_act": "gelu",
            "vocab_size": 32,
            "hidden_size": 16,
            "num_hidden_layers": 1,
            "num_attention_heads": 2,
            "intermediate_size": 32,
            "max_position_embeddings": 64,
            "type_vocab_size": 2,
            "layer_norm_eps": 1e-12,
            "id2label": {"0": "absent", "1": "supports", "2": "contradicts", "3": "context_only", "4": "supersedes"}
        }"#,
    )
    .unwrap();
    let mut minimal_st = Vec::with_capacity(10);
    minimal_st.extend_from_slice(&2u64.to_le_bytes());
    minimal_st.extend_from_slice(b"{}");
    std::fs::write(bad_tok_ver.join("model.safetensors"), &minimal_st).unwrap();
    std::fs::write(bad_tok_ver.join("tokenizer.json"), b"{not valid json").unwrap();
    let cfg = init_inproc_cfg(
        &root,
        &format!(
            "[curator]\nmode = \"off\"\n[recall]\nverify_on_read = false\nverifier_model_dir = \"{}\"\n",
            bad_tok_ver.display()
        ),
    );
    let err = agent_memory_server::start(cfg)
        .err()
        .expect("damaged verifier tokenizer.json must fail");
    assert!(
        err.contains("loading semantic verifier from") && err.contains("tokenizer.json"),
        "unexpected error for damaged verifier tokenizer.json: {err}"
    );
    let _ = std::fs::remove_dir_all(&root);
}
