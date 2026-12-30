//! Streamable HTTP MCP JSON-RPC 2.0 protocol handler for `agent-memoryd`.
//!
//! Exposes the same 8 memory tools (`memory_context`, `memory_recall`, `memory_remember`,
//! `memory_about`, `memory_reflect`, `memory_forget`, `memory_check`, `memory_reconcile`) and
//! `agent-memory://primer` resource as `agent-memory mcp`, with strict Bearer token principal
//! scoping (1:1 token -> agent bank, zero cross-bank override, zero admin RPC access) and
//! per-principal `mcp-session-id` isolation.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

use agent_memory_cli::mcp_forget;
use agent_memory_core::Caller;
use agent_memory_proto::v1::Role;
use serde_json::{json, Value};

use crate::auth::Principal;
use crate::gateway::{ConnInfo, Credential, Gateway, Payload, Transport};
use crate::mcp_http::keys::{McpKeyErr, McpKeyStore, MCP_KEY_PREFIX};
use crate::util;

/// Negotiable MCP Streamable HTTP protocol versions (newest first).
pub const SUPPORTED_VERSIONS: &[&str] = &["2026-07-28", "2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
pub const DEFAULT_VERSION: &str = "2025-03-26";
const MAX_SESSIONS: usize = 4_096;

struct ToolDef {
    mcp_name: &'static str,
    rpc_name: &'static str,
    description: &'static str,
    schema: &'static str,
}

const TOOLS: &[ToolDef] = &[
    ToolDef {
        mcp_name: "memory_context",
        rpc_name: "Context",
        description: "Hydrate rules, the standing wishes of the user, identity, brief, notes, and due reminders at session start.",
        schema: r#"{"type":"object","properties":{"brief":{"type":"boolean","description":"Include compact brief of key memories"},"max_tokens":{"type":"integer","description":"Token budget (e.g. 512)"},"include_primer":{"type":"boolean"},"if_etag":{"type":"string"}}}"#,
    },
    ToolDef {
        mcp_name: "memory_recall",
        rpc_name: "Recall",
        description: "Retrieve evidence-backed memories before acting or when stuck. Ask a whole question with a question mark rather than keywords: the last line then says which memories answer it, that they disagree, or that none answers.",
        schema: r#"{"type":"object","required":["query"],"properties":{"query":{"type":"string","description":"Question or topic to recall"},"max_tokens":{"type":"integer","description":"Token budget"},"k":{"type":"integer","description":"Memories to return. Leave it out in the first call: the 20 best come back with a check whether they answer, in 1,000 tokens. If that is not enough, or to list or order things, call again with 60 and max_tokens 3000: every related memory comes back, unchecked, for you to read. Only to count or add up, when none may be missing, take 100 and max_tokens 6000"},"as_of":{"type":"string","description":"For a question about an earlier time ('where was the office in March?'): an RFC3339 moment in that time. Answers with what held then, not with what holds now"},"kinds":{"type":"array","items":{"type":"string"}},"oneline":{"type":"boolean","description":"Compact one-line-per-hit listing (provenance, get ref, opening ~120 chars) for cheap scanning"},"min_score_ratio":{"type":"number","description":"Optional relative-to-top score cutoff (0.0-1.0) for dropping low-relevance tail hits"}}}"#,
    },
    ToolDef {
        mcp_name: "memory_remember",
        rpc_name: "Remember",
        description: "Save a durable fact, decision, preference, mistake/fix, or lesson. The answer names similar memories that still hold: if the new one makes one of them outdated, send the same text again with its ref in `replaces`.",
        schema: r#"{"type":"object","required":["text"],"properties":{"text":{"type":"string","description":"One clear memory statement with exact names"},"kind":{"type":"string","enum":["fact","preference","lesson","event","observation"],"description":"Memory kind; store a decision as fact and a procedure as lesson (default: fact)"},"about":{"type":"array","items":{"type":"string"}},"replaces":{"type":"string","description":"Ref (m-...) of a memory that this one makes outdated or corrects. A text that is saved already is not saved twice"},"tags":{"type":"array","items":{"type":"string"},"description":"Put [\"standing-wish\"] here if this is how the user wants you to work or answer from now on, in every conversation or whenever something is the case ('always answer in Spanish'), or takes such a wish back. memory_context then shows it at every start. Not for a request for once, and not for what somebody else wants"},"outcome":{"type":"string","enum":["success","partial","failure","abandoned","timeout"]},"felt":{"type":"string","enum":["joy","sadness","fear","anger","disgust","surprise"]}}}"#,
    },
    ToolDef {
        mcp_name: "memory_about",
        rpc_name: "About",
        description: "Retrieve everything known about one person, agent, project, repository, or service.",
        schema: r#"{"type":"object","required":["entity"],"properties":{"entity":{"type":"string","description":"Entity name or identifier"},"max_tokens":{"type":"integer"}}}"#,
    },
    ToolDef {
        mcp_name: "memory_reflect",
        rpc_name: "Reflect",
        description: "Record task outcome, distilled lesson, and which recalled memory refs helped, misled or were irrelevant, after completing work.",
        schema: r#"{"type":"object","properties":{"outcome":{"type":"string","enum":["success","partial","failure","abandoned","timeout"]},"lesson":{"type":"string","description":"Actionable lesson learned"},"helped":{"type":"array","items":{"type":"string"},"description":"Memory refs (m-...) that helped"},"misled":{"type":"array","items":{"type":"string"},"description":"Memory refs (m-...) that were wrong and misled you"},"irrelevant":{"type":"array","items":{"type":"string"},"description":"Memory refs (m-...) that recall returned but had nothing to do with the task"}}}"#,
    },
    ToolDef {
        mcp_name: mcp_forget::NAME,
        rpc_name: "Forget",
        description: mcp_forget::DESCRIPTION,
        schema: mcp_forget::SCHEMA,
    },
    ToolDef {
        mcp_name: "memory_check",
        rpc_name: "Check",
        description: "Check active admin rules for conflicts before adopting a library, tool, or service.",
        schema: r#"{"type":"object","required":["entities"],"properties":{"entities":{"type":"array","items":{"type":"string"},"description":"Entity or tool names to check"}}}"#,
    },
    ToolDef {
        mcp_name: "memory_reconcile",
        rpc_name: "Reconcile",
        description: "Reconcile a multi-fact observation, procedural runbook, or relationship note through the System-2 MemoryCurator.",
        schema: r#"{"type":"object","required":["text"],"properties":{"text":{"type":"string","description":"Observation, procedure, or relationship update to reconcile"},"max_neighbors":{"type":"integer","description":"Max existing memories to inspect (1-64)"}}}"#,
    },
];

/// Credential backing an authenticated MCP HTTP caller.
#[derive(Debug, Clone)]
pub(crate) enum AuthCred {
    /// Short-lived AMP access token (`amt_...`).
    AmpToken(String),
    /// Revocable long-lived MCP API key (`amk_...`), strictly bound to one agent bank.
    McpKey { key_id: String, agent: String },
}

/// An authenticated agent caller bound strictly to one memory bank.
#[derive(Debug, Clone)]
pub(crate) struct AgentAuth {
    pub cred: AuthCred,
    pub token_id: String,
    pub agent: String,
}

#[derive(Debug, Clone)]
struct SessionEntry {
    token_id: String,
    agent: String,
    protocol_version: String,
    last_used: Instant,
}

/// Bounded in-memory MCP session registry strictly isolated per `(token_id, agent)`.
#[derive(Default)]
pub(crate) struct McpSessions {
    inner: Mutex<HashMap<String, SessionEntry>>,
}

impl McpSessions {
    pub(crate) fn create(&self, auth: &AgentAuth, protocol_version: &str) -> String {
        let sid = format!("mcps_{}", util::base64url(&util::random::<16>()));
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.len() >= MAX_SESSIONS {
            if let Some(oldest) = g.iter().min_by_key(|(_, v)| v.last_used).map(|(k, _)| k.clone()) {
                g.remove(&oldest);
            }
        }
        g.insert(
            sid.clone(),
            SessionEntry {
                token_id: auth.token_id.clone(),
                agent: auth.agent.clone(),
                protocol_version: protocol_version.to_string(),
                last_used: Instant::now(),
            },
        );
        sid
    }

    /// Validates that `sid` exists and belongs strictly to `auth` (never cross-principal).
    pub(crate) fn validate(&self, sid: &str, auth: &AgentAuth) -> Result<String, SessionErr> {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = g.get_mut(sid) else {
            return Err(SessionErr::NotFound);
        };
        if entry.token_id != auth.token_id || entry.agent != auth.agent {
            return Err(SessionErr::Forbidden);
        }
        entry.last_used = Instant::now();
        Ok(entry.protocol_version.clone())
    }

    /// Deletes a session only when owned by `auth`.
    pub(crate) fn delete(&self, sid: &str, auth: &AgentAuth) -> Result<(), SessionErr> {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = g.get(sid) else {
            return Err(SessionErr::NotFound);
        };
        if entry.token_id != auth.token_id || entry.agent != auth.agent {
            return Err(SessionErr::Forbidden);
        }
        g.remove(sid);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionErr {
    NotFound,
    Forbidden,
}

#[derive(Debug)]
pub(crate) enum AuthOutcome {
    Ok(AgentAuth),
    /// Missing or invalid Bearer token -> HTTP 401.
    Unauthorized(&'static str),
    /// Valid token but wrong role (e.g. Admin key over MCP HTTP) -> HTTP 403.
    Forbidden(&'static str),
}

/// Validates `Authorization: Bearer <token|amk_key>` against either the hot-reloading revocable
/// MCP API key store (`amk_...`) or `Gateway::resolve` (`amt_...`), strictly requiring an
/// agent-scoped principal so remote MCP HTTP can never escalate to admin or cross-bank access.
pub(crate) fn authenticate(gateway: &Gateway, keys: &McpKeyStore, auth_header: Option<&str>) -> AuthOutcome {
    let Some(raw) = auth_header.map(str::trim) else {
        return AuthOutcome::Unauthorized("missing Authorization: Bearer token");
    };
    let Some(token) = raw
        .strip_prefix("Bearer ")
        .or_else(|| raw.strip_prefix("bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty())
    else {
        return AuthOutcome::Unauthorized("expected Authorization: Bearer <token>");
    };
    if token.starts_with(MCP_KEY_PREFIX) {
        return match keys.verify(token, gateway.engine.now()) {
            Ok(v) => AuthOutcome::Ok(AgentAuth {
                cred: AuthCred::McpKey {
                    key_id: v.key_id.clone(),
                    agent: v.agent_id.clone(),
                },
                token_id: v.key_id,
                agent: v.agent_id,
            }),
            Err(McpKeyErr::Revoked) => AuthOutcome::Unauthorized("MCP API key has been revoked"),
            Err(McpKeyErr::Expired) => AuthOutcome::Unauthorized("MCP API key has expired"),
            Err(McpKeyErr::Unknown) => AuthOutcome::Unauthorized("invalid MCP API key"),
        };
    }
    match gateway.resolve(&Credential::Token(token.to_string())) {
        Ok(who) => match who.principal {
            Some(Principal {
                role: Role::Agent,
                agent: Some(agent),
                token_id,
                ..
            }) => AuthOutcome::Ok(AgentAuth {
                cred: AuthCred::AmpToken(token.to_string()),
                token_id,
                agent,
            }),
            Some(Principal { role: Role::Admin, .. }) => {
                AuthOutcome::Forbidden("admin tokens are not permitted on MCP HTTP; issue a per-agent token or mcp-key")
            }
            _ => AuthOutcome::Forbidden("token is not bound to an agent memory bank"),
        },
        Err(_) => AuthOutcome::Unauthorized("invalid or expired bearer token"),
    }
}

/// RFC 9728 protected resource metadata document when `public_url` and `oauth_issuer` are set.
pub(crate) fn oauth_protected_resource_json(public_url: &str, oauth_issuer: &str) -> String {
    let base = public_url.trim_end_matches('/');
    json!({
        "resource": format!("{base}/mcp"),
        "authorization_servers": [oauth_issuer.trim_end_matches('/')],
        "bearer_methods_supported": ["header"],
        "scopes_supported": ["memory:read", "memory:write"]
    })
    .to_string()
}

/// Negotiates a supported `mcp-protocol-version`.
pub(crate) fn negotiate_version(requested: Option<&str>) -> &'static str {
    if let Some(req) = requested.map(str::trim) {
        if let Some(&matched) = SUPPORTED_VERSIONS.iter().find(|&&v| v == req) {
            return matched;
        }
    }
    DEFAULT_VERSION
}

/// Result of handling one JSON-RPC 2.0 MCP message over `POST /mcp`.
pub(crate) struct RpcOutcome {
    pub status: u16,
    pub body: Option<String>,
    pub new_session_id: Option<String>,
    pub protocol_version: String,
}

fn jsonrpc_ok(id: &Value, result: Value) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
    .to_string()
}

fn jsonrpc_err(id: &Value, code: i32, message: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    })
    .to_string()
}

/// Dispatches one JSON-RPC 2.0 payload authenticated as `auth`.
pub(crate) fn handle_jsonrpc(
    gateway: &Gateway,
    sessions: &McpSessions,
    auth: &AgentAuth,
    source: &str,
    header_session: Option<&str>,
    header_version: Option<&str>,
    body: &[u8],
) -> RpcOutcome {
    let parsed: Value = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(e) => {
            return RpcOutcome {
                status: 400,
                body: Some(jsonrpc_err(&Value::Null, -32700, &format!("parse error: {e}"))),
                new_session_id: None,
                protocol_version: negotiate_version(header_version).to_string(),
            };
        }
    };
    let Some(obj) = parsed.as_object() else {
        return RpcOutcome {
            status: 400,
            body: Some(jsonrpc_err(&Value::Null, -32600, "expected a JSON-RPC 2.0 object")),
            new_session_id: None,
            protocol_version: negotiate_version(header_version).to_string(),
        };
    };
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        let id = obj.get("id").cloned().unwrap_or(Value::Null);
        return RpcOutcome {
            status: 400,
            body: Some(jsonrpc_err(&id, -32600, "missing method")),
            new_session_id: None,
            protocol_version: negotiate_version(header_version).to_string(),
        };
    };

    // Validate existing session on every non-initialize call when `mcp-session-id` is supplied.
    let session_proto = if method != "initialize" {
        if let Some(sid) = header_session.map(str::trim).filter(|s| !s.is_empty()) {
            match sessions.validate(sid, auth) {
                Ok(p) => Some(p),
                Err(SessionErr::NotFound) => {
                    return RpcOutcome {
                        status: 404,
                        body: Some(jsonrpc_err(
                            obj.get("id").unwrap_or(&Value::Null),
                            -32001,
                            "unknown or expired mcp-session-id",
                        )),
                        new_session_id: None,
                        protocol_version: negotiate_version(header_version).to_string(),
                    };
                }
                Err(SessionErr::Forbidden) => {
                    return RpcOutcome {
                        status: 403,
                        body: Some(jsonrpc_err(
                            obj.get("id").unwrap_or(&Value::Null),
                            -32003,
                            "mcp-session-id belongs to a different principal",
                        )),
                        new_session_id: None,
                        protocol_version: negotiate_version(header_version).to_string(),
                    };
                }
            }
        } else {
            None
        }
    } else {
        None
    };

    let active_proto = session_proto
        .or_else(|| header_version.map(|v| negotiate_version(Some(v)).to_string()))
        .unwrap_or_else(|| DEFAULT_VERSION.to_string());

    // Notifications omit `id`: accept with HTTP 202 Accepted and no JSON-RPC body.
    let Some(id) = obj.get("id") else {
        return RpcOutcome {
            status: 202,
            body: None,
            new_session_id: None,
            protocol_version: active_proto,
        };
    };

    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "initialize" => {
            let requested = params.get("protocolVersion").and_then(Value::as_str).or(header_version);
            let proto = negotiate_version(requested);
            let sid = sessions.create(auth, proto);
            let result = json!({
                "protocolVersion": proto,
                "capabilities": { "tools": {}, "resources": {} },
                "serverInfo": {
                    "name": "agent-memory",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "instructions": agent_memory_cli::help::MCP_PRIMER,
            });
            RpcOutcome {
                status: 200,
                body: Some(jsonrpc_ok(id, result)),
                new_session_id: Some(sid),
                protocol_version: proto.to_string(),
            }
        }
        "ping" => RpcOutcome {
            status: 200,
            body: Some(jsonrpc_ok(id, json!({}))),
            new_session_id: None,
            protocol_version: active_proto,
        },
        "resources/list" => RpcOutcome {
            status: 200,
            body: Some(jsonrpc_ok(
                id,
                json!({
                    "resources": [{
                        "uri": "agent-memory://primer",
                        "name": "Agent Memory Primer",
                        "description": "How to use agent-memory effectively across sessions",
                        "mimeType": "text/plain"
                    }]
                }),
            )),
            new_session_id: None,
            protocol_version: active_proto,
        },
        "resources/read" => {
            let uri = params.get("uri").and_then(Value::as_str).unwrap_or_default();
            if uri == "agent-memory://primer" {
                RpcOutcome {
                    status: 200,
                    body: Some(jsonrpc_ok(
                        id,
                        json!({
                            "contents": [{
                                "uri": "agent-memory://primer",
                                "mimeType": "text/plain",
                                "text": agent_memory_cli::help::MCP_PRIMER
                            }]
                        }),
                    )),
                    new_session_id: None,
                    protocol_version: active_proto,
                }
            } else {
                RpcOutcome {
                    status: 200,
                    body: Some(jsonrpc_err(id, -32602, &format!("unknown resource uri {uri:?}"))),
                    new_session_id: None,
                    protocol_version: active_proto,
                }
            }
        }
        "tools/list" => {
            let tools: Vec<Value> = TOOLS
                .iter()
                .map(|t| {
                    let schema: Value = serde_json::from_str(t.schema).unwrap_or_else(|_| json!({"type": "object"}));
                    json!({
                        "name": t.mcp_name,
                        "description": t.description,
                        "inputSchema": schema,
                    })
                })
                .collect();
            RpcOutcome {
                status: 200,
                body: Some(jsonrpc_ok(id, json!({ "tools": tools }))),
                new_session_id: None,
                protocol_version: active_proto,
            }
        }
        "tools/call" => {
            let Some(tool_name) = params.get("name").and_then(Value::as_str) else {
                return RpcOutcome {
                    status: 200,
                    body: Some(jsonrpc_err(id, -32602, "missing tool name")),
                    new_session_id: None,
                    protocol_version: active_proto,
                };
            };
            let Some(tool) = TOOLS.iter().find(|t| t.mcp_name == tool_name) else {
                return RpcOutcome {
                    status: 200,
                    body: Some(jsonrpc_err(id, -32602, &format!("unknown tool {tool_name:?}"))),
                    new_session_id: None,
                    protocol_version: active_proto,
                };
            };
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return RpcOutcome {
                    status: 200,
                    body: Some(jsonrpc_err(id, -32602, "arguments must be a JSON object")),
                    new_session_id: None,
                    protocol_version: active_proto,
                };
            }
            let session_id = header_session.unwrap_or("mcp-http");
            let send = |args: &Value, dry_run| invoke_tool(gateway, auth, source, session_id, tool.rpc_name, args, dry_run);
            let (text, is_err) = match tool.mcp_name {
                mcp_forget::NAME => mcp_forget::call(&args.to_string(), |args, dry_run| {
                    send(&serde_json::from_str(args).unwrap_or(Value::Null), dry_run)
                }),
                _ => send(&args, false),
            };
            RpcOutcome {
                status: 200,
                body: Some(jsonrpc_ok(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": text }],
                        "isError": is_err,
                    }),
                )),
                new_session_id: None,
                protocol_version: active_proto,
            }
        }
        _ => RpcOutcome {
            status: 200,
            body: Some(jsonrpc_err(id, -32601, &format!("method not found: {method}"))),
            new_session_id: None,
            protocol_version: active_proto,
        },
    }
}

