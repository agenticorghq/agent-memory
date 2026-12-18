//! Device keys, admin keys and cached access tokens on this machine (access §6.2, §6.4).
//!
//! Keys are the `0600` file keystore (S-5 format, `agent_memory_platform::keystore`) at
//! `<config>/keys/<server id>/<agent id>.key`, with the device id the server gave next to it in
//! `<agent id>.device`. An admin key is `<adm id>.key` in the same directory. Access tokens are
//! cached in a `0600` file under the runtime directory (a tmpfs); without one there is no cache and
//! the CLI renews per call. Nothing here ever writes a token to persistent storage.

use std::path::{Path, PathBuf};

use agent_memory_platform::fs as pfs;
use agent_memory_platform::keystore::{self, KeyError};
use agent_memory_platform::signer::{self, Signer};

use crate::env::Env;

/// An id as a path component: one that is not `[A-Za-z0-9_-]` (a committed identity file or a
/// server's answer must not reach out of the keys directory, audit finding 14) becomes a name no
/// real id has.
fn component(id: &str) -> &str {
    if id.is_empty() || crate::identity::safe_id(id) {
        id
    } else {
        "invalid-id"
    }
}

fn dir(env: &Env, server_id: &str) -> PathBuf {
    env.config_dir.join("keys").join(component(server_id))
}

pub fn key_path(env: &Env, server_id: &str, agent_id: &str) -> PathBuf {
    dir(env, server_id).join(format!("{}.key", component(agent_id)))
}

pub fn device_path(env: &Env, server_id: &str, agent_id: &str) -> PathBuf {
    dir(env, server_id).join(format!("{}.device", component(agent_id)))
}

/// A device key and the id the server gave it.
pub struct DeviceKey {
    pub key: Signer,
    pub device_id: String,
}

/// The enrolled device key for (server, agent) on this machine, if there is one. A key file that
/// is unsafe or corrupt is an error, never silently ignored.
pub fn load_device(env: &Env, server_id: &str, agent_id: &str) -> Result<Option<DeviceKey>, String> {
    let (kp, dp) = (key_path(env, server_id, agent_id), device_path(env, server_id, agent_id));
    if !kp.exists() || !dp.exists() {
        return Ok(None);
    }
    let key = signer::load(&kp).map_err(|e| format!("{}: {e}", kp.display()))?;
    let device_id = pfs::read_private(&dp, 256).map_err(|e| format!("{}: {e}", dp.display()))?;
    let device_id = String::from_utf8_lossy(&device_id).trim().to_string();
    if !device_id.starts_with("dev_") {
        return Err(format!("{}: not a device id", dp.display()));
    }
    Ok(Some(DeviceKey { key, device_id }))
}

/// Whether a key file exists for (server, agent) even when no device id is recorded yet.
pub fn has_key(env: &Env, server_id: &str, agent_id: &str) -> bool {
    key_path(env, server_id, agent_id).exists()
}

/// Creates a key at a temporary path under the keys directory; returns the path and the public
/// point. The caller moves it into place once the server has named the agent and the device.
pub fn create_pending(env: &Env, tag: &str) -> Result<(PathBuf, Vec<u8>), String> {
    let path = env.config_dir.join("keys").join("pending").join(format!("{tag}.key"));
    let point = create_key(env, &path)?;
    Ok((path, point))
}

/// Creates a device key at `path` in the keystore this machine uses (access §6.2): a TPM key
/// through the `agent-memory-keys` helper when it is installed, reaches a TPM and creates the key,
/// else the `0600` file key. `AGENT_MEMORY_KEYSTORE=file` or `tpm` chooses; `tpm` fails rather than fall back.
pub fn create_key(env: &Env, path: &Path) -> Result<Vec<u8>, String> {
    let file = |path: &Path| keystore::create(path).map_err(|e| format!("creating the device key: {e}"));
    match env.var("AGENT_MEMORY_KEYSTORE") {
        Some("file") => file(path),
        Some("tpm") => signer::create_tpm(path).map_err(|e| format!("creating the device key in the TPM: {e}")),
        Some(other) => Err(format!("AGENT_MEMORY_KEYSTORE={other}: expected file or tpm")),
        // Unset: the TPM when it answers and takes the key (an owner password or a lockout refuses
        // it), else the file key.
        None => match signer::tpm_available().then(|| signer::create_tpm(path)) {
            Some(Ok(point)) => Ok(point),
            _ => file(path),
        },
    }
}

