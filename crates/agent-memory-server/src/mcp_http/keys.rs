//! Revocable long-lived per-agent MCP API keys (`amk_<32-byte-base64url>`).
//!
//! Stored strictly as `blake3` hashes in `<data_root>/server/mcp-keys.json` (`0600` atomic write)
//! and hot-reloaded on `(size, mtime, ino)` change so `agent-memoryd mcp-key create|revoke`
//! takes effect immediately on a running server with zero restart and zero AMP v1 schema changes.
//!
//! MCP API keys are strictly bound 1:1 to a single agent bank (`Caller::agent`) and are ONLY
//! accepted by the standalone MCP HTTP/HTTPS listener (never for admin operations).

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use agent_memory_platform::fs as pfs;
use serde_json::{json, Value};

use crate::layout::Layout;
use crate::util;

/// Prefix of revocable long-lived MCP API keys (distinct from short-lived `amt_` AMP tokens).
pub const MCP_KEY_PREFIX: &str = "amk_";
const FILE_NAME: &str = "mcp-keys.json";
const MAX_KEYS_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Metadata for one revocable MCP API key (never holds the plaintext secret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpKeyRecord {
    pub key_id: String,
    pub hash: String,
    pub agent_id: String,
    pub label: String,
    pub created_at_ms: i64,
    pub expires_at_ms: Option<i64>,
    pub revoked: bool,
}

/// Verified MCP API key identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedMcpKey {
    pub key_id: String,
    pub agent_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpKeyErr {
    Unknown,
    Revoked,
    Expired,
}

/// Path to the private `0600` MCP key store under `<data_root>/server/`.
pub fn store_path(layout: &Layout) -> PathBuf {
    layout.server_dir().join(FILE_NAME)
}

fn hash_key(secret: &str) -> String {
    blake3::hash(secret.as_bytes()).to_hex().to_string()
}

fn valid_agent_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn parse_records(raw: &[u8]) -> Result<Vec<McpKeyRecord>, String> {
    let val: Value = serde_json::from_slice(raw).map_err(|e| format!("parsing {FILE_NAME}: {e}"))?;
    let arr = val
        .get("keys")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{FILE_NAME}: expected top-level 'keys' array"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(obj) = item.as_object() else { continue };
        let key_id = obj.get("key_id").and_then(Value::as_str).unwrap_or_default().to_string();
        let hash = obj.get("hash").and_then(Value::as_str).unwrap_or_default().to_string();
        let agent_id = obj.get("agent_id").and_then(Value::as_str).unwrap_or_default().to_string();
        if key_id.is_empty() || hash.is_empty() || agent_id.is_empty() {
            continue;
        }
        out.push(McpKeyRecord {
            key_id,
            hash,
            agent_id,
            label: obj.get("label").and_then(Value::as_str).unwrap_or_default().to_string(),
            created_at_ms: obj.get("created_at_ms").and_then(Value::as_i64).unwrap_or(0),
            expires_at_ms: obj.get("expires_at_ms").and_then(Value::as_i64),
            revoked: obj.get("revoked").and_then(Value::as_bool).unwrap_or(false),
        });
    }
    Ok(out)
}

fn encode_records(records: &[McpKeyRecord]) -> Vec<u8> {
    let items: Vec<Value> = records
        .iter()
        .map(|r| {
            json!({
                "key_id": r.key_id,
                "hash": r.hash,
                "agent_id": r.agent_id,
                "label": r.label,
                "created_at_ms": r.created_at_ms,
                "expires_at_ms": r.expires_at_ms,
                "revoked": r.revoked,
            })
        })
        .collect();
    let mut s = serde_json::to_string_pretty(&json!({ "version": 1, "keys": items })).unwrap_or_else(|_| "{}".into());
    s.push('\n');
    s.into_bytes()
}

fn load_records(path: &Path) -> Result<Vec<McpKeyRecord>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let bytes = pfs::read_private(path, MAX_KEYS_FILE_BYTES).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_records(&bytes)
}

fn save_records(path: &Path, records: &[McpKeyRecord]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        pfs::ensure_private_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let bytes = encode_records(records);
    pfs::write_private_atomic(path, &bytes, true).map_err(|e| format!("{}: {e}", path.display()))
}

