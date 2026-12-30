//! Thin zero-dependency MCP (Model Context Protocol) JSON-RPC 2.0 stdio server for `agent-memory`.
//!
//! Exposes the core agent memory verbs (`memory_context`, `memory_recall`, `memory_remember`,
//! `memory_about`, `memory_reflect`, `memory_forget`, `memory_check`, `memory_reconcile`) and the
//! `agent-memory://primer` resource over stdin/stdout, delegating all authorization, schema
//! validation, idempotency, and `<<<MEMORY ... MEMORY>>>` fencing (I-13) to the authenticated
//! `agent-memoryd` daemon over AMP.
//!
//! Zero external JSON/async crates: stays inside the light CLI's 25-crate closure budget.

use std::io::{BufRead, BufReader};
use std::time::Duration;

use agent_memory_proto::v1::Render;
use prost::Message;

use crate::client::{self, CallError, Route};
use crate::commands::ErrorOnly;
use crate::env::{Env, Io};
use crate::help;
use crate::identity;
use crate::json::quote;
use crate::mcp_forget;
use crate::request::{self, Globals, MetaParts, ThreadFlags};
use crate::session::{self, Session};
use crate::tables::{self, Op};

const DEFAULT_PROTOCOL: &str = "2024-11-05";
const MCP_TIMEOUT: Duration = Duration::from_secs(30);

struct ToolDef {
    mcp_name: &'static str,
    cli_name: &'static str,
    description: &'static str,
    schema: &'static str,
}