/// Moves a pending key to its final place and records the device id. Never replaces a key.
pub fn install(env: &Env, pending: &Path, server_id: &str, agent_id: &str, device_id: &str) -> Result<(), String> {
    let dest_dir = dir(env, server_id);
    pfs::ensure_private_dir(&dest_dir).map_err(|e| format!("{}: {e}", dest_dir.display()))?;
    let dest = key_path(env, server_id, agent_id);
    let bytes = pfs::read_private(pending, 4096).map_err(|e| format!("{}: {e}", pending.display()))?;
    match pfs::write_private_atomic(&dest, &bytes, false) {
        Ok(()) => {}
        // A key is already there (a repeated login): the existing one stays; it is the one the
        // server enrolled, and the pending one is discarded.
        Err(pfs::FsError::Exists) => {
            let _ = std::fs::remove_file(pending);
            return Err(format!("a device key already exists at {}", dest.display()));
        }
        Err(e) => return Err(format!("{}: {e}", dest.display())),
    }
    let _ = std::fs::remove_file(pending);
    pfs::write_private_atomic(&device_path(env, server_id, agent_id), format!("{device_id}\n").as_bytes(), true)
        .map_err(|e| format!("recording the device id: {e}"))
}

/// Deletes the device key and its device id (logout).
pub fn delete_device(env: &Env, server_id: &str, agent_id: &str) -> Result<(), String> {
    keystore::delete(&key_path(env, server_id, agent_id)).map_err(|e| e.to_string())?;
    match std::fs::remove_file(device_path(env, server_id, agent_id)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// Every (server id, agent id) with a device key on this machine.
pub fn all_devices(env: &Env) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(servers) = std::fs::read_dir(env.config_dir.join("keys")) else {
        return out;
    };
    for server in servers.flatten() {
        let sid = server.file_name().to_string_lossy().into_owned();
        if !sid.starts_with("srv_") {
            continue;
        }
        let Ok(files) = std::fs::read_dir(server.path()) else { continue };
        for f in files.flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            if let Some(agent) = name.strip_suffix(".key") {
                if !agent.starts_with("adm_") {
                    out.push((sid.clone(), agent.to_string()));
                }
            }
        }
    }
    out.sort();
    out
}

/// The server a key for this agent id is held for (an `agent_id` works anywhere the machine holds
/// a credential for it, access §4).
pub fn server_of_agent(env: &Env, agent_id: &str) -> Option<String> {
    all_devices(env).into_iter().find(|(_, a)| a == agent_id).map(|(s, _)| s)
}

/// The admin key of this server on this machine (`<adm id>.key`), with its credential id.
pub fn admin_key(env: &Env, server_id: &str) -> Result<Option<(String, Signer)>, String> {
    // A host's service key: AGENT_MEMORY_ADMIN_KEY names the file; its id is in `<file>.id` or is the
    // file's name (`adm_<ulid>.key`).
    if let Some(path) = env.var("AGENT_MEMORY_ADMIN_KEY") {
        let path = Path::new(path);
        let key = Signer::File(keystore::load(path).map_err(|e: KeyError| format!("{}: {e}", path.display()))?);
        let mut side = path.as_os_str().to_os_string();
        side.push(".id");
        let id = match pfs::read_private(Path::new(&side), 256) {
            Ok(b) => String::from_utf8_lossy(&b).trim().to_string(),
            Err(_) => path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        };
        if !id.starts_with("adm_") {
            return Err(format!(
                "{}: no admin credential id (expected {}.id)",
                path.display(),
                path.display()
            ));
        }
        return Ok(Some((id, key)));
    }
    let Ok(files) = std::fs::read_dir(dir(env, server_id)) else {
        return Ok(None);
    };
    let mut names: Vec<String> = files
        .flatten()
        .map(|f| f.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("adm_") && n.ends_with(".key"))
        .collect();
    names.sort();
    let Some(name) = names.pop() else { return Ok(None) };
    let path = dir(env, server_id).join(&name);
    let key = Signer::File(keystore::load(&path).map_err(|e: KeyError| format!("{}: {e}", path.display()))?);
    Ok(Some((name.trim_end_matches(".key").to_string(), key)))
}

