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

    /// P0's credential snapshot, imported into `registry.db` once and renamed (P1a A1).
    pub fn legacy_auth_path(&self) -> PathBuf {
        self.server_dir().join("auth.json")
    }

    /// `<root>/registry.db`: the agent catalogue and the credentials.
    pub fn registry_path(&self) -> PathBuf {
        self.root.join("registry.db")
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

/// What `agent-memoryd init` decided and `serve` reads back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The TLS listen address (`host:port`).
    pub tls_listen: String,
    /// The Unix socket path; `None`: the default.
    pub socket: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            tls_listen: DEFAULT_TLS_LISTEN.into(),
            socket: None,
        }
    }
}

impl Settings {
    pub fn to_json(&self) -> String {
        let v = json!({
            "tls_listen": self.tls_listen,
            "socket": self.socket,
        });
        serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
    }

    pub fn from_json(text: &str) -> Result<Settings, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("settings.json: {e}"))?;
        let d = Settings::default();
        Ok(Settings {
            tls_listen: v.get("tls_listen").and_then(Value::as_str).map_or(d.tls_listen, str::to_string),
            socket: v.get("socket").and_then(Value::as_str).map(str::to_string),
        })
    }

    pub fn load(layout: &Layout) -> Result<Settings, String> {
        Settings::load_with_notes(layout).map(|r| r.0)
    }

    /// The settings and a line for each old key that is now ignored (round 18: `single_user` and
    /// `admin_presence` are gone; an old config is never an error).
    pub fn load_with_notes(layout: &Layout) -> Result<(Settings, Vec<String>), String> {
        let text =
            agent_memory_platform::fs::read_private(&layout.settings_path(), 64 * 1024).map_err(|e| format!("settings.json: {e}"))?;
        let text = String::from_utf8_lossy(&text);
        let mut notes = Vec::new();
        if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&text) {
            for key in ["single_user", "admin_presence"] {
                if m.contains_key(key) {
                    notes.push(format!(
                        "ignoring the old setting {key:?} in settings.json: admin is whoever holds an admin key and nothing is enrolled by the peer uid (access 6.3, 6.5)"
                    ));
                }
            }
        }
        Ok((Settings::from_json(&text)?, notes))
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
            tls_listen: "0.0.0.0:9000".into(),
            socket: Some("/tmp/x.sock".into()),
        };
        assert_eq!(Settings::from_json(&s.to_json()).unwrap(), s);
        assert_eq!(Settings::from_json("{}").unwrap(), Settings::default());
        assert!(Settings::from_json("not json").is_err());
        // An old config key is ignored, never an error.
        assert_eq!(
            Settings::from_json("{\"single_user\": true, \"admin_presence\": \"none\"}").unwrap(),
            Settings::default()
        );
    }
}