/// Creates a new revocable MCP API key strictly bound to `agent_id`, persisting only its blake3
/// hash in `0600` `<data_root>/server/mcp-keys.json`. Returns `(plaintext_key, record)`.
pub fn create(path: &Path, agent_id: &str, label: &str, ttl_days: Option<u32>, now_ms: i64) -> Result<(String, McpKeyRecord), String> {
    if !valid_agent_id(agent_id) {
        return Err(format!("invalid agent_id {agent_id:?}: expected 1..=128 bytes of [A-Za-z0-9_-]"));
    }
    if label.len() > 64 {
        return Err("label is at most 64 bytes".into());
    }
    let expires_at_ms = match ttl_days {
        Some(0) => return Err("--ttl-days must be at least 1 (omit for no expiry)".into()),
        Some(days) => Some(now_ms.saturating_add(i64::from(days).saturating_mul(86_400_000))),
        None => None,
    };
    let secret = format!("{MCP_KEY_PREFIX}{}", util::base64url(&util::random::<32>()));
    let record = McpKeyRecord {
        key_id: util::new_id("mk", now_ms),
        hash: hash_key(&secret),
        agent_id: agent_id.to_string(),
        label: label.to_string(),
        created_at_ms: now_ms,
        expires_at_ms,
        revoked: false,
    };
    let mut records = load_records(path)?;
    records.push(record.clone());
    save_records(path, &records)?;
    Ok((secret, record))
}

/// Lists all MCP API keys (optionally filtered by `agent_id`).
pub fn list(path: &Path, agent_filter: Option<&str>) -> Result<Vec<McpKeyRecord>, String> {
    let mut records = load_records(path)?;
    if let Some(a) = agent_filter {
        records.retain(|r| r.agent_id == a);
    }
    Ok(records)
}

/// Marks `key_id` revoked atomically. Takes effect immediately on running servers.
pub fn revoke(path: &Path, key_id: &str) -> Result<McpKeyRecord, String> {
    let mut records = load_records(path)?;
    let Some(rec) = records.iter_mut().find(|r| r.key_id == key_id) else {
        return Err(format!("no such MCP key {key_id:?}"));
    };
    rec.revoked = true;
    let updated = rec.clone();
    save_records(path, &records)?;
    Ok(updated)
}

type FileStamp = (u64, i64, u64);

fn stamp_of(path: &Path) -> Option<FileStamp> {
    std::fs::metadata(path)
        .ok()
        .map(|m| (m.len(), m.mtime().saturating_mul(1_000_000_000) + m.mtime_nsec(), m.ino()))
}

struct CachedKeys {
    stamp: Option<FileStamp>,
    records: Vec<McpKeyRecord>,
}

/// Hot-reloading read-only verifier held by `mcp_http`.
pub struct McpKeyStore {
    path: PathBuf,
    cache: Mutex<CachedKeys>,
}

