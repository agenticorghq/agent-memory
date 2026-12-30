//! The command line: which command, and the generic path every operation takes (parse from the
//! tables, resolve the agent, call, print the server's rendering, spool a write when the server is
//! offline, replay the spool after a success). Exit codes: 0 ok, 1 refused or failed, 2 unusable.

use std::time::{Duration, Instant};

use agent_memory_proto::v1::{self, ErrorCode, ExitClass, Render};
use prost::Message;

use crate::client::{self, CallError, Reply, Route};
use crate::env::{Env, Io};
use crate::identity;
use crate::json::quote;
use crate::request::{self, Globals, MetaParts, Usage, GLOBAL_WITH_VALUE};
use crate::session::{self, Failure, Session};
use crate::spool::{self, Spool, SpoolError};
use crate::tables::{self, by_cli, Op, ROLE_ADMIN, ROLE_NONE};
use crate::{account, help};

/// The default time a call may take before the CLI gives up on the `Result`.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);

enum Command {
    Op(&'static Op, usize),
    Init,
    Login,
    Logout,
    Whoami,
    AdminKeyAdd,
    /// `agent move`: client-side, no operation of its own (P1a A11).
    AgentMove,
    Spool,
    Primer,
    Mcp,
    Help,
    Version,
}

fn find_command(args: &[String]) -> Result<Command, Usage> {
    let mut words: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if let Some(name) = a.strip_prefix("--") {
            if name == "version" && words.is_empty() {
                return Ok(Command::Version);
            }
            if !a.contains('=') && GLOBAL_WITH_VALUE.contains(&name) {
                i += 1;
            }
        } else if !a.starts_with('-') || a == "-" {
            words.push(a);
            let first = words[0];
            if matches!(first, "init" | "login") {
                break;
            }
            // Stop at an operation's full name, or when no longer name starts with these words
            // (`admin key add` takes three, `agent list` two, `remember` one).
            let joined = words.join(" ");
            let prefix = format!("{joined} ");
            if tables::by_cli(&joined).is_some() || !tables::cli_prefix_exists(&prefix) {
                break;
            }
        }
        i += 1;
    }
    let Some(first) = words.first().copied() else {
        return Ok(Command::Help);
    };
    Ok(match first {
        "help" => Command::Help,
        "primer" => Command::Primer,
        "mcp" => Command::Mcp,
        "init" => Command::Init,
        "login" => Command::Login,
        "logout" => Command::Logout,
        "whoami" => Command::Whoami,
        "spool" => Command::Spool,
        "agent" if words.get(1) == Some(&"move") => Command::AgentMove,
        _ => {
            let joined = words.join(" ");
            match by_cli(&joined) {
                Some(op) if op.name == "AdminKeyAdd" => Command::AdminKeyAdd,
                Some(op) => Command::Op(op, words.len()),
                None => {
                    let hint = if tables::is_group(first) {
                        format!("{first} needs a subcommand: try: agent-memory help {first}")
                    } else {
                        format!("unknown command {joined:?}; try: agent-memory help")
                    };
                    return Err(Usage(hint));
                }
            }
        }
    })
}