const TOOLS: &[ToolDef] = &[
    ToolDef {
        mcp_name: "memory_context",
        cli_name: "context",
        description: "Hydrate rules, the standing wishes of the user, identity, brief, notes, and due reminders at session start.",
        schema: r#"{"type":"object","properties":{"brief":{"type":"boolean","description":"Include compact brief of key memories"},"max_tokens":{"type":"integer","description":"Token budget (e.g. 512)"},"include_primer":{"type":"boolean"},"if_etag":{"type":"string"}}}"#,
    },
    ToolDef {
        mcp_name: "memory_recall",
        cli_name: "recall",
        description: "Retrieve evidence-backed memories before acting or when stuck. Ask a whole question with a question mark rather than keywords: the last line then says which memories answer it, that they disagree, or that none answers.",
        schema: r#"{"type":"object","required":["query"],"properties":{"query":{"type":"string","description":"Question or topic to recall"},"max_tokens":{"type":"integer","description":"Token budget"},"k":{"type":"integer","description":"Memories to return. Leave it out in the first call: the 20 best come back with a check whether they answer, in 1,000 tokens. If that is not enough, or to list or order things, call again with 60 and max_tokens 3000: every related memory comes back, unchecked, for you to read. Only to count or add up, when none may be missing, take 100 and max_tokens 6000"},"as_of":{"type":"string","description":"For a question about an earlier time ('where was the office in March?'): an RFC3339 moment in that time. Answers with what held then, not with what holds now"},"kinds":{"type":"array","items":{"type":"string"}},"oneline":{"type":"boolean","description":"Compact one-line-per-hit listing (provenance, get ref, opening ~120 chars) for cheap scanning"},"min_score_ratio":{"type":"number","description":"Optional relative-to-top score cutoff (0.0-1.0) for dropping low-relevance tail hits"}}}"#,
    },
    ToolDef {
        mcp_name: "memory_remember",
        cli_name: "remember",
        description: "Save a durable fact, decision, preference, mistake/fix, or lesson. The answer names similar memories that still hold: if the new one makes one of them outdated, send the same text again with its ref in `replaces`.",
        schema: r#"{"type":"object","required":["text"],"properties":{"text":{"type":"string","description":"One clear memory statement with exact names"},"kind":{"type":"string","enum":["fact","preference","lesson","event","observation"],"description":"Memory kind; store a decision as fact and a procedure as lesson (default: fact)"},"about":{"type":"array","items":{"type":"string"}},"replaces":{"type":"string","description":"Ref (m-...) of a memory that this one makes outdated or corrects. A text that is saved already is not saved twice"},"tags":{"type":"array","items":{"type":"string"},"description":"Put [\"standing-wish\"] here if this is how the user wants you to work or answer from now on, in every conversation or whenever something is the case ('always answer in Spanish'), or takes such a wish back. memory_context then shows it at every start. Not for a request for once, and not for what somebody else wants"},"outcome":{"type":"string","enum":["success","partial","failure","abandoned","timeout"]},"felt":{"type":"string","enum":["joy","sadness","fear","anger","disgust","surprise"]}}}"#,
    },
    ToolDef {
        mcp_name: "memory_about",
        cli_name: "about",
        description: "Retrieve everything known about one person, agent, project, repository, or service.",
        schema: r#"{"type":"object","required":["entity"],"properties":{"entity":{"type":"string","description":"Entity name or identifier"},"max_tokens":{"type":"integer"}}}"#,
    },
    ToolDef {
        mcp_name: "memory_reflect",
        cli_name: "reflect",
        description: "Record task outcome, distilled lesson, and which recalled memory refs helped, misled or were irrelevant, after completing work.",
        schema: r#"{"type":"object","properties":{"outcome":{"type":"string","enum":["success","partial","failure","abandoned","timeout"]},"lesson":{"type":"string","description":"Actionable lesson learned"},"helped":{"type":"array","items":{"type":"string"},"description":"Memory refs (m-...) that helped"},"misled":{"type":"array","items":{"type":"string"},"description":"Memory refs (m-...) that were wrong and misled you"},"irrelevant":{"type":"array","items":{"type":"string"},"description":"Memory refs (m-...) that recall returned but had nothing to do with the task"}}}"#,
    },
    ToolDef {
        mcp_name: mcp_forget::NAME,
        cli_name: "forget",
        description: mcp_forget::DESCRIPTION,
        schema: mcp_forget::SCHEMA,
    },
    ToolDef {
        mcp_name: "memory_check",
        cli_name: "check",
        description: "Check active admin rules for conflicts before adopting a library, tool, or service.",
        schema: r#"{"type":"object","required":["entities"],"properties":{"entities":{"type":"array","items":{"type":"string"},"description":"Entity or tool names to check"}}}"#,
    },
    ToolDef {
        mcp_name: "memory_reconcile",
        cli_name: "reconcile",
        description: "Reconcile a multi-fact observation, procedural runbook, or relationship note through the System-2 MemoryCurator.",
        schema: r#"{"type":"object","required":["text"],"properties":{"text":{"type":"string","description":"Observation, procedure, or relationship update to reconcile"},"max_neighbors":{"type":"integer","description":"Max existing memories to inspect (1-64)"}}}"#,
    },
];

struct McpOpts {
    agent: Option<String>,
    session_id: String,
    server: Option<String>,
    pin: Option<String>,
    server_id: Option<String>,
    token_file: Option<String>,
    strict_host_token: bool,
    render: Render,
    print_config: bool,
}

