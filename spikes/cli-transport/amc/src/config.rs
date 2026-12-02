//! Client configuration: a committed `agent-memory.json` such as
//! `{"server": "tls://10.0.0.5:7443", "server_name": "agent-memoryd", "cert_sha256": "9f86d0…"}`,
//! overridden by `AGENT_MEMORY_SERVER`. The light CLI has no JSON library: this reader accepts a
//! flat object of string values only, which is all the client needs.

use std::path::PathBuf;

pub struct Config {
    pairs: Vec<(String, String)>,
}

impl Config {
    /// `$AGENT_MEMORY_CONFIG`, else `./agent-memory.json`; missing file = empty config.
    pub fn load() -> Config {
        let path = std::env::var_os("AGENT_MEMORY_CONFIG")
            .map(PathBuf::from)
            .unwrap_or("agent-memory.json".into());
        Config::parse(&std::fs::read_to_string(path).unwrap_or_default())
    }

    pub fn parse(s: &str) -> Config {
        let mut strings = Vec::new();
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            if c != '"' {
                continue;
            }
            let mut v = String::new();
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => v.extend(chars.next()),
                    c => v.push(c),
                }
            }
            strings.push(v);
        }
        let mut it = strings.into_iter();
        let mut pairs = Vec::new();
        while let (Some(k), Some(v)) = (it.next(), it.next()) {
            pairs.push((k, v));
        }
        Config { pairs }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// `host:port` of the server: `AGENT_MEMORY_SERVER` or `server`, scheme stripped.
    pub fn addr(&self, default: &str) -> String {
        let s = std::env::var("AGENT_MEMORY_SERVER").ok();
        let s = s.as_deref().or(self.get("server")).unwrap_or(default);
        s.split_once("://").map_or(s, |(_, a)| a).to_string()
    }

    pub fn server_name(&self) -> &str {
        self.get("server_name").unwrap_or("agent-memoryd")
    }

    /// The pinned SHA-256 of the server's certificate (hex, colons allowed).
    pub fn pin(&self) -> Option<[u8; 32]> {
        let hex: Vec<u8> = self.get("cert_sha256")?.bytes().filter(|b| *b != b':').collect();
        let mut out = [0u8; 32];
        if hex.len() != 64 {
            return None;
        }
        for (i, pair) in hex.chunks(2).enumerate() {
            out[i] = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
        }
        Some(out)
    }
}

/// Default local socket (server and CLI §4.1): `$AGENT_MEMORY_SOCKET`, else
/// `$XDG_RUNTIME_DIR/agent-memory/agent-memoryd.sock`.
pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("AGENT_MEMORY_SOCKET") {
        return p.into();
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    dir.join("agent-memory/agent-memoryd.sock")
}
