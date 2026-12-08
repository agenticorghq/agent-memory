//! The process environment, captured once, so the CLI is a library that tests run in process with
//! their own directories, variables and streams (server and CLI §10).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;

/// Variables, directories and the working directory a run sees.
#[derive(Clone)]
pub struct Env {
    vars: BTreeMap<String, String>,
    /// The working directory (where the repository root is looked for).
    pub cwd: PathBuf,
    /// Device and admin key files live under `<config_dir>/keys/` (access §6.2).
    pub config_dir: PathBuf,
    /// The spool and `last-used.json` (server and CLI §7).
    pub state_dir: PathBuf,
    /// A tmpfs for cached access tokens; `None`: no cache, the CLI renews per call.
    pub runtime_dir: Option<PathBuf>,
    /// The default Unix socket (`unix:default`).
    pub default_socket: PathBuf,
    /// A time source for tests that share a virtual clock with the server; `None`: the system's.
    pub clock: Option<Arc<dyn Fn() -> i64 + Send + Sync>>,
}

impl std::fmt::Debug for Env {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Env")
            .field("cwd", &self.cwd)
            .field("config_dir", &self.config_dir)
            .finish_non_exhaustive()
    }
}

impl Env {
    /// The real process environment.
    pub fn from_process() -> Env {
        let vars = std::env::vars().filter(|(k, _)| k.starts_with("AGENT_MEMORY_")).collect();
        Env {
            vars,
            cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            config_dir: agent_memory_platform::dirs::config_dir(),
            state_dir: agent_memory_platform::dirs::state_dir(),
            runtime_dir: agent_memory_platform::dirs::runtime_dir(),
            default_socket: agent_memory_platform::dirs::default_socket(),
            clock: None,
        }
    }

    /// An environment of its own: every directory under `root`, no variables except
    /// `AGENT_MEMORY_KEYRING=off` (tests share one real user keyring; the keyring tests turn it on).
    pub fn isolated(root: &std::path::Path, cwd: PathBuf) -> Env {
        Env {
            vars: BTreeMap::from([("AGENT_MEMORY_KEYRING".to_string(), "off".to_string())]),
            cwd,
            config_dir: root.join("config"),
            state_dir: root.join("state"),
            runtime_dir: Some(root.join("run")),
            default_socket: root.join("run/agent-memoryd.sock"),
            clock: None,
        }
    }

    pub fn var(&self, name: &str) -> Option<&str> {
        self.vars.get(name).map(String::as_str).filter(|v| !v.is_empty())
    }

    pub fn set(&mut self, name: &str, value: &str) {
        self.vars.insert(name.to_string(), value.to_string());
    }

    pub fn unset(&mut self, name: &str) {
        self.vars.remove(name);
    }

    pub fn now_ms(&self) -> i64 {
        if let Some(clock) = &self.clock {
            return clock();
        }
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }
}

/// The streams of a run.
pub struct Io<'a> {
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
    pub input: &'a mut dyn Read,
}

impl Io<'_> {
    pub fn say(&mut self, text: &str) {
        let _ = self.out.write_all(text.as_bytes());
    }

    pub fn warn(&mut self, text: &str) {
        let _ = self.err.write_all(text.as_bytes());
    }
}
