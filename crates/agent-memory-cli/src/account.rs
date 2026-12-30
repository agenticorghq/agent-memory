//! `init`, `whoami`, `login`, `logout` (access §5) and the spool commands: the commands that are
//! not one operation call. `init` and `login` enroll this machine's device key (device code; the
//! owner admin key, when this machine holds it, approves its own request, access §6.3); `whoami`
//! asks the server to confirm the credential; `logout` revokes and forgets it; `spool` shows and
//! replays the writes that waited for the server.

use std::time::{Duration, Instant};

use agent_memory_proto::proof;
use agent_memory_proto::time::timestamp_ms;
use agent_memory_proto::v1::{self, ErrorCode, KeyProtection, Render};
use prost::Message;

use crate::client::{self, CallError};
use crate::commands::{print_failure, route, usage_error, with_env_defaults};
use crate::env::{Env, Io};
use crate::identity::{self, Identity};
use crate::keys;
use crate::request::{self, MetaParts, Usage};
use crate::session::{self, Cred, Failure, Session};
use crate::spool::{self, Record, Spool};
use crate::tables::by_cli;

/// One call with typed input, the reply as the server sent it (`render: none`).
pub(crate) fn call_reply<I: Message>(
    env: &Env,
    s: &Session,
    g: &request::Globals,
    method: &str,
    input: &I,
) -> Result<client::Reply, CallError> {
    let meta = MetaParts {
        thread: Default::default(),
        agent: &s.agent_id,
        render: Render::None,
        idempotency_key: None,
        session: None,
        parent_session: None,
        subagent: None,
        model: None,
        trajectory: None,
        workspace: None,
        dry_run: false,
        deadline_ms: None,
        act_as: None,
        content_trust: None,
    };
    let req = request::encode_request(&meta, &input.encode_to_vec());
    client::call(&route(env, s, g), &s.cred.as_who(), method, &req, None)
}

/// An operation call with typed input and output (`render: none`).
pub(crate) fn typed_call<I: Message, O: Message + Default>(
    env: &Env,
    s: &Session,
    g: &request::Globals,
    method: &str,
    input: &I,
) -> Result<Result<O, v1::Error>, CallError> {
    let reply = call_reply(env, s, g, method, input)?;
    let raw =
        RawResp::decode(reply.result.response.as_slice()).map_err(|e| CallError::Protocol(format!("the response does not decode: {e}")))?;
    if let Some(e) = raw.error {
        return Ok(Err(e));
    }
    let data =
        O::decode(raw.data.unwrap_or_default().as_slice()).map_err(|e| CallError::Protocol(format!("the output does not decode: {e}")))?;
    Ok(Ok(data))
}

/// Any `XResponse` with its data left encoded.
#[derive(Clone, PartialEq, Message)]
pub(crate) struct RawResp {
    #[prost(message, optional, tag = "2")]
    pub(crate) error: Option<v1::Error>,
    #[prost(bytes = "vec", optional, tag = "3")]
    pub(crate) data: Option<Vec<u8>>,
}

pub(crate) fn error_failure(e: &v1::Error) -> Failure {
    let code = match ErrorCode::try_from(e.code) {
        Ok(ErrorCode::Unauthenticated) => "unauthenticated",
        Ok(ErrorCode::Forbidden) => "forbidden",
        Ok(ErrorCode::NotFound) => "not_found",
        Ok(ErrorCode::Conflict) => "conflict",
        Ok(ErrorCode::InvalidInput) => "invalid_input",
        Ok(ErrorCode::Unsupported) => "unsupported",
        Ok(ErrorCode::Busy) => "busy",
        Ok(ErrorCode::Unavailable) => "unavailable",
        _ => "internal",
    };
    Failure::new(code, e.message.clone(), e.hint.clone())
}

pub(crate) fn call_failure(e: CallError) -> Failure {
    match e {
        CallError::Offline(m) => Failure::new(
            "unavailable",
            format!("the memory server is offline ({m})"),
            "start it: agent-memoryd serve (or the host's or operator's restart)",
        ),
        CallError::WrongServer(m) => Failure::new(
            "wrong_server",
            m,
            "the server's id or key does not match the identity file or the injected pin",
        ),
        CallError::Protocol(m) => Failure::new("unavailable", m, "retry; if it persists, check the server"),
    }
}