fn invoke_tool(
    gateway: &Gateway,
    auth: &AgentAuth,
    source: &str,
    session_id: &str,
    rpc_name: &str,
    args: &Value,
    dry_run: bool,
) -> (String, bool) {
    // Bank identity ALWAYS comes from the verified Bearer token (never from tool arguments).
    let envelope = json!({
        "meta": {
            "agent": auth.agent,
            "render": "text",
            "session": { "id": session_id },
            "deadline_ms": 10_000,
            "dry_run": dry_run
        },
        "input": args
    })
    .to_string();

    let conn = ConnInfo {
        transport: Transport::Tls,
        source: source.to_string(),
        server_uid: agent_memory_platform::effective_uid(),
        conn_id: 0,
    };
    let gateway_cred = match &auth.cred {
        AuthCred::AmpToken(t) => Credential::Token(t.clone()),
        AuthCred::McpKey { key_id, agent } => Credential::Trusted(Caller::agent(agent.clone(), key_id.clone())),
    };
    let reply = gateway.call(&conn, &gateway_cred, rpc_name, Payload::Json(&envelope));
    if reply.ok() {
        if let Some(text) = reply.rendered.filter(|t| !t.is_empty()) {
            (text, false)
        } else {
            ("ok".to_string(), false)
        }
    } else if let Some(err) = reply.raw().error {
        let msg = if err.message.is_empty() {
            format!("error code {}", err.code)
        } else {
            err.message
        };
        (msg, true)
    } else {
        ("operation failed".to_string(), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_http_tools_match_recall_and_remember_schemas() {
        let recall = TOOLS.iter().find(|t| t.mcp_name == "memory_recall").expect("memory_recall");
        let recall_schema: Value = serde_json::from_str(recall.schema).expect("valid recall schema json");
        let ratio = &recall_schema["properties"]["min_score_ratio"];
        assert_eq!(ratio["type"], "number", "memory_recall must expose min_score_ratio");

        let remember = TOOLS.iter().find(|t| t.mcp_name == "memory_remember").expect("memory_remember");
        let remember_schema: Value = serde_json::from_str(remember.schema).expect("valid remember schema json");
        let kind = &remember_schema["properties"]["kind"];
        assert_eq!(
            kind["enum"],
            json!(["fact", "preference", "lesson", "event", "observation"]),
            "memory_remember kind enum must stay aligned with core kinds (no legacy aliases)"
        );
        assert_eq!(
            kind["description"],
            "Memory kind; store a decision as fact and a procedure as lesson (default: fact)"
        );
    }
}
