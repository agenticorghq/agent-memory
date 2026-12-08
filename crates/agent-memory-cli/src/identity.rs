//! Agent identity files and resolution (access §3, §4): `.agents/agent-memory/<handle>/
//! agent-memory.json`, committed, no secrets, schema-strict; and the rules that say which agent
//! a call is for. The CLI never guesses: several files and no choice is `ambiguous_agent`.

use std::path::{Path, PathBuf};

use agent_memory_proto::proof;
use agent_memory_proto::time::{format_ms, parse_ms};

use crate::env::Env;
use crate::json::{self, quote, J};

pub const SCHEMA: &str = "agent-memory/agent-identity/1";
const MAX_FILE: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Identity {
    pub handle: String,
    pub agent_id: String,
    pub display_name: String,
    pub server_id: String,
    pub urls: Vec<String>,
    pub pins: Vec<String>,
    pub created_at: String,
}

pub fn valid_handle(h: &str) -> bool {
    let b = h.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

fn only_keys(v: &J, allowed: &[&str], what: &str) -> Result<(), String> {
    if let J::Obj(fields) = v {
        for (k, _) in fields {
            if !allowed.contains(&k.as_str()) {
                return Err(format!(
                    "{what}: unknown field {k:?} (an identity file holds no secrets and nothing else)"
                ));
            }
        }
        Ok(())
    } else {
        Err(format!("{what} must be an object"))
    }
}

fn string<'a>(v: &'a J, key: &str, what: &str) -> Result<&'a str, String> {
    v.get(key)
        .and_then(J::as_str)
        .ok_or_else(|| format!("{what}: {key} is missing or not a string"))
}

fn strings(v: &J, key: &str, what: &str) -> Result<Vec<String>, String> {
    let arr = v
        .get(key)
        .and_then(J::as_arr)
        .ok_or_else(|| format!("{what}: {key} is missing or not a list"))?;
    arr.iter()
        .map(|x| {
            x.as_str()
                .map(str::to_string)
                .ok_or_else(|| format!("{what}: {key} holds a non-string"))
        })
        .collect()
}

/// An id that may become part of a file name: `[A-Za-z0-9_-]`, 1 to 128 bytes (no dot, no slash).
pub fn safe_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Parses and validates an identity file; `dir_name` is the directory it sits in (the handle).
pub fn parse(text: &str, dir_name: &str) -> Result<Identity, String> {
    let v = json::parse(text).map_err(|e| format!("not a valid identity file: {e}"))?;
    only_keys(
        &v,
        &["schema", "handle", "agent_id", "display_name", "server", "created_at"],
        "identity file",
    )?;
    let schema = string(&v, "schema", "identity file")?;
    if schema != SCHEMA {
        return Err(if schema.starts_with("agent-memory/agent-identity/") {
            format!("schema {schema} is newer than this agent-memory ({SCHEMA}): upgrade agent-memory")
        } else {
            format!("schema {schema:?} is not an agent identity file")
        });
    }
    let handle = string(&v, "handle", "identity file")?;
    if !valid_handle(handle) {
        return Err(format!("handle {handle:?} must match [a-z0-9][a-z0-9-]{{0,31}}"));
    }
    if handle != dir_name {
        return Err(format!("handle {handle:?} must equal the directory name {dir_name:?}"));
    }
    let agent_id = string(&v, "agent_id", "identity file")?;
    // Ids build key and device file names, so only [A-Za-z0-9_-] (audit finding 14).
    if !safe_id(agent_id) {
        return Err("agent_id must be 1 to 128 characters of [A-Za-z0-9_-]".into());
    }
    let display_name = string(&v, "display_name", "identity file")?;
    if display_name.chars().count() > 64 {
        return Err("display_name is at most 64 characters".into());
    }
    let server = v.get("server").ok_or("identity file: server is missing")?;
    only_keys(server, &["id", "urls", "tls_pins"], "server")?;
    let server_id = string(server, "id", "server")?;
    let urls = strings(server, "urls", "server")?;
    let pins = strings(server, "tls_pins", "server")?;
    if !safe_id(server_id) {
        return Err("server.id must be 1 to 128 characters of [A-Za-z0-9_-]".into());
    }
    if urls.is_empty() {
        return Err("server needs an id and at least one url".into());
    }
    for u in &urls {
        // A committed file is shared: a relative or odd socket path would point the CLI at a
        // socket another person controls (audit finding 1).
        let unix_ok = u == "unix:default" || u.strip_prefix("unix:").is_some_and(|p| p.starts_with('/') && !p.contains('\0'));
        if !(unix_ok || u.starts_with("tls://")) {
            return Err(format!(
                "server url {u:?} must be unix:default, unix:/absolute/path or tls://host:port"
            ));
        }
    }
    if pins.len() > 2 || pins.iter().any(|p| proof::parse_pin(p).is_none() || !p.starts_with("sha256:")) {
        return Err("tls_pins are one or two sha256:<64 hex> entries".into());
    }
    let created_at = string(&v, "created_at", "identity file")?;
    parse_ms(created_at).map_err(|e| format!("created_at: {e}"))?;
    Ok(Identity {
        handle: handle.to_string(),
        agent_id: agent_id.to_string(),
        display_name: display_name.to_string(),
        server_id: server_id.to_string(),
        urls,
        pins,
        created_at: created_at.to_string(),
    })
}

