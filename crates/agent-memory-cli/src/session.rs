//! What a command needs before it can call: which agent (identity resolution), which server
//! (the identity file's URLs and pins, or the host's environment), and which credential (a host
//! token, the device key, or the admin key). Failures are the CLI's own errors, raised before any
//! call (`ambiguous_agent`, `forbidden`, no credential), with the fix in the hint.

use agent_memory_platform::signer::Signer;
use agent_memory_proto::proof::parse_pin;

use crate::client::Who;
use crate::env::Env;
use crate::identity::{self, Candidate, Identity, ResolveError, Resolved};
use crate::keys;
use crate::request::Globals;
use crate::transport::Target;

/// An error the CLI raises itself.
#[derive(Debug, Clone)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
    pub hint: String,
    pub field: Option<&'static str>,
    pub candidates: Vec<Candidate>,
    /// 1 refused or failed, 2 unusable.
    pub exit: i32,
}

impl Failure {
    pub fn new(code: &'static str, message: impl Into<String>, hint: impl Into<String>) -> Failure {
        Failure {
            code,
            message: message.into(),
            hint: hint.into(),
            field: None,
            candidates: vec![],
            exit: 1,
        }
    }
}

/// The credential, owned.
pub enum Cred {
    Anonymous,
    Host(String),
    Device { agent_id: String, device_id: String, key: Signer },
    Admin { credential_id: String, key: Signer },
}

impl Cred {
    pub fn as_who(&self) -> Who<'_> {
        match self {
            Cred::Anonymous => Who::Anonymous,
            Cred::Host(t) => Who::Host(t),
            Cred::Device { agent_id, device_id, key } => Who::Device { agent_id, device_id, key },
            Cred::Admin { credential_id, key } => Who::Admin { credential_id, key },
        }
    }
}

/// A resolved agent, server and credential.
pub struct Session {
    /// The agent the call is for (`meta.agent`); empty with a host token (the token's own).
    pub agent_id: String,
    pub resolved: Option<Resolved>,
    /// The server id the identity file or the host expects; empty when unknown.
    pub server_id: String,
    pub targets: Vec<Target>,
    pub cred: Cred,
}

/// A URL of an identity file or `AGENT_MEMORY_SERVER` as a target.
pub fn target_of(env: &Env, url: &str, pins: &[[u8; 32]]) -> Result<Target, String> {
    if url == "unix:default" {
        return Ok(Target::Unix(env.default_socket.clone()));
    }
    if let Some(path) = url.strip_prefix("unix:") {
        return Ok(Target::Unix(path.into()));
    }
    let rest = url
        .strip_prefix("tls://")
        .ok_or_else(|| format!("{url:?} is not unix:<path> or tls://host:port"))?;
    let (host, port) = rest.rsplit_once(':').ok_or_else(|| format!("{url:?} has no port"))?;
    let port: u16 = port.parse().map_err(|_| format!("{url:?} has a bad port"))?;
    Ok(Target::Tls {
        host: host.trim_matches(|c| c == '[' || c == ']').to_string(),
        port,
        pins: pins.to_vec(),
    })
}

fn parse_pins(list: &str) -> Vec<[u8; 32]> {
    list.split(',').filter_map(|p| parse_pin(p.trim())).collect()
}

/// The server a command line or the environment names, if any: (URL, pins, server id).
fn server_override(env: &Env, g: &Globals) -> Option<(String, Vec<[u8; 32]>, String)> {
    let url = g.server.clone().or_else(|| env.var("AGENT_MEMORY_SERVER").map(str::to_string))?;
    let pins = g
        .pin
        .as_deref()
        .or_else(|| env.var("AGENT_MEMORY_SERVER_PIN"))
        .map(parse_pins)
        .unwrap_or_default();
    let id = g
        .server_id
        .clone()
        .or_else(|| env.var("AGENT_MEMORY_SERVER_ID").map(str::to_string))
        .unwrap_or_default();
    Some((url, pins, id))
}

fn targets_of_identity(env: &Env, id: &Identity) -> Result<Vec<Target>, Failure> {
    let pins: Vec<[u8; 32]> = id.pins.iter().filter_map(|p| parse_pin(p)).collect();
    id.urls
        .iter()
        .map(|u| target_of(env, u, &pins).map_err(|e| Failure::new("invalid_input", e, "fix server.urls in the identity file")))
        .collect()
}