pub(crate) fn platform() -> &'static str {
    std::env::consts::OS
}

pub(crate) fn device_name(env: &Env) -> String {
    env.var("HOSTNAME")
        .map(str::to_string)
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|h| h.trim().to_string()))
        .filter(|h| !h.is_empty() && h.len() <= 48)
        .unwrap_or_else(|| "this machine".into())
}

fn first_positional(p: &request::Parsed) -> Option<&str> {
    p.positionals.first().map(String::as_str)
}

/// `agent-memory init <handle> [--name <display name>] [--server <url>]`.
pub fn init(env: &Env, io: &mut Io, args: &[String]) -> i32 {
    let mut parsed = match request::parse(None, 1, args) {
        Ok(p) => p,
        Err(Usage(m)) => return usage_error(io, &m),
    };
    with_env_defaults(env, &mut parsed.globals);
    let g = parsed.globals.clone();
    let Some(handle) = first_positional(&parsed).map(str::to_string) else {
        return usage_error(io, "init needs a handle: agent-memory init <handle>");
    };
    if !identity::valid_handle(&handle) {
        return usage_error(io, &format!("handle {handle:?} must match [a-z0-9][a-z0-9-]{{0,31}}"));
    }
    if parsed.positionals.len() > 1 {
        return usage_error(io, "init takes one handle");
    }
    let root = identity::repo_root(env);
    let path = identity::identity_path(&root, &handle);
    if path.exists() {
        return print_failure(
            io,
            g.json,
            &Failure::new(
                "conflict",
                format!("{} already exists", path.display()),
                "choose another handle, or run: agent-memory login",
            ),
        );
    }
    // The server: --server, else another identity file's server, else the local one.
    let existing = identity::find_all(&root).into_iter().find_map(|(_, p)| p.ok());
    let mut anonymous = match session::anonymous_session(env, &g) {
        Ok(s) => s,
        Err(f) => return print_failure(io, g.json, &f),
    };
    if g.server.is_none() && env.var("AGENT_MEMORY_SERVER").is_none() {
        if let Some(i) = &existing {
            let pins: Vec<[u8; 32]> = i.pins.iter().filter_map(|p| proof::parse_pin(p)).collect();
            let targets: Result<Vec<_>, String> = i.urls.iter().map(|u| session::target_of(env, u, &pins)).collect();
            match targets {
                Ok(t) => {
                    anonymous.targets = t;
                    anonymous.server_id = i.server_id.clone();
                }
                Err(e) => return print_failure(io, g.json, &Failure::new("invalid_input", e, "fix the other identity file")),
            }
        }
    }
    let display_name = g.name.clone().unwrap_or_else(|| handle.clone());
    let tag = crate::util::ulid(env.now_ms());
    let (pending, _) = match keys::create_pending(env, &tag) {
        Ok(p) => p,
        Err(e) => return print_failure(io, g.json, &Failure::new("internal", e, "")),
    };
    let key = match agent_memory_platform::signer::load(&pending) {
        Ok(k) => k,
        Err(e) => return print_failure(io, g.json, &Failure::new("internal", e.to_string(), "")),
    };
    let target = v1::enroll_start_input::Target::Create(v1::EnrollCreate {
        handle: handle.clone(),
        display_name: display_name.clone(),
    });
    let (server_id, device_id, issued) = match crate::enroll::enroll(env, io, &anonymous, &g, &key, target, g.no_wait) {
        Ok(r) => r,
        Err(f) => {
            let _ = std::fs::remove_file(&pending);
            return print_failure(io, g.json, &f);
        }
    };
    let server_ref = issued.server.clone().unwrap_or_default();
    let identity = Identity {
        handle: handle.clone(),
        agent_id: issued.agent_id.clone(),
        display_name,
        server_id: if server_ref.id.is_empty() {
            server_id.clone()
        } else {
            server_ref.id.clone()
        },
        urls: server_ref.urls.clone(),
        pins: server_ref.tls_pins.clone(),
        created_at: identity::timestamp(issued.created_at.as_ref().map_or_else(|| env.now_ms(), timestamp_ms)),
    };
    if let Err(e) = keys::install(env, &pending, &identity.server_id, &identity.agent_id, &device_id) {
        return print_failure(io, g.json, &Failure::new("internal", e, ""));
    }
    let dir = path.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
    let write = std::fs::create_dir_all(&dir).and_then(|()| {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        f.write_all(identity::to_text(&identity).as_bytes())
    });
    if let Err(e) = write {
        return print_failure(
            io,
            g.json,
            &Failure::new(
                "internal",
                format!("{}: {e}", path.display()),
                "the agent exists on the server; write the file by hand or run init with another handle",
            ),
        );
    }
    if g.json {
        io.say(&format!(
            "{{\"ok\":true,\"data\":{{\"handle\":{},\"agent_id\":{},\"server_id\":{},\"device_id\":{},\"file\":{}}},\"meta\":{{}},\"error\":null}}\n",
            crate::json::quote(&identity.handle),
            crate::json::quote(&identity.agent_id),
            crate::json::quote(&identity.server_id),
            crate::json::quote(&device_id),
            crate::json::quote(&path.to_string_lossy())
        ));
        return 0;
    }
    let rel = path.strip_prefix(&root).unwrap_or(&path).display().to_string();
    io.say(&format!(
        "ok agent {handle} ({}) on {}\nwrote {rel}  (commit it; it holds no secrets)\nadd this line to the agent's instructions:\n  Your long-term memory is agent-memory: run `agent-memory primer`, then remember and recall as it says.\noptional: agent-memoryd setup --harness claude-code|codex installs the capture hooks\n",
        identity.agent_id, identity.server_id
    ));
    0
}

