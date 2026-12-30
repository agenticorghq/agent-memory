//! The end-to-end benches against the real binaries (P1a A13): `recall-e2e` (A1a-9, the light CLI
//! in its own network namespace or container, fresh process per call, `tls://` to an
//! `agent-memoryd` on the same host), `remember-e2e` (A1a-4, `remember` over the Unix socket and
//! loopback TLS) and `recall-fusion` (the engine's fusion time, which sets
//! `recall.fusion_reserve_ms`). This module is what they share: a machine (data root, daemon, CLI
//! environment), a populated store, statistics.

pub mod cli;
pub mod fusion;
pub mod netns;
pub mod recall;
pub mod remember;
pub mod worker;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use agent_memory_core::ports::{SeqIds, SystemClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::latency_store::{populate, vocabulary, Rng};

/// The agent every e2e bench uses.
pub const AGENT: &str = "agt_e2e";

pub fn pct(v: &[f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    s[((s.len() as f64 * p) as usize).min(s.len() - 1)]
}

pub fn load_avg() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .unwrap_or_default()
        .split_whitespace()
        .take(3)
        .collect::<Vec<_>>()
        .join(" ")
}

/// A machine the binaries run on: one data root, an isolated home and configuration.
pub struct Machine {
    pub root: PathBuf,
    pub daemon: PathBuf,
    pub cli: PathBuf,
    pub port: u16,
    pub pin: String,
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(17720)
}

impl Machine {
    pub fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    pub fn socket(&self) -> PathBuf {
        self.root.join("run/agent-memory/agent-memoryd.sock")
    }

    pub fn command(&self, bin: &Path) -> Command {
        let mut c = Command::new(bin);
        c.current_dir(&self.root)
            .env_clear()
            .env("HOME", &self.root)
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_STATE_HOME", self.root.join("state"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .env("AGENT_MEMORY_DATA_ROOT", self.data());
        c
    }

    /// Creates (or reuses) the machine at `root` and runs `agent-memoryd init` once.
    pub fn open(root: &Path, daemon: &Path, cli: &Path) -> Result<Machine, String> {
        use std::os::unix::fs::PermissionsExt;
        for d in ["config", "state", "run"] {
            std::fs::create_dir_all(root.join(d)).map_err(|e| e.to_string())?;
        }
        std::fs::set_permissions(root.join("run"), std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
        let mut m = Machine {
            root: root.to_path_buf(),
            daemon: daemon.to_path_buf(),
            cli: cli.to_path_buf(),
            port: free_port(),
            pin: String::new(),
        };
        let pinfile = root.join("pin.txt");
        if !pinfile.exists() {
            let out = m
                .command(daemon)
                .args(["init", "--listen", "0.0.0.0:7720"])
                .output()
                .map_err(|e| e.to_string())?;
            if !out.status.success() {
                return Err(format!("init: {}", String::from_utf8_lossy(&out.stderr)));
            }
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let pins: Vec<&str> = text.lines().filter_map(|l| l.strip_prefix("pin     ")).collect();
            std::fs::write(&pinfile, pins.join(",")).map_err(|e| e.to_string())?;
        }
        m.pin = std::fs::read_to_string(&pinfile).map_err(|e| e.to_string())?.trim().to_string();
        Ok(m)
    }

    /// Starts `serve` (TLS on `0.0.0.0:<port>`, the Unix socket, the model) and waits until it
    /// answers on the socket.
    pub fn serve(&self, model_dir: Option<&Path>) -> Result<Child, String> {
        let mut c = self.command(&self.daemon);
        c.args(["serve", "--listen", &format!("0.0.0.0:{}", self.port), "--download", "manual"]);
        if let Some(m) = model_dir {
            c.arg("--model-dir").arg(m);
        }
        let child = c.stderr(Stdio::null()).stdout(Stdio::null()).spawn().map_err(|e| e.to_string())?;
        let t = Instant::now();
        loop {
            if std::os::unix::net::UnixStream::connect(self.socket()).is_ok() {
                return Ok(child);
            }
            if t.elapsed() > Duration::from_secs(60) {
                return Err("the server did not come up".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The CLI as an admin (the owner's key in this machine's configuration).
    pub fn admin(&self, args: &[&str]) -> Result<String, String> {
        let out = self.command(&self.cli).args(args).output().map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(format!(
                "{args:?}: {}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ))
        }
    }

    /// A host token for the bench agent (24 hours, the most there is).
    pub fn token(&self, label: &str) -> Result<String, String> {
        let out = self.admin(&["token", "issue", AGENT, "--ttl-s", "86400", "--label", label])?;
        out.lines()
            .find(|l| l.starts_with("amt_"))
            .map(str::to_string)
            .ok_or_else(|| format!("no token in {out:?}"))
    }
}

/// Builds the data root of `n` memories once (init, the agent, the populated store); a root that
/// has its marker is reused.
pub fn prepare(root: &Path, daemon: &Path, cli: &Path, n: usize) -> Result<Machine, String> {
    let m = Machine::open(root, daemon, cli)?;
    let marker = root.join(format!("populated-{n}"));
    if marker.exists() {
        return Ok(m);
    }
    let embedder = agent_memory_testkit::load_embedder()?.ok_or("the model is required (AGENT_MEMORY_MODEL_DIR)")?;
    let mut cfg = agent_memory_store_sqlite::SqliteConfig::new(m.data());
    cfg.durability = agent_memory_store_sqlite::Durability::Normal;
    let backend = agent_memory_store_sqlite::SqliteBackend::open(cfg).map_err(|e| e.to_string())?;
    let engine = Engine::open(
        EngineConfig::default(),
        std::sync::Arc::new(backend),
        std::sync::Arc::new(SystemClock),
        std::sync::Arc::new(SeqIds::new(11)),
    )
    .with_embedder(embedder.clone());
    let made = engine.handle_json(
        &Caller::admin("adm_bench"),
        "AgentCreate",
        &format!("{{\"meta\":{{}},\"input\":{{\"agent_id\":\"{AGENT}\",\"display_name\":\"e2e\"}}}}"),
    );
    if !made.ok() {
        return Err(format!("agent create: {:?}", made.raw().error));
    }
    let vocab = vocabulary();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    populate(&engine, AGENT, n, embedder.as_ref(), &vocab, &mut rng, &mut |l| eprintln!("  {l}"))?;
    drop(engine);
    std::fs::write(&marker, "ok").map_err(|e| e.to_string())?;
    Ok(m)
}

/// A running server that is stopped when it goes out of scope, however the bench ends.
pub struct Server(pub Child);

impl Drop for Server {
    fn drop(&mut self) {
        stop(&mut self.0);
    }
}

/// Stops a server the polite way (SIGTERM, then waits).
pub fn stop(child: &mut Child) {
    let _ = Command::new("kill").args(["-TERM", &child.id().to_string()]).status();
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(10) {
        if child.try_wait().ok().flatten().is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
}