/// Runs the command line `args` (without the program name); returns the exit code.
pub fn run(env: &Env, args: Vec<String>, io: &mut Io) -> i32 {
    let cmd = match find_command(&args) {
        Ok(c) => c,
        Err(Usage(m)) => return usage_error(io, &m),
    };
    let wants_help = args.iter().any(|a| a == "--help" || a == "-h");
    match cmd {
        Command::Version => {
            io.say(&format!("agent-memory {}\n", env!("CARGO_PKG_VERSION")));
            0
        }
        Command::Help => {
            let words: Vec<String> = match args.first().map(String::as_str) {
                Some("help") => args[1..].iter().filter(|a| !a.starts_with('-')).cloned().collect(),
                _ => vec![],
            };
            match help::page(&words) {
                Ok(p) => {
                    io.say(&p);
                    0
                }
                Err(m) => usage_error(io, &m),
            }
        }
        Command::Primer => {
            io.say(help::PRIMER);
            0
        }
        Command::Op(op, words) if wants_help => {
            let _ = words;
            io.say(&help::verb_page(op));
            0
        }
        Command::Init | Command::Login | Command::Logout | Command::Whoami | Command::Spool | Command::AdminKeyAdd | Command::Mcp
            if wants_help =>
        {
            let name = args.iter().find(|a| !a.starts_with('-')).map_or("", String::as_str);
            io.say(help::command_page(name).unwrap_or(help::HELP));
            0
        }
        Command::Init => account::init(env, io, &args),
        Command::Login => account::login(env, io, &args),
        Command::Logout => account::logout(env, io, &args),
        Command::Whoami => account::whoami(env, io, &args),
        Command::Spool => account::spool(env, io, &args),
        Command::AdminKeyAdd => crate::enroll::admin_key_add(env, io, &args),
        Command::Mcp => crate::mcp::run(env, io, &args),
        Command::AgentMove if wants_help => {
            io.say(help::AGENT_MOVE);
            0
        }
        Command::AgentMove => crate::agent_move::agent_move(env, io, &args),
        Command::Op(op, _) if op.name == "Capture" && crate::hook::wants(&args) => crate::hook::run(env, io, op, &args),
        Command::Op(op, _) if op.name == "AgentExport" => crate::agent_admin::export(env, io, op, &args),
        Command::Op(op, _) if op.name == "AgentUpload" => crate::agent_admin::upload(env, io, op, &args),
        Command::Op(op, words) => run_op(env, io, op, words, &args, false),
    }
}

/// The operation a command line names, if it names one (not `init`, `login`, `whoami` and the
/// other commands the CLI answers itself): what `agent-memoryd <op>` can forward.
pub fn operation_of(args: &[String]) -> Option<&'static Op> {
    match find_command(args) {
        Ok(Command::Op(op, _)) => Some(op),
        _ => None,
    }
}

/// `agent-memoryd <op>` (server and CLI §2): the operation `args` names, sent to the running
/// server as the owner admin key of this machine (every role: an admin may act for an agent with
/// `--agent`), printed as the CLI prints it. A write is never spooled: with no server running it
/// fails at once. Not an operation: a usage error (2).
pub fn run_forwarded(env: &Env, args: Vec<String>, io: &mut Io) -> i32 {
    let Some(op) = operation_of(&args) else {
        return usage_error(io, &format!("{:?} is not an operation", args.first().map_or("", String::as_str)));
    };
    if args.iter().any(|a| a == "--help" || a == "-h") {
        io.say(&help::verb_page(op));
        return 0;
    }
    let words = op.cli.split(' ').count();
    match op.name {
        "AgentExport" => crate::agent_admin::export(env, io, op, &args),
        "AgentUpload" => crate::agent_admin::upload(env, io, op, &args),
        _ => run_op(env, io, op, words, &args, true),
    }
}

pub fn usage_error(io: &mut Io, message: &str) -> i32 {
    io.warn(&format!("error usage: {message}\n"));
    2
}

/// Prints a failure the CLI raised itself, in the text or JSON form of the call it replaces.
pub fn print_failure(io: &mut Io, json: bool, f: &Failure) -> i32 {
    if json {
        let cands: Vec<String> = f
            .candidates
            .iter()
            .map(|c| {
                format!(
                    "{{\"ref\":{},\"name\":{},\"kind\":\"agent\",\"summary\":{}}}",
                    quote(&c.handle),
                    quote(&c.display_name),
                    quote(if c.last_used { "last used here" } else { "" })
                )
            })
            .collect();
        let field = f.field.map_or("null".to_string(), quote);
        io.say(&format!(
            "{{\"ok\":false,\"data\":null,\"meta\":{{\"operation_id\":null}},\"error\":{{\"code\":{},\"message\":{},\"hint\":{},\"field\":{},\"retry_after_ms\":null,\"candidates\":[{}]}}}}\n",
            quote(f.code),
            quote(&f.message),
            quote(&f.hint),
            field,
            cands.join(",")
        ));
        return f.exit;
    }
    let mut t = format!("error {}: {}\n", f.code, f.message);
    for c in &f.candidates {
        let last = if c.last_used { "   (last used here)" } else { "" };
        t.push_str(&format!("  {:<10} {}{last}\n", c.handle, c.display_name));
    }
    if !f.hint.is_empty() {
        t.push_str(&format!("hint: {}\n", f.hint));
    }
    io.warn(&t);
    f.exit
}