/// Whether the server refuses the enrolled device: it answers `unauthenticated` to the device's
/// key proof because the device was revoked (or is unknown to it). An unreachable server, or any
/// other answer, is not a refusal.
fn device_refused(env: &Env, base: &Session, g: &request::Globals, agent_id: &str, d: keys::DeviceKey) -> bool {
    let s = Session {
        agent_id: agent_id.to_string(),
        resolved: None,
        server_id: base.server_id.clone(),
        targets: base.targets.clone(),
        cred: Cred::Device {
            agent_id: agent_id.to_string(),
            device_id: d.device_id,
            key: d.key,
        },
    };
    let method = by_cli("whoami").map(|o| o.path()).unwrap_or_default();
    match call_reply(env, &s, g, &method, &v1::WhoamiInput {}) {
        // The server's refusal of the key proof is on the connection's `HelloOk`: "the credential
        // has been revoked", or "no such credential" for a device it does not know. A proof
        // refused for another reason (a clock outside the window, a bad signature) is not this.
        Ok(reply) => reply.hello_ok.error.as_ref().is_some_and(|e| {
            e.code == ErrorCode::Unauthenticated as i32 && (e.message.contains("revoked") || e.message.contains("no such credential"))
        }),
        Err(_) => false,
    }
}

/// `agent-memory login [--agent <handle>] [--no-wait]`.
pub fn login(env: &Env, io: &mut Io, args: &[String]) -> i32 {
    let mut parsed = match request::parse(None, 1, args) {
        Ok(p) => p,
        Err(Usage(m)) => return usage_error(io, &m),
    };
    with_env_defaults(env, &mut parsed.globals);
    let g = parsed.globals.clone();
    let resolved = match identity::resolve(env, g.agent.as_deref()) {
        Ok(r) => r,
        Err(e) => return print_failure(io, g.json, &resolve_failure(e)),
    };
    let Some(identity) = resolved.identity.clone() else {
        return print_failure(
            io,
            g.json,
            &Failure::new(
                "invalid_input",
                "login needs the agent's identity file in this repository",
                "run: agent-memory init <handle>",
            ),
        );
    };
    let device = keys::load_device(env, &identity.server_id, &identity.agent_id);
    let mut anonymous = match session::anonymous_session(env, &g) {
        Ok(s) => s,
        Err(f) => return print_failure(io, g.json, &f),
    };
    // The identity file's server, unless the command line names another.
    if g.server.is_none() && env.var("AGENT_MEMORY_SERVER").is_none() {
        let pins: Vec<[u8; 32]> = identity.pins.iter().filter_map(|p| proof::parse_pin(p)).collect();
        match identity
            .urls
            .iter()
            .map(|u| session::target_of(env, u, &pins))
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(t) => {
                anonymous.targets = t;
                anonymous.server_id = identity.server_id.clone();
            }
            Err(e) => {
                return print_failure(
                    io,
                    g.json,
                    &Failure::new("invalid_input", e, "fix server.urls in the identity file"),
                )
            }
        }
    }
    if let Ok(Some(d)) = device {
        // The device may have been revoked since: ask the server with the device's own key.
        // Only its refusal clears the local files; an unreachable server leaves them alone.
        let device_id = d.device_id.clone();
        if !device_refused(env, &anonymous, &g, &identity.agent_id, d) {
            io.say(&format!("ok already logged in as {} (device {device_id})\n", identity.handle));
            return 0;
        }
        if let Err(e) = keys::delete_device(env, &identity.server_id, &identity.agent_id) {
            return print_failure(io, g.json, &Failure::new("internal", e, ""));
        }
        keys::cache_remove(env, &identity.server_id, &identity.agent_id);
        if !g.json {
            io.warn("note: the server no longer accepts this device (revoked); its local key was removed and this machine enrolls again\n");
        }
    }
    let key_path = keys::key_path(env, &identity.server_id, &identity.agent_id);
    // A key without a device id is an enrollment that was never approved: reuse it.
    if !key_path.exists() {
        if let Err(e) = keys::create_key(env, &key_path) {
            return print_failure(io, g.json, &Failure::new("internal", e, ""));
        }
    }
    let key = match agent_memory_platform::signer::load(&key_path) {
        Ok(k) => k,
        Err(e) => {
            return print_failure(
                io,
                g.json,
                &Failure::new(
                    "internal",
                    format!("{}: {e}", key_path.display()),
                    "run: agent-memory logout; agent-memory login",
                ),
            )
        }
    };
    let target = v1::enroll_start_input::Target::AgentId(identity.agent_id.clone());
    match crate::enroll::enroll(env, io, &anonymous, &g, &key, target, g.no_wait) {
        Ok((server_id, device_id, issued)) => {
            if !issued.agent_id.is_empty() && issued.agent_id != identity.agent_id {
                return print_failure(
                    io,
                    g.json,
                    &Failure::new("wrong_server", "the server enrolled another agent than the identity file names", ""),
                );
            }
            if !server_id.is_empty() && server_id != identity.server_id {
                return print_failure(
                    io,
                    g.json,
                    &Failure::new(
                        "wrong_server",
                        format!("the server is {server_id}, the identity file says {}", identity.server_id),
                        "",
                    ),
                );
            }
            let dp = keys::device_path(env, &identity.server_id, &identity.agent_id);
            if let Err(e) = agent_memory_platform::fs::write_private_atomic(&dp, format!("{device_id}\n").as_bytes(), true) {
                return print_failure(io, g.json, &Failure::new("internal", e.to_string(), ""));
            }
            io.say(&format!("ok logged in as {} (device {device_id})\n", identity.handle));
            0
        }
        Err(f) => print_failure(io, g.json, &f),
    }
}