impl McpKeyStore {
    pub fn open(path: PathBuf) -> Self {
        let stamp = stamp_of(&path);
        let records = load_records(&path).unwrap_or_default();
        Self {
            path,
            cache: Mutex::new(CachedKeys { stamp, records }),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Verifies a plaintext `amk_...` key, hot-reloading `mcp-keys.json` whenever the file changed.
    pub fn verify(&self, secret: &str, now_ms: i64) -> Result<VerifiedMcpKey, McpKeyErr> {
        let mut g = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let cur_stamp = stamp_of(&self.path);
        if cur_stamp != g.stamp {
            g.records = load_records(&self.path).unwrap_or_default();
            g.stamp = cur_stamp;
        }
        let target_hash = hash_key(secret);
        let Some(rec) = g.records.iter().find(|r| r.hash == target_hash) else {
            return Err(McpKeyErr::Unknown);
        };
        if rec.revoked {
            return Err(McpKeyErr::Revoked);
        }
        if rec.expires_at_ms.is_some_and(|exp| now_ms >= exp) {
            return Err(McpKeyErr::Expired);
        }
        Ok(VerifiedMcpKey {
            key_id: rec.key_id.clone(),
            agent_id: rec.agent_id.clone(),
        })
    }
}

const CLI_HELP: &str = "\
agent-memoryd mcp-key - manage revocable long-lived per-agent MCP API keys (amk_...)
  create <agent_id> [--label <name>] [--ttl-days <n>] [--data-root <dir>]
      Mint a revocable Bearer API key bound strictly to one agent bank. Shown once.
  list [--agent <agent_id>] [--data-root <dir>]
      List MCP API keys (id, agent, label, status, expiry).
  revoke <key_id> [--data-root <dir>]
      Revoke a key immediately (hot-reloaded by a running daemon with zero restart).
";

/// CLI entrypoint for `agent-memoryd mcp-key create|list|revoke`.
pub fn cli(mut p: lexopt::Parser) -> i32 {
    use lexopt::prelude::*;
    let mut words: Vec<String> = Vec::new();
    let mut root = crate::layout::default_data_root();
    let mut label = String::new();
    let mut ttl_days: Option<u32> = None;
    let mut agent_filter: Option<String> = None;
    loop {
        let arg = match p.next() {
            Ok(Some(a)) => a,
            Ok(None) => break,
            Err(e) => {
                eprintln!("agent-memoryd: mcp-key: {e}\n{CLI_HELP}");
                return 2;
            }
        };
        let r: Result<(), String> = match arg {
            Value(v) => {
                words.push(v.to_string_lossy().into_owned());
                Ok(())
            }
            Long("data-root") => p.value().map(|v| root = v.into()).map_err(|e| e.to_string()),
            Long("label") => p
                .value()
                .map(|v| label = v.to_string_lossy().into_owned())
                .map_err(|e| e.to_string()),
            Long("agent") => p
                .value()
                .map(|v| agent_filter = Some(v.to_string_lossy().into_owned()))
                .map_err(|e| e.to_string()),
            Long("ttl-days") => p.value().map_err(|e| e.to_string()).and_then(|v| {
                v.to_string_lossy()
                    .parse::<u32>()
                    .map(|n| ttl_days = Some(n))
                    .map_err(|_| "--ttl-days expects a positive integer".into())
            }),
            Long("help") | Short('h') => {
                print!("{CLI_HELP}");
                return 0;
            }
            other => Err(format!("unexpected {other:?}")),
        };
        if let Err(e) = r {
            eprintln!("agent-memoryd: mcp-key: {e}\n{CLI_HELP}");
            return 2;
        }
    }
    let path = store_path(&Layout::new(root));
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    match words.first().map(String::as_str) {
        Some("create") => {
            let Some(agent_id) = words.get(1).or(agent_filter.as_ref()) else {
                eprintln!("agent-memoryd: mcp-key create requires <agent_id>\n{CLI_HELP}");
                return 2;
            };
            match create(&path, agent_id, &label, ttl_days, now_ms) {
                Ok((secret, rec)) => {
                    println!("key_id  {}", rec.key_id);
                    println!("agent   {}", rec.agent_id);
                    if !rec.label.is_empty() {
                        println!("label   {}", rec.label);
                    }
                    match rec.expires_at_ms {
                        Some(exp) => println!("expires {exp} (unix ms)"),
                        None => println!("expires never (revocable via: agent-memoryd mcp-key revoke {})", rec.key_id),
                    }
                    println!("key     {secret}");
                    println!("header  Authorization: Bearer {secret}");
                    println!("note    this key is shown once (only its blake3 hash is stored in 0600 mcp-keys.json)");
                    0
                }
                Err(e) => {
                    eprintln!("agent-memoryd: mcp-key create: {e}");
                    1
                }
            }
        }
        Some("list") => match list(&path, agent_filter.as_deref()) {
            Ok(records) => {
                if records.is_empty() {
                    println!("no MCP API keys configured");
                    return 0;
                }
                for r in records {
                    let status = if r.revoked {
                        "revoked"
                    } else if r.expires_at_ms.is_some_and(|e| now_ms >= e) {
                        "expired"
                    } else {
                        "active"
                    };
                    let exp = r.expires_at_ms.map_or_else(|| "never".to_string(), |e| e.to_string());
                    println!("{}  {}  {}  expires={}  label={}", r.key_id, r.agent_id, status, exp, r.label);
                }
                0
            }
            Err(e) => {
                eprintln!("agent-memoryd: mcp-key list: {e}");
                1
            }
        },
        Some("revoke") => {
            let Some(key_id) = words.get(1) else {
                eprintln!("agent-memoryd: mcp-key revoke requires <key_id>\n{CLI_HELP}");
                return 2;
            };
            match revoke(&path, key_id) {
                Ok(rec) => {
                    println!("revoked {} (agent {})", rec.key_id, rec.agent_id);
                    0
                }
                Err(e) => {
                    eprintln!("agent-memoryd: mcp-key revoke: {e}");
                    1
                }
            }
        }
        _ => {
            print!("{CLI_HELP}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_verify_hot_reload_and_revoke_mcp_key() {
        let dir = std::env::temp_dir().join(format!(
            "am-mcp-keys-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = dir.join("server").join(FILE_NAME);
        let store = McpKeyStore::open(path.clone());

        let (secret, rec) = create(&path, "agt_remote", "claude-web", None, 1_000_000).unwrap();
        assert!(secret.starts_with(MCP_KEY_PREFIX));
        assert!(rec.key_id.starts_with("mk_"));
        // File must never store the plaintext key.
        let disk = std::fs::read_to_string(&path).unwrap();
        assert!(!disk.contains(&secret), "plaintext secret leaked to disk");

        // Hot-reloads automatically without reopening store.
        let verified = store.verify(&secret, 1_000_500).unwrap();
        assert_eq!(verified.agent_id, "agt_remote");
        assert_eq!(verified.key_id, rec.key_id);

        // Expiring key honors ttl_days.
        let (exp_secret, _) = create(&path, "agt_remote", "temp", Some(1), 1_000_000).unwrap();
        assert!(store.verify(&exp_secret, 1_000_000 + 86_399_000).is_ok());
        assert_eq!(store.verify(&exp_secret, 1_000_000 + 86_400_000), Err(McpKeyErr::Expired));

        // Revocation takes effect immediately via hot-reload.
        revoke(&path, &rec.key_id).unwrap();
        assert_eq!(store.verify(&secret, 1_001_000), Err(McpKeyErr::Revoked));

        let listed = list(&path, Some("agt_remote")).unwrap();
        assert_eq!(listed.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