/// Where an admin key's file goes: `<config>/keys/<server id>/<adm id>.key`.
pub fn admin_key_path(env: &Env, server_id: &str, id: &str) -> PathBuf {
    dir(env, server_id).join(format!("{id}.key"))
}

/// The owner admin key this machine holds for `server_id`, or, when the server is not known yet
/// (`init` on a fresh clone), for the only server it holds one for: (server id, credential id,
/// key). A file that is unsafe or corrupt is no key (the self-approval then simply does not
/// happen; `agent-memory whoami`-style commands report the file).
pub fn owner_admin_key(env: &Env, server_id: &str) -> Option<(String, String, Signer)> {
    let try_server = |sid: &str| -> Option<(String, String, Signer)> {
        let (id, key) = admin_key(env, sid).ok().flatten()?;
        Some((sid.to_string(), id, key))
    };
    if !server_id.is_empty() {
        return try_server(server_id);
    }
    let servers: Vec<String> = std::fs::read_dir(env.config_dir.join("keys"))
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with("srv_"))
                .collect()
        })
        .unwrap_or_default();
    let found: Vec<_> = servers.iter().filter_map(|s| try_server(s)).collect();
    match found.len() {
        1 => found.into_iter().next(),
        _ => None,
    }
}

/// A cached access token.
pub struct Cached {
    pub token: String,
    pub expires_at_ms: i64,
}

fn cache_file(env: &Env, server_id: &str, who: &str) -> Option<PathBuf> {
    let base = env.runtime_dir.as_ref()?;
    let digest = ring::digest::digest(&ring::digest::SHA256, format!("{server_id}/{who}").as_bytes());
    let name: String = digest.as_ref()[..12].iter().map(|b| format!("{b:02x}")).collect();
    Some(base.join("tokens").join(name))
}

/// Whether the kernel user keyring may be tried (`AGENT_MEMORY_KEYRING=off` skips it: a sandbox
/// that is known to refuse it, and the tests of the fallback).
fn keyring_wanted(env: &Env) -> bool {
    cfg!(target_os = "linux") && env.var("AGENT_MEMORY_KEYRING") != Some("off")
}

/// The keyring description of a cached token.
fn keyring_desc(server_id: &str, who: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, format!("{server_id}/{who}").as_bytes());
    let name: String = digest.as_ref()[..12].iter().map(|b| format!("{b:02x}")).collect();
    format!("agent-memory:token:{name}")
}

fn parse_cached(env: &Env, bytes: &[u8], device_id: Option<&str>) -> Option<Cached> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut lines = text.lines();
    let expires_at_ms = lines.next()?.parse::<i64>().ok()?;
    let token = lines.next()?.trim();
    let cached_device = lines.next();
    if device_id.is_some() && device_id != cached_device {
        return None;
    }
    (expires_at_ms.saturating_sub(5_000) > env.now_ms() && token.starts_with("amt_")).then(|| Cached {
        token: token.to_string(),
        expires_at_ms,
    })
}

/// The cached token for (server, agent or credential), when it is still valid for at least five
/// seconds: from the kernel `@u` keyring (an expired key, `EKEYEXPIRED`, is no token: renew), else
/// from the `0600` file under the runtime directory. A missing, unreadable, too-open or expired
/// entry is no token.
pub fn cache_get(env: &Env, server_id: &str, who: &str) -> Option<Cached> {
    cache_get_for(env, server_id, who, None)
}

/// Reuse tokens only for the device that proved its key when the token was issued.
pub(crate) fn cache_get_device(env: &Env, server_id: &str, agent_id: &str, device_id: &str) -> Option<Cached> {
    cache_get_for(env, server_id, agent_id, Some(device_id))
}