fn resolve_failure(e: identity::ResolveError) -> Failure {
    // The same mapping the calls use, through a throwaway session lookup.
    match e {
        identity::ResolveError::Ambiguous(candidates) => Failure {
            code: "ambiguous_agent",
            message: format!("{} agents in this repository; say which one you are", candidates.len()),
            hint: "ask the user which agent you are, then: agent-memory --agent <handle> login".into(),
            field: Some("agent"),
            candidates,
            exit: 2,
        },
        identity::ResolveError::NoIdentity => Failure::new(
            "invalid_input",
            "no agent identity file in this repository",
            "run: agent-memory init <handle>",
        ),
        identity::ResolveError::Unknown(c) => Failure::new(
            "invalid_input",
            format!("no agent {c:?} in this repository"),
            "run: agent-memory init <handle>",
        ),
        identity::ResolveError::Broken(w) => Failure::new("invalid_input", w, "fix or remove the identity file"),
    }
}

/// `agent-memory logout [--agent <handle>] [--all]`.
pub fn logout(env: &Env, io: &mut Io, args: &[String]) -> i32 {
    let mut parsed = match request::parse(None, 1, args) {
        Ok(p) => p,
        Err(Usage(m)) => return usage_error(io, &m),
    };
    with_env_defaults(env, &mut parsed.globals);
    let g = parsed.globals.clone();
    let root = identity::repo_root(env);
    let mut targets: Vec<(String, String)> = Vec::new();
    if g.all {
        targets = keys::all_devices(env);
    } else {
        match identity::resolve(env, g.agent.as_deref()) {
            Ok(r) => {
                let server = r
                    .identity
                    .as_ref()
                    .map(|i| i.server_id.clone())
                    .or_else(|| keys::server_of_agent(env, &r.agent_id))
                    .unwrap_or_default();
                targets.push((server, r.agent_id));
            }
            Err(e) => return print_failure(io, g.json, &resolve_failure(e)),
        }
    }
    if targets.is_empty() {
        io.say("ok nothing to log out of\n");
        return 0;
    }
    let all_files = identity::find_all(&root);
    let mut unreachable = false;
    for (server_id, agent_id) in &targets {
        // Revoke on the server when it can be reached; delete locally either way.
        let identity = all_files
            .iter()
            .find_map(|(_, p)| p.as_ref().ok().filter(|i| i.agent_id == *agent_id));
        if let (Ok(Some(d)), Some(i)) = (keys::load_device(env, server_id, agent_id), identity) {
            let pins: Vec<[u8; 32]> = i.pins.iter().filter_map(|p| proof::parse_pin(p)).collect();
            let targets_list: Vec<_> = i.urls.iter().filter_map(|u| session::target_of(env, u, &pins).ok()).collect();
            let s = Session {
                agent_id: agent_id.clone(),
                resolved: None,
                server_id: server_id.clone(),
                targets: targets_list,
                cred: Cred::Device {
                    agent_id: agent_id.clone(),
                    device_id: d.device_id.clone(),
                    key: d.key,
                },
            };
            let method = by_cli("logout").map(|o| o.path()).unwrap_or_default();
            let r: Result<Result<v1::LogoutOutput, v1::Error>, CallError> = typed_call(env, &s, &g, &method, &v1::LogoutInput {});
            if matches!(r, Err(CallError::Offline(_)) | Err(CallError::Protocol(_))) {
                unreachable = true;
            }
        } else {
            unreachable = true;
        }
        if let Err(e) = keys::delete_device(env, server_id, agent_id) {
            return print_failure(io, g.json, &Failure::new("internal", e, ""));
        }
        keys::cache_remove(env, server_id, agent_id);
    }
    let note = if unreachable {
        " (the server was not reached: the admin can revoke the device later)"
    } else {
        ""
    };
    io.say(&format!(
        "ok logged out of {} agent(s); the local key and cached tokens are deleted{note}\n",
        targets.len()
    ));
    0
}