fn parse_opts(args: &[String]) -> Result<McpOpts, String> {
    let mut opts = McpOpts {
        agent: None,
        session_id: "mcp".into(),
        server: None,
        pin: None,
        server_id: None,
        token_file: None,
        strict_host_token: false,
        render: Render::Text,
        print_config: false,
    };
    let mut i = 1; // skip "mcp"
    while i < args.len() {
        let a = args[i].as_str();
        let next = |i: &mut usize, flag: &str| -> Result<String, String> {
            *i += 1;
            args.get(*i).cloned().ok_or_else(|| format!("{flag} needs a value"))
        };
        if a == "--print-config" {
            opts.print_config = true;
        } else if a == "--strict-host-token" {
            opts.strict_host_token = true;
        } else if a == "--token-file" {
            opts.token_file = Some(next(&mut i, "--token-file")?);
        } else if let Some(v) = a.strip_prefix("--token-file=") {
            opts.token_file = Some(v.to_string());
        } else if a == "--agent" {
            opts.agent = Some(next(&mut i, "--agent")?);
        } else if let Some(v) = a.strip_prefix("--agent=") {
            opts.agent = Some(v.to_string());
        } else if a == "--session" {
            opts.session_id = next(&mut i, "--session")?;
        } else if let Some(v) = a.strip_prefix("--session=") {
            opts.session_id = v.to_string();
        } else if a == "--server" {
            opts.server = Some(next(&mut i, "--server")?);
        } else if let Some(v) = a.strip_prefix("--server=") {
            opts.server = Some(v.to_string());
        } else if a == "--pin" {
            opts.pin = Some(next(&mut i, "--pin")?);
        } else if let Some(v) = a.strip_prefix("--pin=") {
            opts.pin = Some(v.to_string());
        } else if a == "--server-id" {
            opts.server_id = Some(next(&mut i, "--server-id")?);
        } else if let Some(v) = a.strip_prefix("--server-id=") {
            opts.server_id = Some(v.to_string());
        } else if a == "--format" {
            let f = next(&mut i, "--format")?;
            opts.render = parse_render(&f)?;
        } else if let Some(v) = a.strip_prefix("--format=") {
            opts.render = parse_render(v)?;
        } else {
            return Err(format!("unknown flag {a:?}; try: agent-memory mcp --help"));
        }
        i += 1;
    }
    Ok(opts)
}

fn parse_render(s: &str) -> Result<Render, String> {
    match s {
        "text" => Ok(Render::Text),
        "json" => Ok(Render::Json),
        other => Err(format!("--format {other:?}: expected text or json")),
    }
}

/// Entrypoint for `agent-memory mcp`.
pub fn run(env: &Env, io: &mut Io, args: &[String]) -> i32 {
    let opts = match parse_opts(args) {
        Ok(o) => o,
        Err(m) => {
            io.warn(&format!("agent-memory mcp: {m}\n"));
            return 2;
        }
    };
    if opts.print_config {
        let mut cmd_args = vec![quote("mcp")];
        if let Some(a) = &opts.agent {
            cmd_args.push(quote("--agent"));
            cmd_args.push(quote(a));
        }
        if opts.strict_host_token {
            cmd_args.push(quote("--strict-host-token"));
        }
        if let Some(tf) = &opts.token_file {
            cmd_args.push(quote("--token-file"));
            cmd_args.push(quote(tf));
        }
        if let Some(s) = &opts.server {
            cmd_args.push(quote("--server"));
            cmd_args.push(quote(s));
        }
        if let Some(p) = &opts.pin {
            cmd_args.push(quote("--pin"));
            cmd_args.push(quote(p));
        }
        if let Some(sid) = &opts.server_id {
            cmd_args.push(quote("--server-id"));
            cmd_args.push(quote(sid));
        }
        io.say(&format!(
            "{{\n  \"mcpServers\": {{\n    \"agent-memory\": {{\n      \"command\": \"agent-memory\",\n      \"args\": [{}]\n    }}\n  }}\n}}\n",
            cmd_args.join(", ")
        ));
        return 0;
    }

    let globals = Globals {
        agent: opts.agent.clone(),
        server: opts.server.clone(),
        pin: opts.pin.clone(),
        server_id: opts.server_id.clone(),
        token_file: opts.token_file.clone(),
        strict_host_token: opts.strict_host_token,
        session: Some(opts.session_id.clone()),
        ..Default::default()
    };
    let mut cached_session: Option<Session> = None;
    let reader = BufReader::new(&mut io.input);
    for line in reader.lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(resp) = handle_line(env, &globals, &opts, &mut cached_session, trimmed) {
            let _ = io.out.write_all(resp.as_bytes());
            let _ = io.out.write_all(b"\n");
            let _ = io.out.flush();
        }
    }
    0
}