fn cache_get_for(env: &Env, server_id: &str, who: &str, device_id: Option<&str>) -> Option<Cached> {
    if keyring_wanted(env) {
        if let Ok(Some(bytes)) = agent_memory_platform::keyring_read(&keyring_desc(server_id, who)) {
            if let Some(c) = parse_cached(env, &bytes, device_id) {
                return Some(c);
            }
        }
    }
    let path = cache_file(env, server_id, who)?;
    let bytes = pfs::read_private(&path, 512).ok()?;
    parse_cached(env, &bytes, device_id)
}

/// Caches a token: in the `@u` keyring with a timeout equal to its remaining lifetime; where the
/// keyring refuses (`EPERM` under Docker's default seccomp profile, `EDQUOT`, no support) in a
/// `0600` file under the runtime directory; without one, nowhere (the CLI renews per call).
pub fn cache_put(env: &Env, server_id: &str, who: &str, token: &str, expires_at_ms: i64) {
    let payload = format!("{expires_at_ms}\n{token}\n");
    cache_write(env, server_id, who, expires_at_ms, &payload);
}

pub(crate) fn cache_put_device(env: &Env, server_id: &str, agent_id: &str, device_id: &str, token: &str, expires_at_ms: i64) {
    if crate::identity::safe_id(device_id) && token.starts_with("amt_") && !token.contains(['\n', '\r']) {
        let payload = format!("{expires_at_ms}\n{token}\n{device_id}\n");
        cache_write(env, server_id, agent_id, expires_at_ms, &payload);
    }
}

fn cache_write(env: &Env, server_id: &str, who: &str, expires_at_ms: i64, payload: &str) {
    if keyring_wanted(env) {
        let left_s = (expires_at_ms.saturating_sub(env.now_ms()).max(0) as u64)
            .div_ceil(1000)
            .clamp(1, u64::from(u32::MAX)) as u32;
        if agent_memory_platform::keyring_add(&keyring_desc(server_id, who), payload.as_bytes(), left_s).is_ok() {
            // A stale file from an earlier fallback would shadow nothing, but must not outlive it.
            if let Some(path) = cache_file(env, server_id, who) {
                let _ = std::fs::remove_file(path);
            }
            return;
        }
    }
    let Some(path) = cache_file(env, server_id, who) else { return };
    let Some(dir) = path.parent() else { return };
    if let Some(base) = dir.parent() {
        if pfs::ensure_private_dir(base).is_err() {
            return;
        }
    }
    if pfs::ensure_private_dir(dir).is_err() {
        return;
    }
    let _ = pfs::write_private_atomic(&path, payload.as_bytes(), true);
}

pub fn cache_remove(env: &Env, server_id: &str, who: &str) {
    if keyring_wanted(env) {
        let _ = agent_memory_platform::keyring_remove(&keyring_desc(server_id, who));
    }
    if let Some(path) = cache_file(env, server_id, who) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_token_cache_requires_the_issuing_device() {
        let mut env = Env::isolated(Path::new("/unused"), PathBuf::new());
        env.clock = Some(std::sync::Arc::new(|| 0));
        let legacy = b"10000\namt_legacy\n";
        assert!(parse_cached(&env, legacy, None).is_some());
        assert!(parse_cached(&env, legacy, Some("dev_current")).is_none());
        let issued = b"10000\namt_current\ndev_current\n";
        assert!(parse_cached(&env, issued, Some("dev_previous")).is_none());
        assert_eq!(parse_cached(&env, issued, Some("dev_current")).unwrap().token, "amt_current");
    }

    #[test]
    fn the_keystore_choice() {
        let root = std::env::temp_dir().join(format!("am-cli-keystore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut env = Env::isolated(&root, root.clone());
        env.set("AGENT_MEMORY_KEYSTORE", "file");
        let p = root.join("keys").join("a.key");
        assert_eq!(create_key(&env, &p).unwrap().len(), 65);
        assert!(!signer::load(&p).unwrap().hardware());
        env.set("AGENT_MEMORY_KEYSTORE", "tpm");
        // No helper next to a test binary: `tpm` fails instead of falling back to a file.
        if signer::helper_path().is_none() {
            assert!(create_key(&env, &root.join("keys").join("b.key")).is_err());
        }
        env.set("AGENT_MEMORY_KEYSTORE", "secure");
        assert!(create_key(&env, &root.join("keys").join("c.key"))
            .unwrap_err()
            .contains("expected file or tpm"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