/// The globals with their environment defaults (server and CLI §10).
pub fn with_env_defaults(env: &Env, g: &mut Globals) {
    if !g.json && env.var("AGENT_MEMORY_FORMAT") == Some("json") {
        g.json = true;
    }
    if g.session.is_none() {
        g.session = env.var("AGENT_MEMORY_SESSION").map(str::to_string);
    }
    if g.parent_session.is_none() {
        g.parent_session = env.var("AGENT_MEMORY_PARENT_SESSION").map(str::to_string);
    }
    if g.subagent.is_none() {
        g.subagent = env.var("AGENT_MEMORY_SUBAGENT").map(str::to_string);
    }
    // T1: a host that runs threads of one agent names the thread and its fork point.
    let t = &mut g.thread;
    for (slot, var) in [
        (&mut t.kind, "AGENT_MEMORY_THREAD_KIND"),
        (&mut t.title, "AGENT_MEMORY_THREAD_TITLE"),
        (&mut t.link, "AGENT_MEMORY_THREAD_LINK"),
        (&mut t.fork_of, "AGENT_MEMORY_FORK_OF"),
    ] {
        if slot.is_none() {
            *slot = env.var(var).filter(|v| !v.is_empty()).map(str::to_string);
        }
    }
    if g.trajectory.is_none() {
        g.trajectory = env.var("AGENT_MEMORY_TRAJECTORY").map(str::to_string);
    }
}

/// `--input-json`: the text, `@file`, or `-` for standard input.
fn input_json_text(io: &mut Io, spec: &str) -> Result<String, String> {
    if spec == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut io.input, &mut s).map_err(|e| format!("reading standard input: {e}"))?;
        Ok(s)
    } else if let Some(path) = spec.strip_prefix('@') {
        std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
    } else {
        Ok(spec.to_string())
    }
}

/// The response's error, decoded: any `XResponse` is `{meta = 1, error = 2, data = 3}`.
#[derive(Clone, PartialEq, Message)]
pub struct ErrorOnly {
    #[prost(message, optional, tag = "2")]
    pub error: Option<v1::Error>,
}

fn exit_code(exit: i32) -> i32 {
    match ExitClass::try_from(exit) {
        Ok(ExitClass::Ok) => 0,
        Ok(ExitClass::Usage) => 2,
        _ => 1,
    }
}

/// Prints a server `Result` the way the CLI does: the rendering, unchanged, plus the error's hint
/// and candidates (which the one-line text does not carry); returns the exit code.
pub fn print_result(io: &mut Io, json: bool, reply: &Reply) -> i32 {
    let r = &reply.result;
    let text = String::from_utf8_lossy(&r.rendered).into_owned();
    let code = exit_code(r.exit);
    if r.code == 0 {
        if text.is_empty() {
            io.say("ok\n");
        } else {
            io.say(&text);
            if !text.ends_with('\n') {
                io.say("\n");
            }
        }
        return code;
    }
    if json {
        io.say(&text);
        if !text.ends_with('\n') {
            io.say("\n");
        }
        return code.max(1);
    }
    let err = ErrorOnly::decode(r.response.as_slice()).ok().and_then(|e| e.error);
    let mut out = if text.is_empty() {
        format!(
            "error {}: {}\n",
            ErrorCode::try_from(r.code).map_or("error".to_string(), |c| c
                .as_str_name()
                .trim_start_matches("ERROR_CODE_")
                .to_ascii_lowercase()),
            err.as_ref().map_or("", |e| e.message.as_str())
        )
    } else {
        text
    };
    if let Some(e) = &err {
        for c in &e.candidates {
            out.push_str(&format!("  {} {} {} {}\n", c.r#ref, c.name, c.kind, c.summary));
        }
        if !e.hint.is_empty() && !out.contains("hint:") {
            out.push_str(&format!("hint: {}\n", e.hint));
        }
    }
    io.warn(&out);
    code.max(1)
}

pub(crate) fn meta_parts<'a>(
    env: &'a Env,
    g: &'a Globals,
    s: &'a Session,
    key: Option<&'a str>,
    render: Render,
    workspace: &'a Option<String>,
) -> MetaParts<'a> {
    MetaParts {
        thread: g.thread.clone(),
        agent: &s.agent_id,
        render,
        idempotency_key: key,
        session: g.session.as_deref(),
        parent_session: g.parent_session.as_deref(),
        subagent: g.subagent.as_deref(),
        model: env.var("AGENT_MEMORY_MODEL"),
        trajectory: g.trajectory.as_deref(),
        workspace: g.workspace.as_deref().or(workspace.as_deref()),
        dry_run: g.dry_run,
        deadline_ms: g.deadline_ms,
        act_as: g.act_as,
        content_trust: g.content_trust,
    }
}