fn handle_line(env: &Env, globals: &Globals, opts: &McpOpts, cached_session: &mut Option<Session>, line: &str) -> Option<String> {
    let fields = match parse_object_raw(line) {
        Ok(f) => f,
        Err(e) => return Some(jsonrpc_error("null", -32700, &format!("parse error: {e}"))),
    };
    let id = field(&fields, "id");
    let method_raw = match field(&fields, "method") {
        Some(m) => m,
        None => {
            return id.map(|i| jsonrpc_error(i, -32600, "missing method"));
        }
    };
    let method = match parse_json_string(method_raw) {
        Ok(s) => s,
        Err(e) => return id.map(|i| jsonrpc_error(i, -32600, &format!("invalid method: {e}"))),
    };
    // JSON-RPC notifications omit `id` and expect no reply.
    let id = id?;
    let params_raw = field(&fields, "params").unwrap_or("{}");

    match method.as_str() {
        "initialize" => {
            let proto = parse_object_raw(params_raw)
                .ok()
                .and_then(|pf| field(&pf, "protocolVersion").and_then(|v| parse_json_string(v).ok()))
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| DEFAULT_PROTOCOL.to_string());
            let result = format!(
                "{{\"protocolVersion\":{},\"capabilities\":{{\"tools\":{{}},\"resources\":{{}}}},\"serverInfo\":{{\"name\":\"agent-memory\",\"version\":{}}},\"instructions\":{}}}",
                quote(&proto),
                quote(env!("CARGO_PKG_VERSION")),
                quote(help::MCP_PRIMER),
            );
            Some(jsonrpc_ok(id, &result))
        }
        "ping" => Some(jsonrpc_ok(id, "{}")),
        "resources/list" => {
            let result = r#"{"resources":[{"uri":"agent-memory://primer","name":"Agent Memory Primer","description":"How to use agent-memory effectively across sessions","mimeType":"text/plain"}]}"#;
            Some(jsonrpc_ok(id, result))
        }
        "resources/read" => {
            let uri = parse_object_raw(params_raw)
                .ok()
                .and_then(|pf| field(&pf, "uri").and_then(|v| parse_json_string(v).ok()))
                .unwrap_or_default();
            if uri == "agent-memory://primer" {
                let result = format!(
                    "{{\"contents\":[{{\"uri\":\"agent-memory://primer\",\"mimeType\":\"text/plain\",\"text\":{}}}]}}",
                    quote(help::MCP_PRIMER)
                );
                Some(jsonrpc_ok(id, &result))
            } else {
                Some(jsonrpc_error(id, -32602, &format!("unknown resource uri {uri:?}")))
            }
        }
        "tools/list" => {
            let items: Vec<String> = TOOLS
                .iter()
                .map(|t| {
                    format!(
                        "{{\"name\":{},\"description\":{},\"inputSchema\":{}}}",
                        quote(t.mcp_name),
                        quote(t.description),
                        t.schema
                    )
                })
                .collect();
            Some(jsonrpc_ok(id, &format!("{{\"tools\":[{}]}}", items.join(","))))
        }
        "tools/call" => {
            let pfields = match parse_object_raw(params_raw) {
                Ok(f) => f,
                Err(e) => return Some(jsonrpc_error(id, -32602, &format!("invalid params: {e}"))),
            };
            let tool_name = match field(&pfields, "name").and_then(|v| parse_json_string(v).ok()) {
                Some(n) => n,
                None => return Some(jsonrpc_error(id, -32602, "missing tool name")),
            };
            let Some(tool) = TOOLS.iter().find(|t| t.mcp_name == tool_name) else {
                return Some(jsonrpc_error(id, -32602, &format!("unknown tool {tool_name:?}")));
            };
            let Some(op) = tables::by_cli(tool.cli_name) else {
                return Some(jsonrpc_error(id, -32603, "operation missing from CLI tables"));
            };
            let args_json = field(&pfields, "arguments")
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "null")
                .unwrap_or("{}");
            if !args_json.starts_with('{') {
                return Some(jsonrpc_error(id, -32602, "arguments must be a JSON object"));
            }
            let mut send = |args: &str, how| invoke_tool(env, globals, opts, cached_session, op, args, how);
            let (text, is_err) = match tool.mcp_name {
                mcp_forget::NAME => mcp_forget::call(args_json, |args, dry_run| send(args, (Render::Text, dry_run))),
                _ => send(args_json, (opts.render, false)),
            };
            let result = format!(
                "{{\"content\":[{{\"type\":\"text\",\"text\":{}}}],\"isError\":{}}}",
                quote(&text),
                if is_err { "true" } else { "false" }
            );
            Some(jsonrpc_ok(id, &result))
        }
        _ => Some(jsonrpc_error(id, -32601, &format!("method not found: {method}"))),
    }
}