fn list(items: &[String]) -> String {
    let inner: Vec<String> = items.iter().map(|s| quote(s)).collect();
    format!("[{}]", inner.join(", "))
}

/// The file text: the layout of access §3.1, with a final newline.
pub fn to_text(i: &Identity) -> String {
    format!(
        "{{\n  \"schema\": {},\n  \"handle\": {},\n  \"agent_id\": {},\n  \"display_name\": {},\n  \"server\": {{\n    \"id\": {},\n    \"urls\": {},\n    \"tls_pins\": {}\n  }},\n  \"created_at\": {}\n}}\n",
        quote(SCHEMA),
        quote(&i.handle),
        quote(&i.agent_id),
        quote(&i.display_name),
        quote(&i.server_id),
        list(&i.urls),
        list(&i.pins),
        quote(&i.created_at)
    )
}

/// The RFC 3339 form identity files use (no milliseconds).
pub fn timestamp(ms: i64) -> String {
    format_ms(ms).replace(".000Z", "Z")
}

/// The repository root (access §4): `AGENT_MEMORY_ROOT`, else the nearest ancestor of the working
/// directory with a `.git` (a directory or a file, so worktrees work), else the working directory.
pub fn repo_root(env: &Env) -> PathBuf {
    if let Some(r) = env.var("AGENT_MEMORY_ROOT") {
        return PathBuf::from(r);
    }
    let mut dir: &Path = &env.cwd;
    loop {
        if dir.join(".git").exists() {
            return dir.to_path_buf();
        }
        match dir.parent() {
            Some(p) => dir = p,
            None => return env.cwd.clone(),
        }
    }
}

pub fn identity_dir(root: &Path) -> PathBuf {
    root.join(".agents").join("agent-memory")
}

pub fn identity_path(root: &Path, handle: &str) -> PathBuf {
    identity_dir(root).join(handle).join("agent-memory.json")
}

/// Every identity file of the repository: the handle, and the file or why it is unusable.
pub fn find_all(root: &Path) -> Vec<(String, Result<Identity, String>)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(identity_dir(root)) else {
        return out;
    };
    for e in entries.flatten() {
        let handle = e.file_name().to_string_lossy().into_owned();
        let file = e.path().join("agent-memory.json");
        if !file.is_file() {
            continue;
        }
        let parsed = match std::fs::metadata(&file) {
            Ok(m) if m.len() > MAX_FILE => Err("the file is larger than 64 KiB".to_string()),
            Ok(_) => std::fs::read_to_string(&file)
                .map_err(|e| e.to_string())
                .and_then(|t| parse(&t, &handle)),
            Err(e) => Err(e.to_string()),
        };
        out.push((handle, parsed.map_err(|e| format!("{}: {e}", file.display()))));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// A candidate of `ambiguous_agent`.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub handle: String,
    pub display_name: String,
    pub last_used: bool,
}

