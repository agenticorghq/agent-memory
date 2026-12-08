//! `agent move` (P1a A11, access §7): the client-side command that exports an agent here, uploads
//! the stream to another server, imports it there under the same agent id, archives the agent here
//! and prints the new `server` block for the agent's identity files.

use std::io::Write;

use agent_memory_proto::v1::{self, Render};
use prost::Message;

use crate::account::call_failure;
use crate::agent_admin::{data_of, meta, private_file, result_failure, stream_export, upload_file, LONG};
use crate::client::{self, Route};
use crate::commands::{print_failure, route, usage_error, with_env_defaults};
use crate::env::{Env, Io};
use crate::json::quote;
use crate::keys;
use crate::request;
use crate::session::{self, Cred, Failure, Session};
use crate::tables::{by_cli, Op};

/// The agent ids the CLI takes (`[A-Za-z0-9_-]`, 1 to 128 bytes).
pub fn valid_agent_id(id: &str) -> bool {
    (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The target server of a move: its address, pins and id, and this machine's admin key for it.
fn target_session(env: &Env, g: &request::Globals, to: &str) -> Result<(Session, Vec<String>, Vec<String>), Failure> {
    let pins: Vec<String> = g
        .to_pin
        .as_deref()
        .map(|p| p.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
        .unwrap_or_default();
    let parsed_pins: Vec<[u8; 32]> = pins.iter().filter_map(|p| agent_memory_proto::proof::parse_pin(p)).collect();
    let urls: Vec<String> = to.split(',').map(|u| u.trim().to_string()).filter(|u| !u.is_empty()).collect();
    let targets = urls
        .iter()
        .map(|u| session::target_of(env, u, &parsed_pins).map_err(|e| Failure::new("invalid_input", e, "check --to")))
        .collect::<Result<Vec<_>, _>>()?;
    let mut server_id = g.to_server_id.clone().unwrap_or_default();
    if server_id.is_empty() {
        // The first contact is anonymous: the server's id comes back in its `HelloOk`.
        let anon = Route {
            env,
            server_id: "",
            targets: &targets,
            timeout: crate::commands::CALL_TIMEOUT,
        };
        let method = by_cli("whoami").map(Op::path).unwrap_or_default();
        let req = request::encode_request(&meta("", Render::None), &[]);
        let reply = client::call(&anon, &client::Who::Anonymous, &method, &req, None).map_err(call_failure)?;
        server_id = reply.server_id().to_string();
    }
    let (credential_id, key) = keys::admin_key(env, &server_id)
        .map_err(|e| Failure::new("unauthenticated", e, "fix the admin key file"))?
        .ok_or_else(|| {
            Failure::new(
                "forbidden",
                format!("this machine holds no admin credential for the target server {server_id}"),
                "put the target's admin key under the configuration directory (agent-memory admin key add), or name it with AGENT_MEMORY_ADMIN_KEY",
            )
        })?;
    Ok((
        Session {
            agent_id: String::new(),
            resolved: None,
            server_id,
            targets,
            cred: Cred::Admin { credential_id, key },
        },
        urls,
        pins,
    ))
}

fn admin_call<O: Message + Default>(
    env: &Env,
    s: &Session,
    g: &request::Globals,
    agent: &str,
    cli: &str,
    input: &[u8],
) -> Result<O, Failure> {
    let op = by_cli(cli).ok_or_else(|| Failure::new("internal", format!("no {cli} operation"), ""))?;
    let req = request::encode_request(&meta(agent, Render::Text), input);
    let r = Route {
        timeout: LONG,
        ..route(env, s, g)
    };
    let reply = client::call(&r, &s.cred.as_who(), &op.path(), &req, None).map_err(call_failure)?;
    data_of(&reply.result)
}

/// `agent move <agent_id> --to <url[,url]> [--to-pin sha256:…] [--to-server-id srv_…] [--policy …]`.
pub fn agent_move(env: &Env, io: &mut Io, args: &[String]) -> i32 {
    let mut parsed = match request::parse(None, 2, args) {
        Ok(p) => p,
        Err(request::Usage(m)) => return usage_error(io, &m),
    };
    with_env_defaults(env, &mut parsed.globals);
    let mut g = parsed.globals.clone();
    let json = g.json;
    let Some(agent) = parsed.positionals.first().cloned().or_else(|| g.agent.clone()) else {
        return usage_error(io, "agent move takes the agent id");
    };
    if !valid_agent_id(&agent) {
        return usage_error(io, "an agent id is 1 to 128 bytes of letters, digits, _ and -");
    }
    let Some(to) = g.to.clone() else {
        return usage_error(io, "agent move needs --to <server url>");
    };
    let policy = g.policy.clone().unwrap_or_else(|| "skip".into());
    g.agent = Some(agent.clone());
    let source = match session::admin_session(env, &g) {
        Ok(s) => s,
        Err(f) => return print_failure(io, json, &f),
    };
    let (target, urls, pins) = match target_session(env, &g, &to) {
        Ok(t) => t,
        Err(f) => return print_failure(io, json, &f),
    };
    if target.server_id == source.server_id && !source.server_id.is_empty() {
        return print_failure(
            io,
            json,
            &Failure::new(
                "invalid_input",
                "the target is the server the agent is on",
                "name another server with --to",
            ),
        );
    }
    // 1. Export here, into a private file.
    let dir = env.state_dir.join("moves");
    if let Err(e) = agent_memory_platform::fs::ensure_private_dir(&dir) {
        return print_failure(io, json, &Failure::new("internal", format!("{}: {e}", dir.display()), ""));
    }
    let file = dir.join(format!("{agent}.{}.export", env.now_ms()));
    let input = v1::AgentExportInput {
        agent_id: agent.clone(),
        episodes: true,
        vectors: true,
        since: None,
    }
    .encode_to_vec();
    let exported = (|| -> Result<(), Failure> {
        let mut f = private_file(&file).map_err(|e| Failure::new("internal", format!("{}: {e}", file.display()), ""))?;
        let r = Route {
            timeout: LONG,
            ..route(env, &source, &g)
        };
        let reply = stream_export(env, &source, &r, &agent, &input, &mut f)?;
        f.flush().map_err(|e| Failure::new("internal", e.to_string(), ""))?;
        result_failure(&reply.result).map_or(Ok(()), Err)
    })();
    if let Err(f) = exported {
        let _ = std::fs::remove_file(&file);
        return print_failure(io, json, &f);
    }
    // 2. Upload to the target, 3. import there under the same agent id.
    let tr = Route {
        timeout: LONG,
        ..route(env, &target, &g)
    };
    let moved = upload_file(&tr, &target.cred.as_who(), &file, None).and_then(|(upload, _)| {
        let input = v1::AgentImportInput {
            source: Some(v1::agent_import_input::Source::Upload(upload)),
            as_agent: None,
            policy: policy.clone(),
        };
        admin_call::<v1::AgentImportOutput>(env, &target, &g, &agent, "agent import", &input.encode_to_vec())
    });
    let _ = std::fs::remove_file(&file);
    let imported = match moved {
        Ok(o) => o,
        Err(f) => return print_failure(io, json, &f),
    };
    // 4. Archive here: the agent now lives on the target.
    let archived = admin_call::<v1::AgentDeleteOutput>(
        env,
        &source,
        &g,
        &agent,
        "agent delete",
        &v1::AgentDeleteInput {
            agent_id: agent.clone(),
            purge: false,
        }
        .encode_to_vec(),
    );
    if let Err(f) = archived {
        let mut f = f;
        f.hint = format!("the agent is on both servers now; archive it here with: agent-memory agent delete {agent}");
        return print_failure(io, json, &f);
    }
    // 5. The new `server` block of the identity files.
    let urls_json = urls.iter().map(|u| quote(u)).collect::<Vec<_>>().join(",");
    let pins_json = pins.iter().map(|p| quote(p)).collect::<Vec<_>>().join(",");
    let block = format!(
        "{{\"id\":{},\"urls\":[{urls_json}],\"tls_pins\":[{pins_json}]}}",
        quote(&target.server_id)
    );
    if json {
        io.say(&format!(
            "{{\"ok\":true,\"agent_id\":{},\"records\":{},\"skipped\":{},\"server\":{block}}}\n",
            quote(&agent),
            imported.records,
            imported.skipped
        ));
    } else {
        io.say(&format!(
            "ok moved {agent} to {} ({} records)\nserver: {block}\nput this in the \"server\" field of the agent's identity files, then: agent-memory login\n",
            target.server_id, imported.records
        ));
    }
    0
}