fn invoke_tool(
    env: &Env,
    globals: &Globals,
    opts: &McpOpts,
    cached_session: &mut Option<Session>,
    op: &'static Op,
    args_json: &str,
    (render, dry_run): (Render, bool),
) -> (String, bool) {
    let strict = session::strict_host_token(env, globals);
    let has_token_file = globals.token_file.is_some() || env.var("AGENT_MEMORY_TOKEN_FILE").is_some();
    if has_token_file || cached_session.is_none() {
        match session::agent_session(env, globals) {
            Ok(s) => *cached_session = Some(s),
            Err(f) => return (format!("{}: {} ({})", f.code, f.message, f.hint), true),
        }
    }
    let workspace = if strict {
        None
    } else {
        let root = identity::repo_root(env);
        root.join(".git").exists().then(|| root.to_string_lossy().into_owned())
    };
    let now = env.now_ms();
    let key = op.writes.then(|| crate::util::ulid(now));

    for attempt in 0..2 {
        let session = cached_session.as_ref().expect("session cached");
        let meta = MetaParts {
            thread: ThreadFlags::default(),
            agent: &session.agent_id,
            render,
            idempotency_key: key.as_deref(),
            session: Some(&opts.session_id),
            parent_session: None,
            subagent: None,
            model: env.var("AGENT_MEMORY_MODEL"),
            trajectory: None,
            workspace: workspace.as_deref(),
            dry_run,
            deadline_ms: Some(10_000),
            act_as: None,
            content_trust: None,
        };
        let req_bytes = request::encode_request(&meta, &[]);
        let json_text = request::json_request(&meta, args_json);
        let route = Route {
            env,
            server_id: &session.server_id,
            targets: &session.targets,
            timeout: MCP_TIMEOUT,
        };
        match client::call(&route, &session.cred.as_who(), &op.path(), &req_bytes, Some(&json_text)) {
            Ok(reply) => {
                if reply.unauthenticated() && has_token_file && attempt == 0 {
                    *cached_session = None;
                    match session::agent_session(env, globals) {
                        Ok(fresh) => {
                            *cached_session = Some(fresh);
                            continue;
                        }
                        Err(f) => return (format!("{}: {} ({})", f.code, f.message, f.hint), true),
                    }
                }
                if reply.ok() {
                    let text = if !reply.result.rendered.is_empty() {
                        String::from_utf8_lossy(&reply.result.rendered).into_owned()
                    } else {
                        "ok".into()
                    };
                    return (text, false);
                } else {
                    let msg = if !reply.result.rendered.is_empty() {
                        String::from_utf8_lossy(&reply.result.rendered).into_owned()
                    } else if let Some(err) = reply.hello_ok.error {
                        format!("{}: {}", err.code, err.message)
                    } else if let Some(err) = ErrorOnly::decode(reply.result.response.as_slice()).ok().and_then(|e| e.error) {
                        // A call that is refused before it is understood has no rendering.
                        err.message
                    } else {
                        format!("daemon refused call (code={})", reply.result.code)
                    };
                    return (msg, true);
                }
            }
            Err(CallError::Offline(why)) => return (format!("agent-memoryd offline: {why}"), true),
            Err(CallError::WrongServer(why)) => {
                *cached_session = None;
                return (format!("wrong server identity: {why}"), true);
            }
            Err(CallError::Protocol(why)) => return (format!("protocol error: {why}"), true),
        }
    }
    ("unauthenticated: token refresh exhausted".into(), true)
}