pub fn route<'a>(env: &'a Env, s: &'a Session, g: &Globals) -> Route<'a> {
    Route {
        env,
        server_id: &s.server_id,
        targets: &s.targets,
        timeout: g
            .deadline_ms
            .filter(|ms| *ms > 0)
            .map_or(CALL_TIMEOUT, |ms| Duration::from_millis(u64::from(ms))),
    }
}

/// An operation by the generic path.
fn run_op(env: &Env, io: &mut Io, op: &'static Op, words: usize, args: &[String], forwarded: bool) -> i32 {
    let mut parsed = match request::parse(Some(op), words, args) {
        Ok(p) => p,
        Err(Usage(m)) => return usage_error(io, &m),
    };
    with_env_defaults(env, &mut parsed.globals);
    let g = parsed.globals.clone();
    let json = g.json;
    let session = match op.role {
        ROLE_NONE => session::anonymous_session(env, &g),
        ROLE_ADMIN => session::admin_session(env, &g),
        _ if forwarded => session::admin_session(env, &g),
        _ => session::agent_session(env, &g),
    };
    let session = match session {
        Ok(s) => s,
        Err(f) => return print_failure(io, json, &f),
    };
    let root = (!session::strict_host_token(env, &g)).then(|| identity::repo_root(env));
    let workspace = root
        .as_ref()
        .filter(|r| r.join(".git").exists())
        .map(|r| r.to_string_lossy().into_owned());
    let started_ms = env.now_ms();
    // Every write carries an idempotency key: a retry, a renewal or a spool replay repeats it.
    let key = if op.writes {
        Some(g.idempotency_key.clone().unwrap_or_else(|| crate::util::ulid(started_ms)))
    } else {
        g.idempotency_key.clone()
    };
    let render = if json { Render::Json } else { Render::Text };
    let meta = meta_parts(env, &g, &session, key.as_deref(), render, &workspace);
    let (request_bytes, json_text) = match &g.input_json {
        Some(spec) => match input_json_text(io, spec) {
            Ok(text) => (request::encode_request(&meta, &[]), Some(request::json_request(&meta, &text))),
            Err(e) => return usage_error(io, &format!("--input-json: {e}")),
        },
        None => (request::encode_request(&meta, &parsed.input), None),
    };
    let mut r = route(env, &session, &g);
    if matches!(op.name, "AgentImport" | "AgentAttach" | "AgentDetach") {
        // A big import takes minutes (checked, then applied in batches).
        r.timeout = Duration::from_secs(3600);
    }
    let method = op.path();
    match client::call(&r, &session.cred.as_who(), &method, &request_bytes, json_text.as_deref()) {
        Ok(reply) => {
            let code = print_result(io, json, &reply);
            if reply.ok() {
                if let Some(rs) = &session.resolved {
                    if let (Some(h), Some(root)) = (&rs.explicit_handle, root.as_deref()) {
                        identity::note_last_used(env, root, h);
                    }
                }
                if matches!(op.name, "Remember" | "Reflect" | "Forget" | "Recall" | "Get") || op.writes {
                    account::replay(env, &session, &g, 20, Duration::from_millis(50));
                }
            }
            code
        }
        Err(CallError::Offline(why)) => {
            let failure = Failure::new(
                "unavailable",
                format!("the memory server is offline ({why})"),
                offline_hint(&why, op.writes, g.idempotency_key.is_some(), key.as_deref()),
            );
            if !forwarded && spool::supports(op.name) && json_text.is_none() && !g.dry_run {
                let call = v1::SpooledCall {
                    version: spool::VERSION,
                    created_at: Some(agent_memory_proto::time::ms_timestamp(started_ms)),
                    client: client::CLIENT.to_string(),
                    agent: session.agent_id.clone(),
                    session: g.session.as_ref().map(|id| {
                        g.thread.session(
                            id,
                            g.parent_session.clone(),
                            g.subagent.clone(),
                            env.var("AGENT_MEMORY_MODEL").map(str::to_string),
                        )
                    }),
                    workspace,
                    method,
                    request: request_bytes,
                    idempotency_key: key.unwrap_or_default(),
                    server_id: session.server_id.clone(),
                    credential_digest: spool::credential_digest(&session.cred).map_or_else(Vec::new, |d| d.as_ref().to_vec()),
                };
                spool_write(env, io, json, call, failure)
            } else {
                print_failure(io, json, &failure)
            }
        }
        Err(CallError::WrongServer(why)) => print_failure(
            io,
            json,
            &Failure::new(
                "wrong_server",
                why,
                "the server's id or key does not match the identity file or the injected pin; nothing was spooled",
            ),
        ),
        Err(CallError::Protocol(why)) => print_failure(
            io,
            json,
            &Failure::new(
                "unavailable",
                why,
                if op.writes {
                    retry_write_hint(g.idempotency_key.is_some(), key.as_deref())
                } else {
                    "check the server if the problem persists".into()
                },
            ),
        ),
    }
}