/// `agent-memory whoami [--agent <handle>] [--format json]`.
pub fn whoami(env: &Env, io: &mut Io, args: &[String]) -> i32 {
    let mut parsed = match request::parse(by_cli("whoami"), 1, args) {
        Ok(p) => p,
        Err(Usage(m)) => return usage_error(io, &m),
    };
    with_env_defaults(env, &mut parsed.globals);
    let g = parsed.globals.clone();
    let s = match session::agent_session(env, &g) {
        Ok(s) => s,
        Err(f) => return print_failure(io, g.json, &f),
    };
    let method = by_cli("whoami").map(|o| o.path()).unwrap_or_default();
    let out: v1::WhoamiOutput = match typed_call(env, &s, &g, &method, &v1::WhoamiInput {}) {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => return print_failure(io, g.json, &error_failure(&e)),
        Err(e) => return print_failure(io, g.json, &call_failure(e)),
    };
    let identity = s.resolved.as_ref().and_then(|r| r.identity.clone());
    let from = s.resolved.as_ref().map_or("a host-injected token", |r| r.source.describe());
    let minutes = out
        .token_expires_at
        .as_ref()
        .map(|t| (timestamp_ms(t) - env.now_ms()).max(0) / 60_000);
    let url = s.targets.first().map_or(String::new(), |t| t.describe());
    let pin = if matches!(s.targets.first(), Some(crate::transport::Target::Tls { .. })) {
        " (pin ok)"
    } else {
        ""
    };
    let protection = match KeyProtection::try_from(out.protection) {
        Ok(KeyProtection::File) => "the 0600 key file",
        Ok(KeyProtection::Tpm) => "the TPM",
        Ok(KeyProtection::Keychain) => "the login Keychain",
        _ => "a host token",
    };
    if g.json {
        io.say(&format!(
            "{{\"ok\":true,\"data\":{{\"agent_id\":{},\"handle\":{},\"role\":{},\"credential_id\":{},\"server_id\":{},\"from\":{}}},\"meta\":{{}},\"error\":null}}\n",
            crate::json::quote(out.agent_id.as_deref().unwrap_or("")),
            crate::json::quote(identity.as_ref().map_or("", |i| i.handle.as_str())),
            crate::json::quote(if out.role == v1::Role::Admin as i32 { "admin" } else { "agent" }),
            crate::json::quote(&out.credential_id),
            crate::json::quote(&out.server_id),
            crate::json::quote(from)
        ));
        return 0;
    }
    let agent = out.agent_id.clone().unwrap_or_default();
    let short: String = agent.chars().take(14).collect();
    let name = identity.as_ref().map_or(String::new(), |i| format!(" \"{}\"", i.display_name));
    let handle = identity.as_ref().map_or(String::new(), |i| i.handle.clone());
    io.say(&format!("{handle} ({short}…){name}   from: {from}\n"));
    io.say(&format!("server  {} {url}{pin}\n", out.server_id));
    let valid = minutes.map_or(String::new(), |m| format!("; token valid {m} min"));
    io.say(&format!("device  {} on this machine, {protection}{valid}\n", out.credential_id));
    io.say(&format!(
        "role    {}\n",
        if out.role == v1::Role::Admin as i32 { "admin" } else { "agent" }
    ));
    0
}