fn jsonrpc_ok(id: &str, result_json: &str) -> String {
    format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{result_json}}}")
}

fn jsonrpc_error(id: &str, code: i32, message: &str) -> String {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"error\":{{\"code\":{code},\"message\":{}}}}}",
        quote(message)
    )
}

pub(crate) fn field<'a>(fields: &[(&'a str, &'a str)], name: &str) -> Option<&'a str> {
    fields.iter().find(|(k, _)| *k == name).map(|(_, v)| *v)
}

pub(crate) fn parse_json_string(raw: &str) -> Result<String, String> {
    match crate::json::parse(raw)? {
        crate::json::J::Str(s) => Ok(s),
        _ => Err("expected JSON string".into()),
    }
}

/// Parses a JSON object into `(unescaped_or_raw_key, raw_value_slice)` pairs without external crates.
pub(crate) fn parse_object_raw(text: &str) -> Result<Vec<(&str, &str)>, String> {
    let b = text.as_bytes();
    let mut i = skip_ws(b, 0);
    if b.get(i) != Some(&b'{') {
        return Err("expected '{'".into());
    }
    i = skip_ws(b, i + 1);
    let mut out = Vec::new();
    if b.get(i) == Some(&b'}') {
        i = skip_ws(b, i + 1);
        if i != b.len() {
            return Err("trailing characters".into());
        }
        return Ok(out);
    }
    loop {
        let key_start = i;
        let key_end = skip_string(b, key_start)?;
        let key = &text[key_start + 1..key_end - 1];
        i = skip_ws(b, key_end);
        if b.get(i) != Some(&b':') {
            return Err("expected ':'".into());
        }
        let val_start = skip_ws(b, i + 1);
        let val_end = skip_value(b, val_start, 0)?;
        out.push((key, text[val_start..val_end].trim()));
        i = skip_ws(b, val_end);
        match b.get(i) {
            Some(b',') => i = skip_ws(b, i + 1),
            Some(b'}') => {
                i = skip_ws(b, i + 1);
                if i != b.len() {
                    return Err("trailing characters".into());
                }
                return Ok(out);
            }
            _ => return Err("expected ',' or '}'".into()),
        }
    }
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && matches!(b[i], b' ' | b'\n' | b'\r' | b'\t') {
        i += 1;
    }
    i
}

fn skip_string(b: &[u8], i: usize) -> Result<usize, String> {
    if b.get(i) != Some(&b'"') {
        return Err("expected string".into());
    }
    let mut p = i + 1;
    while p < b.len() {
        match b[p] {
            b'"' => return Ok(p + 1),
            b'\\' => p += 2,
            _ => p += 1,
        }
    }
    Err("unterminated string".into())
}