fn offline_hint(why: &str, writes: bool, explicit_key: bool, key: Option<&str>) -> String {
    if writes && why.contains("the write may already have committed") {
        return retry_write_hint(explicit_key, key);
    }
    "start it: agent-memoryd serve (or the host's or operator's restart)".into()
}

fn retry_write_hint(explicit_key: bool, key: Option<&str>) -> String {
    let Some(key) = key.filter(|key| spool::valid_key(key)) else {
        return "check the intended server for the original write before trying again".into();
    };
    let key = if explicit_key {
        "the original idempotency key".to_string()
    } else {
        format!("--idempotency-key {key}")
    };
    format!("check the intended server, then retry with the same credential, input and {key} within 24 hours")
}

fn spool_write(env: &Env, io: &mut Io, json: bool, call: v1::SpooledCall, mut failure: Failure) -> i32 {
    let missing = if call.server_id.trim().is_empty() {
        Some("use an identity file or set AGENT_MEMORY_SERVER_ID to the intended server ID")
    } else if call.agent.trim().is_empty() {
        Some("set AGENT_MEMORY_AGENT or --agent to the credential's agent ID")
    } else if call.credential_digest.is_empty() {
        Some("provide the original agent credential")
    } else if !spool::valid_key(&call.idempotency_key) {
        Some("offline replay requires a nonempty idempotency key of at most 128 bytes")
    } else {
        None
    };
    if let Some(reason) = missing {
        failure.message.push_str(&format!(". Cannot queue the write. {reason}"));
        return print_failure(io, json, &failure);
    }
    match Spool::open(env).add(call, env) {
        Ok(id) => {
            if json {
                io.say("{\"ok\":true,\"data\":null,\"meta\":{\"status\":\"spooled\",\"warnings\":[\"server_offline\"]},\"error\":null}\n");
            } else {
                io.say(&format!("ok spooled sp-{id}\n"));
            }
            0
        }
        Err(SpoolError::Full) => {
            failure.message.push_str(". The spool is full or the record exceeds 256 KiB.");
            failure
                .hint
                .push_str(". Run agent-memory spool flush when the original server is available.");
            print_failure(io, json, &failure)
        }
        Err(SpoolError::Io(e)) => {
            failure.message.push_str(&format!(". The spool failed: {e}"));
            print_failure(io, json, &failure)
        }
    }
}

/// The elapsed-time budget helper of the replay loops.
pub fn within(started: Instant, budget: Duration) -> bool {
    started.elapsed() < budget
}