/// `agent-memory spool list|flush`.
pub fn spool(env: &Env, io: &mut Io, args: &[String]) -> i32 {
    let mut parsed = match request::parse(None, 1, args) {
        Ok(p) => p,
        Err(Usage(m)) => return usage_error(io, &m),
    };
    with_env_defaults(env, &mut parsed.globals);
    let g = parsed.globals.clone();
    let sp = Spool::open(env);
    match first_positional(&parsed) {
        Some("list") => {
            let records = sp.list();
            if records.is_empty() {
                io.say(&format!("spool empty ({} rejected)\n", sp.rejected_count()));
                return 0;
            }
            let session = session::agent_session(env, &g).ok();
            let digest = session.as_ref().and_then(|s| spool::credential_digest(&s.cred));
            let now = env.now_ms();
            let mut blocked = false;
            for r in &records {
                let op = crate::tables::by_method(&r.call.method).map_or("?", |o| o.cli);
                let at = r.created_ms().map_or_else(String::new, agent_memory_proto::time::format_ms);
                let reason = r.replay_time(now).err().or_else(|| {
                    session
                        .as_ref()
                        .ok_or("the current agent session is unavailable")
                        .and_then(|s| r.check_scope(s, digest.as_ref()))
                        .err()
                });
                let status = reason.map_or_else(String::new, |why| {
                    blocked = true;
                    format!("  blocked: {why}")
                });
                io.say(&format!("sp-{}  {op}  {}  {at}{status}\n", r.id, r.call.agent));
            }
            if blocked {
                io.say(SPOOL_RECOVERY);
            }
            0
        }
        Some("flush") => {
            let s = match session::agent_session(env, &g) {
                Ok(s) => s,
                Err(f) => return print_failure(io, g.json, &f),
            };
            let (done, left) = replay_pending(env, &s, &g, usize::MAX, Duration::from_secs(60), |r, why| {
                io.say(&format!("sp-{}  pending: {why}\n", r.id));
            });
            io.say(&format!("ok replayed {done}, {left} left\n"));
            if left > 0 {
                io.say(SPOOL_RECOVERY);
            }
            i32::from(left > 0)
        }
        _ => usage_error(io, "spool takes list or flush"),
    }
}