fn skip_value(b: &[u8], i: usize, depth: u32) -> Result<usize, String> {
    if depth > 32 {
        return Err("JSON nesting too deep".into());
    }
    match b.get(i) {
        Some(b'"') => skip_string(b, i),
        Some(b'{') => {
            let mut p = skip_ws(b, i + 1);
            if b.get(p) == Some(&b'}') {
                return Ok(p + 1);
            }
            loop {
                p = skip_string(b, p)?;
                p = skip_ws(b, p);
                if b.get(p) != Some(&b':') {
                    return Err("expected ':' in nested object".into());
                }
                p = skip_ws(b, p + 1);
                p = skip_value(b, p, depth + 1)?;
                p = skip_ws(b, p);
                match b.get(p) {
                    Some(b',') => p = skip_ws(b, p + 1),
                    Some(b'}') => return Ok(p + 1),
                    _ => return Err("expected ',' or '}' in nested object".into()),
                }
            }
        }
        Some(b'[') => {
            let mut p = skip_ws(b, i + 1);
            if b.get(p) == Some(&b']') {
                return Ok(p + 1);
            }
            loop {
                p = skip_value(b, p, depth + 1)?;
                p = skip_ws(b, p);
                match b.get(p) {
                    Some(b',') => p = skip_ws(b, p + 1),
                    Some(b']') => return Ok(p + 1),
                    _ => return Err("expected ',' or ']' in array".into()),
                }
            }
        }
        Some(c) if c.is_ascii_digit() || *c == b'-' => {
            let mut p = i + 1;
            while p < b.len() && matches!(b[p], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-') {
                p += 1;
            }
            Ok(p)
        }
        Some(b't') if b.get(i..i + 4) == Some(b"true") => Ok(i + 4),
        Some(b'f') if b.get(i..i + 5) == Some(b"false") => Ok(i + 5),
        Some(b'n') if b.get(i..i + 4) == Some(b"null") => Ok(i + 4),
        _ => Err(format!("unexpected JSON token at byte {i}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_handshake_tools_resources_and_notifications() {
        let dir = std::env::temp_dir().join(format!("am_mcp_unit_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let env = Env::isolated(&dir, dir.clone());
        let input_lines = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":"p1","method":"ping"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"resources/list"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":4,"method":"resources/read","params":{"uri":"agent-memory://primer"}}"#,
            "\n",
        );
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut inp = input_lines.as_bytes();
        let mut io = Io {
            out: &mut out,
            err: &mut err,
            input: &mut inp,
        };
        let code = run(&env, &mut io, &["mcp".into()]);
        assert_eq!(code, 0);
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        // Notification produced no response: 5 requests -> 5 responses.
        assert_eq!(lines.len(), 5, "responses: {lines:#?}");
        assert!(lines[0].contains(r#""id":1"#) && lines[0].contains("agent-memory"));
        assert!(lines[1].contains(r#""id":"p1""#) && lines[1].contains(r#""result":{}"#));
        assert!(lines[2].contains("memory_recall") && lines[2].contains("memory_reconcile"));
        assert!(lines[3].contains("agent-memory://primer"));
        assert!(lines[4].contains("YOUR MEMORY"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mcp_print_config_emits_valid_snippet() {
        let dir = std::env::temp_dir().join(format!("am_mcp_cfg_{}", std::process::id()));
        let env = Env::isolated(&dir, dir.clone());
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut inp = &[][..];
        let mut io = Io {
            out: &mut out,
            err: &mut err,
            input: &mut inp,
        };
        let code = run(
            &env,
            &mut io,
            &["mcp".into(), "--print-config".into(), "--agent".into(), "copilot".into()],
        );
        assert_eq!(code, 0);
        let s = String::from_utf8(out).unwrap();
        assert!(s.contains(r#""mcpServers""#) && s.contains(r#""--agent", "copilot""#));
    }

    #[test]
    fn mcp_remember_schema_excludes_decision_alias_and_recall_exposes_min_score_ratio() {
        let remember = TOOLS.iter().find(|t| t.mcp_name == "memory_remember").unwrap();
        assert!(remember
            .schema
            .contains(r#""enum":["fact","preference","lesson","event","observation"]"#));
        assert!(!remember.schema.contains(r#""decision""#));
        let recall = TOOLS.iter().find(|t| t.mcp_name == "memory_recall").unwrap();
        assert!(recall.schema.contains(r#""min_score_ratio""#));
    }
}