/// Whether strict host-token mode is active (`--strict-host-token` or
/// `AGENT_MEMORY_STRICT_HOST_TOKEN=1|true|yes`). In strict mode, the CLI fails closed unless both
/// a host token and an explicit server route (with TLS pin for `tls://`) are provided, and never
/// reads repository identity files or scans `.git`.
pub fn strict_host_token(env: &Env, g: &Globals) -> bool {
    g.strict_host_token
        || env
            .var("AGENT_MEMORY_STRICT_HOST_TOKEN")
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// The host-injected token: `--token-file`, `AGENT_MEMORY_TOKEN_FILE`, or `AGENT_MEMORY_TOKEN`.
/// File-backed tokens are read on every call so a host's rotation is picked up immediately.
pub fn host_token_for(env: &Env, g: &Globals) -> Result<Option<String>, Failure> {
    if let Some(path) = g.token_file.as_deref().or_else(|| env.var("AGENT_MEMORY_TOKEN_FILE")) {
        let label = if g.token_file.is_some() {
            "--token-file"
        } else {
            "AGENT_MEMORY_TOKEN_FILE"
        };
        let text = std::fs::read_to_string(path).map_err(|e| {
            Failure::new(
                "unauthenticated",
                format!("{label} {path}: {e}"),
                "the host writes and rotates this file before the token expires",
            )
        })?;
        let t = text.trim().to_string();
        if t.is_empty() {
            return Err(Failure::new(
                "unauthenticated",
                format!("{label} {path} is empty"),
                "write a valid access token to the token file before invoking agent-memory",
            ));
        }
        return Ok(Some(t));
    }
    Ok(env.var("AGENT_MEMORY_TOKEN").map(str::to_string))
}

/// The host-injected token from the environment alone (`AGENT_MEMORY_TOKEN_FILE` or
/// `AGENT_MEMORY_TOKEN`).
pub fn host_token(env: &Env) -> Result<Option<String>, Failure> {
    host_token_for(env, &Globals::default())
}

fn resolve_failure(e: ResolveError, g: &Globals) -> Failure {
    match e {
        ResolveError::Ambiguous(candidates) => Failure {
            code: "ambiguous_agent",
            message: format!("{} agents in this repository; say which one you are", candidates.len()),
            hint: "ask the user which agent you are, then: agent-memory --agent <handle> recall ...".into(),
            field: Some("agent"),
            candidates,
            exit: 2,
        },
        ResolveError::NoIdentity => Failure {
            code: "invalid_input",
            message: "no agent identity file in this repository, and no agent was named".into(),
            hint: "run: agent-memory init <handle>, or ask the user which agent you are".into(),
            field: Some("agent"),
            candidates: vec![],
            exit: 1,
        },
        ResolveError::Unknown(choice) => Failure {
            code: "invalid_input",
            message: format!(
                "no agent {choice:?}: it is not a handle of this repository's identity files, and this machine holds no key for it"
            ),
            hint: "run: agent-memory init <handle>, or login with the identity file".into(),
            field: Some("agent"),
            candidates: vec![],
            exit: 1,
        },
        ResolveError::Broken(why) => {
            let _ = g;
            Failure::new("invalid_input", why, "fix or remove the identity file")
        }
    }
}

/// Session for an agent verb: the agent (or the host's token) and its credential.
pub fn agent_session(env: &Env, g: &Globals) -> Result<Session, Failure> {
    let strict = strict_host_token(env, g);
    let over = server_override(env, g);
    let configured_id = g
        .server_id
        .as_deref()
        .or_else(|| env.var("AGENT_MEMORY_SERVER_ID"))
        .filter(|id| !id.trim().is_empty());
    let token = host_token_for(env, g)?;
    if strict && token.is_none() {
        return Err(Failure::new(
            "unauthenticated",
            "strict host-token mode requires a host token",
            "pass --token-file <path> or set AGENT_MEMORY_TOKEN_FILE / AGENT_MEMORY_TOKEN",
        ));
    }
    if let Some(token) = token {
        // A host token wins (access §4): it is bound to one agent, which names itself.
        let own = env.var("AGENT_MEMORY_AGENT");
        if let (Some(flag), Some(own)) = (g.agent.as_deref(), own) {
            if flag != own {
                return Err(Failure::new(
                    "forbidden",
                    format!("this token belongs to {own}, not {flag}"),
                    "an injected token is bound to one agent; drop --agent or use the token of that agent",
                ));
            }
        }
        if strict {
            let Some((url, pins, _)) = over else {
                let mut f = Failure::new(
                    "invalid_input",
                    "strict host-token mode requires an explicit server endpoint",
                    "pass --server <url> or set AGENT_MEMORY_SERVER",
                );
                f.exit = 2;
                return Err(f);
            };
            let target =
                target_of(env, &url, &pins).map_err(|e| Failure::new("invalid_input", e, "check --server / AGENT_MEMORY_SERVER"))?;
            if matches!(&target, Target::Tls { pins, .. } if pins.is_empty()) {
                let mut f = Failure::new(
                    "invalid_input",
                    "strict host-token mode requires a TLS pin for tls:// endpoints",
                    "pass --pin sha256:<hex> or set AGENT_MEMORY_SERVER_PIN",
                );
                f.exit = 2;
                return Err(f);
            }
            return Ok(Session {
                agent_id: g
                    .agent
                    .as_deref()
                    .or_else(|| own.filter(|a| identity::safe_id(a)))
                    .unwrap_or_default()
                    .to_string(),
                resolved: None,
                server_id: configured_id.unwrap_or_default().to_string(),
                targets: vec![target],
                cred: Cred::Host(token),
            });
        }
        // When an explicit server endpoint is supplied, never read repo identity files from cwd
        // (prevents an untrusted worktree from hijacking server.urls or conflicting server_id).
        let identity = if over.is_some() {
            None
        } else {
            identity::resolve(env, g.agent.as_deref()).ok().and_then(|r| r.identity)
        };
        let id = agent_server_id(configured_id, identity.as_ref())?;
        let (urls, pins) = match (over, identity) {
            (Some((url, pins, _)), _) => (vec![url], pins),
            (None, Some(i)) => (i.urls, i.pins.iter().filter_map(|p| parse_pin(p)).collect()),
            (None, None) => (vec!["unix:default".into()], vec![]),
        };
        let targets = urls
            .iter()
            .map(|u| target_of(env, u, &pins).map_err(|e| Failure::new("invalid_input", e, "check AGENT_MEMORY_SERVER")))
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(Session {
            // A host can give the token's agent ID explicitly (any valid AM-ADR-79 id).
            // With no ID, the server resolves it directly from the token.
            agent_id: g
                .agent
                .as_deref()
                .or_else(|| own.filter(|a| identity::safe_id(a)))
                .unwrap_or_default()
                .to_string(),
            resolved: None,
            server_id: id,
            targets,
            cred: Cred::Host(token),
        });
    }
    let resolved = identity::resolve(env, g.agent.as_deref()).map_err(|e| resolve_failure(e, g))?;
    let mut server_id = agent_server_id(configured_id, resolved.identity.as_ref())?;
    let targets = match (&resolved.identity, over) {
        (_, Some((url, pins, _))) => {
            vec![target_of(env, &url, &pins).map_err(|e| Failure::new("invalid_input", e, "check --server"))?]
        }
        (Some(i), None) => targets_of_identity(env, i)?,
        (None, None) => {
            if server_id.is_empty() {
                server_id = keys::server_of_agent(env, &resolved.agent_id).unwrap_or_default();
            }
            vec![Target::Unix(env.default_socket.clone())]
        }
    };
    let device = keys::load_device(env, &server_id, &resolved.agent_id).map_err(|e| {
        Failure::new(
            "unauthenticated",
            e,
            "fix the key file or run: agent-memory logout; agent-memory login",
        )
    })?;
    let Some(device) = device else {
        return Err(Failure::new(
            "unauthenticated",
            format!("this machine has no credential for agent {}", resolved.agent_id),
            "run: agent-memory login",
        ));
    };
    Ok(Session {
        agent_id: resolved.agent_id.clone(),
        resolved: Some(resolved.clone()),
        server_id,
        targets,
        cred: Cred::Device {
            agent_id: resolved.agent_id,
            device_id: device.device_id,
            key: device.key,
        },
    })
}

fn agent_server_id(configured: Option<&str>, identity: Option<&Identity>) -> Result<String, Failure> {
    let saved = identity.map(|i| i.server_id.as_str()).filter(|id| !id.is_empty());
    if let (Some(configured), Some(saved)) = (configured, saved) {
        if configured != saved {
            return Err(Failure::new(
                "wrong_server",
                "the configured server ID conflicts with the agent identity file",
                "select the server ID from the agent identity file, or use that server's own agent identity",
            ));
        }
    }
    Ok(configured.or(saved).unwrap_or_default().to_string())
}

/// Session for an admin operation: the admin key of this machine. The agent (for store-scoped
/// operations) is the `--agent` choice, resolved to an id when it is a handle.
pub fn admin_session(env: &Env, g: &Globals) -> Result<Session, Failure> {
    let over = server_override(env, g);
    let mut agent_id = String::new();
    let mut identity_server: Option<Identity> = None;
    let mut resolved = None;
    if let Some(choice) = g.agent.as_deref().or_else(|| env.var("AGENT_MEMORY_AGENT")) {
        match identity::resolve(env, Some(choice)) {
            Ok(r) => {
                agent_id = r.agent_id.clone();
                identity_server = r.identity.clone();
                resolved = Some(r);
            }
            // An admin may name any agent id.
            Err(ResolveError::Unknown(_)) => agent_id = choice.to_string(),
            Err(e) => return Err(resolve_failure(e, g)),
        }
    } else if let Ok(r) = identity::resolve(env, None) {
        identity_server = r.identity;
    }
    let (server_id, targets) = match (over, &identity_server) {
        (Some((url, pins, id)), i) => {
            let targets = vec![target_of(env, &url, &pins).map_err(|e| Failure::new("invalid_input", e, "check --server"))?];
            let id = if !id.is_empty() {
                id
            } else if let Some(i) = i {
                i.server_id.clone()
            } else {
                // `AGENT_MEMORY_SERVER` without `AGENT_MEMORY_SERVER_ID`: the server says who it is
                // on the pinned connection (a proof is bound to the server's id); the variable
                // stays an override.
                learn_server_id(env, &targets)?
            };
            (id, targets)
        }
        (None, Some(i)) => (i.server_id.clone(), targets_of_identity(env, i)?),
        (None, None) => {
            // The only server this machine holds an admin key for.
            let servers: Vec<String> = std::fs::read_dir(env.config_dir.join("keys"))
                .map(|d| {
                    d.flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .filter(|n| n.starts_with("srv_"))
                        .collect()
                })
                .unwrap_or_default();
            let with_admin: Vec<&String> = servers
                .iter()
                .filter(|s| keys::admin_key(env, s).ok().flatten().is_some())
                .collect();
            match with_admin.as_slice() {
                [only] => ((*only).clone(), vec![Target::Unix(env.default_socket.clone())]),
                _ => (String::new(), vec![Target::Unix(env.default_socket.clone())]),
            }
        }
    };
    let Some((credential_id, key)) =
        keys::admin_key(env, &server_id).map_err(|e| Failure::new("unauthenticated", e, "fix the admin key file"))?
    else {
        return Err(Failure::new(
            "forbidden",
            "this machine holds no admin credential for the server",
            "admin operations need an admin key: the owner's key is created by `agent-memoryd init` in the user's configuration directory, a host holds a service admin key",
        ));
    };
    Ok(Session {
        agent_id,
        resolved,
        server_id,
        targets,
        cred: Cred::Admin { credential_id, key },
    })
}

/// The id of the server at `targets`, from an anonymous `whoami` on the (pinned) connection: the
/// first contact needs no credential, and the id comes back in the server's `HelloOk`.
pub fn learn_server_id(env: &Env, targets: &[Target]) -> Result<String, Failure> {
    use agent_memory_proto::v1::Render;
    let anon = crate::client::Route {
        env,
        server_id: "",
        targets,
        timeout: crate::commands::CALL_TIMEOUT,
    };
    let method = crate::tables::by_cli("whoami").map(crate::tables::Op::path).unwrap_or_default();
    let req = crate::request::encode_request(&crate::agent_admin::meta("", Render::None), &[]);
    let reply = crate::client::call(&anon, &crate::client::Who::Anonymous, &method, &req, None).map_err(crate::account::call_failure)?;
    Ok(reply.server_id().to_string())
}

/// Session for an operation that needs no credential (`hello`, `schema`, enrollment).
pub fn anonymous_session(env: &Env, g: &Globals) -> Result<Session, Failure> {
    let over = server_override(env, g);
    let (server_id, targets) = match over {
        Some((url, pins, id)) => (
            id,
            vec![target_of(env, &url, &pins).map_err(|e| Failure::new("invalid_input", e, "check --server"))?],
        ),
        None => match identity::resolve(env, g.agent.as_deref()) {
            Ok(Resolved { identity: Some(i), .. }) => (i.server_id.clone(), targets_of_identity(env, &i)?),
            _ => (String::new(), vec![Target::Unix(env.default_socket.clone())]),
        },
    };
    Ok(Session {
        agent_id: String::new(),
        resolved: None,
        server_id,
        targets,
        cred: Cred::Anonymous,
    })
}