const SPOOL_RECOVERY: &str = "For a blocked record, keep its file and check whether the original write committed on the intended server. Within 24 hours, use the original credential, input and idempotency key for any retry. After 24 hours, reconcile the server state before making another write.\n";

/// Replays up to `max` spooled records of this agent and server, oldest first, with this
/// credential and each record's idempotency key, for at most `budget`. Returns (applied, left).
pub fn replay(env: &Env, s: &Session, g: &request::Globals, max: usize, budget: Duration) -> (usize, usize) {
    replay_pending(env, s, g, max, budget, |_, _| {})
}

fn replay_pending(
    env: &Env,
    s: &Session,
    g: &request::Globals,
    max: usize,
    budget: Duration,
    mut pending: impl FnMut(&Record, &str),
) -> (usize, usize) {
    let sp = Spool::open(env);
    let started = Instant::now();
    let Some(_lock) = sp.lock_replay() else {
        return (0, sp.list().len());
    };
    sp.sweep_rejected(env.now_ms());
    let digest = spool::credential_digest(&s.cred);
    let mut applied = 0;
    let records = sp.list();
    let mut left = records.len();
    for rec in records {
        let remaining = budget.saturating_sub(started.elapsed());
        if applied >= max || remaining.is_zero() {
            break;
        }
        let window = match rec.replay_time(env.now_ms()).and_then(|window| {
            rec.check_scope(s, digest.as_ref())?;
            Ok(window)
        }) {
            Ok(window) => window,
            Err(why) => {
                pending(&rec, why);
                continue;
            }
        };
        let mut route = route(env, s, g);
        route.timeout = route.timeout.min(remaining).min(window);
        match client::call(&route, &s.cred.as_who(), &rec.call.method, &rec.call.request, None) {
            Ok(reply) if reply.unauthenticated() => {
                pending(&rec, "the server refused authentication for the queued credential");
                break;
            }
            Ok(reply) if reply.ok() => {
                applied += 1;
                if sp.remove(&rec) {
                    left -= 1;
                } else {
                    pending(
                        &rec,
                        "the server acknowledged the write, but the local receipt could not be removed",
                    );
                }
            }
            // A transient answer (`busy`, `unavailable`, `internal`, `storage`, `not_found` while an
            // agent is detached, ...) keeps the record for the next replay.
            Ok(reply) if !permanent_refusal(reply.result.code) => {
                pending(&rec, "the server returned an error and the queued write remains pending");
                if reply.result.code == ErrorCode::Busy as i32 || reply.result.code == ErrorCode::Unavailable as i32 {
                    break;
                }
            }
            Ok(reply) => {
                let why = RawResp::decode(reply.result.response.as_slice())
                    .ok()
                    .and_then(|r| r.error)
                    .map_or_else(|| "refused".to_string(), |e| e.message.to_string());
                if sp.reject(&rec, &why) {
                    left -= 1;
                } else {
                    pending(&rec, "the server refused the write, but the local receipt could not be rejected");
                }
            }
            Err(CallError::WrongServer(_)) => {
                pending(&rec, "the contacted server did not match the queued server");
                break;
            }
            Err(_) => {
                pending(&rec, "no receipt from the original server");
                break;
            }
        }
    }
    (applied, left)
}

/// The answers that no retry can change: only these move a spooled record to `rejected/`
/// (interfaces §5: `invalid_input`, `forbidden`, `conflict`).
pub fn permanent_refusal(code: i32) -> bool {
    [ErrorCode::InvalidInput, ErrorCode::Forbidden, ErrorCode::Conflict]
        .iter()
        .any(|c| *c as i32 == code)
}

#[cfg(test)]
mod replay_tests {
    use super::*;

    #[test]
    fn only_permanent_codes_reject_a_spooled_record() {
        for c in [ErrorCode::InvalidInput, ErrorCode::Forbidden, ErrorCode::Conflict] {
            assert!(permanent_refusal(c as i32), "{c:?}");
        }
        for c in [
            ErrorCode::Busy,
            ErrorCode::Unavailable,
            ErrorCode::Internal,
            ErrorCode::Storage,
            ErrorCode::NotFound,
            ErrorCode::DeadlineExceeded,
            ErrorCode::Cancelled,
        ] {
            assert!(!permanent_refusal(c as i32), "{c:?}");
        }
    }
}
