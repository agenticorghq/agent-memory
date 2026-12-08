//! Where things live (server and CLI §4.1, §6.2; access §9) and the settings `init` writes.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// The default TLS listener (server and CLI §4.1).
pub const DEFAULT_TLS_LISTEN: &str = "127.0.0.1:7720";

/// The data root and the paths below it.
#[derive(Debug, Clone)]
pub struct Layout {
    pub root: PathBuf,
}

impl Layout {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// `<root>/server`: the server id, the TLS keys, the settings and the credential registry.
    pub fn server_dir(&self) -> PathBuf {
        self.root.join("server")
    }

    /// `<root>/run`: `serve.lock`.
    pub fn run_dir(&self) -> PathBuf {
        self.root.join("run")
    }

    pub fn lock_path(&self) -> PathBuf {
        self.run_dir().join("serve.lock")
    }

    pub fn settings_path(&self) -> PathBuf {
        self.server_dir().join("settings.json")
    }

    pub fn auth_path(&self) -> PathBuf {
        self.server_dir().join("auth.json")
    }

    pub fn server_id_path(&self) -> PathBuf {
        self.server_dir().join("server-id")
    }
}

/// `$AGENT_MEMORY_DATA_ROOT`, else `$XDG_DATA_HOME/agent-memory`, else `~/.local/share/agent-memory`.
pub fn default_data_root() -> PathBuf {
    if let Some(p) = std::env::var_os("AGENT_MEMORY_DATA_ROOT").filter(|p| !p.is_empty()) {
        return p.into();
    }
    if let Some(p) = std::env::var_os("XDG_DATA_HOME").filter(|p| !p.is_empty()) {
        return Path::new(&p).join("agent-memory");
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    home.join(".local/share/agent-memory")
}

/// The default Unix socket (see `agent_memory_platform::dirs::default_socket`).
pub fn default_socket_path() -> PathBuf {
    agent_memory_platform::dirs::default_socket()
}

/// What `agentmemoryd init` decided and `serve` reads back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// `auth.single_user` (access §6.3): automatic enrollment over the Unix socket.
    pub single_user: bool,
    /// The TLS listen address (`host:port`).
    pub tls_listen: String,
    /// The Unix socket path; `None`: the default.
    pub socket: Option<String>,
    /// `auth.admin_presence`: `none` (the explicit opt-in) or `unconfigured` (P0 default).
    pub admin_presence: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            single_user: true,
            tls_listen: DEFAULT_TLS_LISTEN.into(),
            socket: None,
            admin_presence: "unconfigured".into(),
        }
    }
}

impl Settings {
    pub fn to_json(&self) -> String {
        let v = json!({
            "single_user": self.single_user,
            "tls_listen": self.tls_listen,
            "socket": self.socket,
            "admin_presence": self.admin_presence,
        });
        serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
    }

    pub fn from_json(text: &str) -> Result<Settings, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("settings.json: {e}"))?;
        let d = Settings::default();
        Ok(Settings {
            single_user: v.get("single_user").and_then(Value::as_bool).unwrap_or(d.single_user),
            tls_listen: v.get("tls_listen").and_then(Value::as_str).map_or(d.tls_listen, str::to_string),
            socket: v.get("socket").and_then(Value::as_str).map(str::to_string),
            admin_presence: v
                .get("admin_presence")
                .and_then(Value::as_str)
                .map_or(d.admin_presence, str::to_string),
        })
    }

    pub fn load(layout: &Layout) -> Result<Settings, String> {
        let text =
            agent_memory_platform::fs::read_private(&layout.settings_path(), 64 * 1024).map_err(|e| format!("settings.json: {e}"))?;
        Settings::from_json(&String::from_utf8_lossy(&text))
    }

    pub fn save(&self, layout: &Layout) -> Result<(), String> {
        agent_memory_platform::fs::write_private_atomic(&layout.settings_path(), self.to_json().as_bytes(), true)
            .map_err(|e| format!("settings.json: {e}"))
    }

    /// The socket this server listens on.
    pub fn socket_path(&self) -> PathBuf {
        self.socket.as_deref().map(PathBuf::from).unwrap_or_else(default_socket_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip() {
        let s = Settings {
            single_user: false,
            tls_listen: "0.0.0.0:9000".into(),
            socket: Some("/tmp/x.sock".into()),
            admin_presence: "none".into(),
        };
        assert_eq!(Settings::from_json(&s.to_json()).unwrap(), s);
        assert_eq!(Settings::from_json("{}").unwrap(), Settings::default());
        assert!(Settings::from_json("not json").is_err());
    }
}
