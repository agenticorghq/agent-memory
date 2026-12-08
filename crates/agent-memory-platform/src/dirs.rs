//! Where the per-user directories are (server and CLI §4.1, §7; access §6.2, §6.4). The one place
//! that knows the macOS locations differ from the XDG ones.

use std::path::PathBuf;

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn home() -> PathBuf {
    env_dir("HOME").unwrap_or_else(std::env::temp_dir)
}

/// `$XDG_CONFIG_HOME/agent-memory` (`~/.config/agent-memory`); macOS
/// `~/Library/Application Support/agent-memory`. Device and admin key files live under `keys/`.
pub fn config_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        env_dir("XDG_CONFIG_HOME")
            .map(|d| d.join("agent-memory"))
            .unwrap_or_else(|| home().join("Library/Application Support/agent-memory"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        env_dir("XDG_CONFIG_HOME")
            .unwrap_or_else(|| home().join(".config"))
            .join("agent-memory")
    }
}

/// `$XDG_STATE_HOME/agent-memory` (`~/.local/state/agent-memory`); macOS
/// `~/Library/Application Support/agent-memory`. The offline spool and `last-used.json`.
pub fn state_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        env_dir("XDG_STATE_HOME")
            .map(|d| d.join("agent-memory"))
            .unwrap_or_else(|| home().join("Library/Application Support/agent-memory"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        env_dir("XDG_STATE_HOME")
            .unwrap_or_else(|| home().join(".local/state"))
            .join("agent-memory")
    }
}

/// `$XDG_RUNTIME_DIR/agent-memory` where there is a runtime directory (a tmpfs, so a cached token
/// never reaches persistent storage); `None` without one.
pub fn runtime_dir() -> Option<PathBuf> {
    env_dir("XDG_RUNTIME_DIR").map(|d| d.join("agent-memory"))
}

/// The default Unix socket (server and CLI §4.1): `$XDG_RUNTIME_DIR/agent-memory/agent-memoryd.sock`
/// on Linux, `$TMPDIR/agent-memory/agent-memoryd.sock` on macOS, and a per-user
/// `$TMPDIR/agent-memory-<uid>/agent-memoryd.sock` on Linux where no runtime directory exists. `$AGENT_MEMORY_SOCKET` overrides it.
pub fn default_socket() -> PathBuf {
    if let Some(p) = env_dir("AGENT_MEMORY_SOCKET") {
        return p;
    }
    #[cfg(target_os = "macos")]
    let base = env_dir("TMPDIR").unwrap_or_else(std::env::temp_dir);
    #[cfg(not(target_os = "macos"))]
    let base = match env_dir("XDG_RUNTIME_DIR") {
        Some(d) => d,
        // No runtime directory: never the shared `/tmp/agent-memory/` another user could have
        // made first; a per-user name whose owner and mode the CLI checks before connecting.
        None => return std::env::temp_dir().join(format!("agent-memory-{}/agent-memoryd.sock", crate::sys::effective_uid())),
    };
    base.join("agent-memory/agent-memoryd.sock")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directories_end_in_agent_memory() {
        assert!(config_dir().ends_with("agent-memory"));
        assert!(state_dir().ends_with("agent-memory"));
        assert!(default_socket().to_string_lossy().contains("agent-memory") || std::env::var_os("AGENT_MEMORY_SOCKET").is_some());
    }
}