/// How the agent was found, for `whoami`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Flag,
    EnvAgent,
    OnlyIdentityFile,
    Key,
}

impl Source {
    pub fn describe(&self) -> &'static str {
        match self {
            Source::Flag => "the --agent flag",
            Source::EnvAgent => "AGENT_MEMORY_AGENT",
            Source::OnlyIdentityFile => "the only identity file in this repository",
            Source::Key => "a device key on this machine",
        }
    }
}

/// The agent a call is for.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub agent_id: String,
    /// The identity file, when the agent was found through one.
    pub identity: Option<Identity>,
    pub source: Source,
    /// Recorded as the last-used hint once the call has succeeded.
    pub explicit_handle: Option<String>,
}

#[derive(Debug, Clone)]
pub enum ResolveError {
    /// Several identity files and no choice (`ambiguous_agent`).
    Ambiguous(Vec<Candidate>),
    /// No identity file and no choice (`invalid_input`, field `agent`).
    NoIdentity,
    /// An explicit choice that matches nothing.
    Unknown(String),
    /// An identity file that cannot be used.
    Broken(String),
}

fn last_used_path(env: &Env) -> PathBuf {
    env.state_dir.join("last-used.json")
}

fn root_key(root: &Path) -> String {
    let d = ring::digest::digest(&ring::digest::SHA256, root.to_string_lossy().as_bytes());
    proof::hex(&d.as_ref()[..16])
}

fn last_used(env: &Env, root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(last_used_path(env)).ok()?;
    json::parse(&text).ok()?.get(&root_key(root))?.as_str().map(str::to_string)
}

/// Records the explicit choice as this repository's last-used handle (shown, never applied).
pub fn note_last_used(env: &Env, root: &Path, handle: &str) {
    let path = last_used_path(env);
    let mut entries: Vec<(String, String)> = Vec::new();
    if let Some(J::Obj(old)) = std::fs::read_to_string(&path).ok().and_then(|t| json::parse(&t).ok()) {
        entries = old
            .into_iter()
            .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string())))
            .collect();
    }
    let key = root_key(root);
    entries.retain(|(k, _)| *k != key);
    entries.push((key, handle.to_string()));
    if entries.len() > 200 {
        entries.remove(0);
    }
    let body: Vec<String> = entries.iter().map(|(k, v)| format!("{}: {}", quote(k), quote(v))).collect();
    if let Some(dir) = path.parent() {
        if agent_memory_platform::fs::ensure_private_dir(dir).is_err() {
            return;
        }
    }
    let _ = agent_memory_platform::fs::write_private_atomic(&path, format!("{{{}}}\n", body.join(", ")).as_bytes(), true);
}

/// The rules of access §4, in order: an explicit choice (flag, then `AGENT_MEMORY_AGENT`), then
/// the only identity file; several files and no choice is ambiguous. (A host-injected token is
/// rule 1 too; the caller handles it, since the token names the agent.)
pub fn resolve(env: &Env, flag: Option<&str>) -> Result<Resolved, ResolveError> {
    let root = repo_root(env);
    let all = find_all(&root);
    let explicit = flag
        .map(|f| (f, Source::Flag))
        .or_else(|| env.var("AGENT_MEMORY_AGENT").map(|a| (a, Source::EnvAgent)));
    if let Some((choice, source)) = explicit {
        // A handle resolves only through the repository's identity files.
        if let Some((handle, parsed)) = all.iter().find(|(h, _)| h == choice) {
            let id = parsed.clone().map_err(ResolveError::Broken)?;
            return Ok(Resolved {
                agent_id: id.agent_id.clone(),
                identity: Some(id),
                source,
                explicit_handle: Some(handle.clone()),
            });
        }
        // An agent id works anywhere the machine holds a credential for it.
        if let Some((_, parsed)) = all.iter().find(|(_, p)| p.as_ref().is_ok_and(|i| i.agent_id == choice)) {
            let id = parsed.clone().map_err(ResolveError::Broken)?;
            return Ok(Resolved {
                agent_id: id.agent_id.clone(),
                explicit_handle: Some(id.handle.clone()),
                identity: Some(id),
                source,
            });
        }
        if crate::keys::server_of_agent(env, choice).is_some() {
            return Ok(Resolved {
                agent_id: choice.to_string(),
                identity: None,
                source: Source::Key,
                explicit_handle: None,
            });
        }
        return Err(ResolveError::Unknown(choice.to_string()));
    }
    match all.len() {
        0 => Err(ResolveError::NoIdentity),
        1 => {
            let (_, parsed) = &all[0];
            let id = parsed.clone().map_err(ResolveError::Broken)?;
            Ok(Resolved {
                agent_id: id.agent_id.clone(),
                identity: Some(id),
                source: Source::OnlyIdentityFile,
                explicit_handle: None,
            })
        }
        _ => {
            let last = last_used(env, &root);
            Err(ResolveError::Ambiguous(
                all.into_iter()
                    .map(|(handle, parsed)| Candidate {
                        display_name: parsed.map(|i| i.display_name).unwrap_or_default(),
                        last_used: last.as_deref() == Some(handle.as_str()),
                        handle,
                    })
                    .collect(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Identity {
        Identity {
            handle: "backend".into(),
            agent_id: "agt_01je8q3v7w5x2y9z0a1b2c3d4e".into(),
            display_name: "Backend agent".into(),
            server_id: "srv_01je8p9k2m3n4p5q6r7s8t9v0w".into(),
            urls: vec!["unix:default".into(), "tls://127.0.0.1:7720".into()],
            pins: vec![format!("sha256:{}", "ab".repeat(32))],
            created_at: "2026-12-02T10:00:00Z".into(),
        }
    }

    #[test]
    fn the_file_round_trips_and_matches_the_spec_layout() {
        let text = to_text(&sample());
        assert!(text.starts_with("{\n  \"schema\": \"agent-memory/agent-identity/1\",\n  \"handle\": \"backend\""));
        assert_eq!(parse(&text, "backend").unwrap(), sample());
    }

    #[test]
    fn the_schema_is_strict_ac_1() {
        let good = to_text(&sample());
        assert!(parse(&good, "other").unwrap_err().contains("must equal the directory name"));
        for (needle, replacement, why) in [
            ("\"created_at\"", "\"token\": \"amt_x\", \"created_at\"", "unknown field"),
            ("agent-memory/agent-identity/1", "agent-memory/agent-identity/2", "newer"),
            ("\"handle\": \"backend\"", "\"handle\": \"Back End\"", "must match"),
            ("sha256:", "md5:", "tls_pins"),
            ("unix:default", "http://x", "must be unix"),
        ] {
            let bad = good.replacen(needle, replacement, 1);
            let e = parse(&bad, "backend").unwrap_err();
            assert!(e.contains(why), "{why}: {e}");
        }
        assert!(parse("[]", "backend").is_err());
        assert!(parse(&good.replace("\"server\": {", "\"server\": {\"password\": \"x\","), "backend").is_err());
    }

    #[test]
    fn handles_are_checked() {
        assert!(valid_handle("a") && valid_handle("backend-2") && valid_handle(&"a".repeat(32)));
        assert!(!valid_handle("") && !valid_handle("-a") && !valid_handle("A") && !valid_handle(&"a".repeat(33)) && !valid_handle("a_b"));
    }
}
