//! The inspector's endpoints: each checks who asks, calls an operation through the gateway or the
//! engine's read model, and answers JSON in AMP-JSON's words.

use std::io::{Read, Seek, SeekFrom};

use agent_memory_core::model::enums::Kind;
use agent_memory_core::read::inspect::{EdgeKind, Graph, Inspector, Listing, Neighbour, Show, View};
use agent_memory_core::storage::MarkVerdict;
use agent_memory_core::ApiError;
use agent_memory_proto::json::to_json;
use agent_memory_proto::time::{format_ms, parse_duration_ms, parse_ms};
use agent_memory_proto::v1::{ErrorCode, MemoryKind, MentionRole};
use serde_json::{json, Map, Value};

use super::session::Access;
use super::Inspect;
use crate::auth::AuditRow;
use crate::dogfood::report;
use crate::gateway::{ConnInfo, Credential, Payload, Transport};
use crate::http::{percent_decode, Request, Response};

type Answer = Result<Response, Response>;

/// The newest part of the usage log one overview reads.
const LOG_TAIL: u64 = 64 << 20;
const DEFAULT_LIMIT: u32 = 50;
const DEFAULT_NODES: u32 = 150;

fn bad(field: &str, message: &str) -> Response {
    Response::json(400, &json!({"error": "invalid_input", "field": field, "message": message}))
}

/// The HTTP form of an operation's refusal.
pub(super) fn refusal(e: &ApiError) -> Response {
    refused(&to_json(&e.to_wire()).to_value(), e.code)
}

fn refused(error: &Value, code: ErrorCode) -> Response {
    let status = match code {
        ErrorCode::Unauthenticated => 401,
        ErrorCode::Forbidden => 403,
        ErrorCode::NotFound => 404,
        ErrorCode::InvalidInput => 400,
        ErrorCode::Conflict | ErrorCode::Ambiguous => 409,
        ErrorCode::TooLarge => 413,
        ErrorCode::Busy | ErrorCode::Unavailable => 503,
        _ => 500,
    };
    let word = code.as_str_name().trim_start_matches("ERROR_CODE_").to_ascii_lowercase();
    let mut body = json!({"error": word, "message": error["message"]});
    for key in ["field", "hint"] {
        if error[key].as_str().is_some_and(|v| !v.is_empty()) {
            body[key] = error[key].clone();
        }
    }
    Response::json(status, &body)
}

/// A page parameter: absent is the default.
fn number(req: &Request, name: &str, default: u32, max: u32) -> Result<u32, Response> {
    match req.param(name).map(|v| v.parse::<u32>()) {
        None => Ok(default),
        Some(Ok(n)) if (1..=max).contains(&n) => Ok(n),
        Some(_) => Err(bad(name, &format!("1 to {max}"))),
    }
}

/// An RFC 3339 time, or epoch milliseconds.
fn time(field: &str, v: &str) -> Result<i64, Response> {
    v.parse()
        .or_else(|_| parse_ms(v))
        .map_err(|_| bad(field, "an RFC 3339 time or epoch milliseconds"))
}

impl Inspect {
    pub(super) fn api(&self, req: &Request, route: &str, source: &str) -> Answer {
        let parts: Option<Vec<String>> = route.split('/').map(percent_decode).collect();
        let parts = parts.ok_or_else(|| bad("path", "a broken escape"))?;
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        let body = match req.method.as_str() {
            "GET" => Value::Null,
            "POST" if req.is_json() => serde_json::from_slice(&req.body).map_err(|_| bad("body", "not JSON"))?,
            "POST" => return Err(Response::error(415, "unsupported_media_type", "send application/json")),
            _ => return Err(Response::error(405, "method_not_allowed", "GET or POST").with("Allow", "GET, POST, OPTIONS")),
        };
        match (req.method.as_str(), parts.as_slice()) {
            ("POST", ["login"]) => return self.login(req, body["code"].as_str(), source),
            ("POST", ["logout"]) => return self.logout(req, source),
            _ => {}
        }
        let access = self.access(req)?;
        if let ["agents", agent, ..] = parts.as_slice() {
            access.may_see(agent)?;
        }
        let call = Call {
            door: self,
            access: &access,
            source,
        };
        match (req.method.as_str(), parts.as_slice()) {
            ("GET", ["session"]) => Ok(self.whoami(&access)),
            ("GET", ["overview"]) => call.overview(req),
            ("GET", ["agents", a, "memories"]) => call.memories(a, req),
            ("GET", ["agents", a, "graph"]) => call.graph(a, req),
            ("GET", ["agents", a, "entities", r]) => call.entity(a, r),
            ("GET", ["agents", a, "memories", r, "trace"]) => call.trace(a, r),
            ("POST", ["agents", a, "recall"]) => call.recall(a, &body),
            ("POST", ["agents", a, "actions"]) => call.action(a, &body),
            _ => Err(Response::error(404, "not_found", "no such endpoint")),
        }
    }

    pub(super) fn whoami(&self, access: &Access) -> Response {
        Response::json(
            200,
            &json!({
                "role": if access.agent.is_none() { "admin" } else { "agent" },
                "agent_id": access.agent,
                "writes": access.writes,
                "server": self.gateway.info.name,
            }),
        )
    }

    pub(super) fn audit(&self, event: &str, access: &Access, agent: Option<&str>, source: &str, detail: &str) {
        let row = AuditRow {
            credential: &access.credential_id,
            agent,
            source: Some(source),
            detail,
        };
        self.gateway.auth.audit_row(event, &row);
    }
}

impl Access {
    /// An agent credential learns nothing about other banks, not even whether they exist.
    fn may_see(&self, agent: &str) -> Result<(), Response> {
        match &self.agent {
            Some(own) if own != agent => Err(Response::error(403, "forbidden", "this credential is bound to another memory bank")),
            _ => Ok(()),
        }
    }
}

/// One authorized call.
struct Call<'a> {
    door: &'a Inspect,
    access: &'a Access,
    source: &'a str,
}

impl Call<'_> {
    /// Runs an operation as the caller: its `data` and `meta`. A passive read leaves no trace.
    fn op(&self, method: &str, agent: &str, passive: bool, input: Value) -> Result<(Value, Value), Response> {
        let conn = ConnInfo {
            transport: Transport::Tls,
            source: self.source.to_string(),
            server_uid: agent_memory_platform::effective_uid(),
            conn_id: 0,
        };
        let request = json!({"meta": {"agent": agent, "dry_run": passive}, "input": input}).to_string();
        let reply = self.door.gateway.call(&conn, &self.access.cred, method, Payload::Json(&request));
        let mut answer = reply.to_amp_json().to_value();
        // For the operator alone: one reason tells that something about a forgotten person matched.
        answer["meta"]["abstain_reason"] = json!(reply.abstain_reason.filter(|_| self.access.agent.is_none()));
        match reply.code {
            Some(code) => Err(refused(&answer["error"], code)),
            None => Ok((answer["data"].take(), answer["meta"].take())),
        }
    }

    /// Logs that an admin read a bank: which part, never what it says. An agent reading its own
    /// bank is its everyday use.
    fn read(&self, agent: &str, what: &str) {
        let gw = &self.door.gateway;
        if self.access.agent.is_none() && gw.ui().new_read(self.access, agent, what, gw.auth.now()) {
            self.door.audit("ui_read", self.access, Some(agent), self.source, what);
        }
    }

    fn inspector(&self, agent: &str) -> Result<Inspector, Response> {
        self.door.gateway.engine.inspect(agent).map_err(|e| refusal(&e))
    }

    fn overview(&self, req: &Request) -> Answer {
        let since = req.param("since").unwrap_or_else(|| "1h".into());
        let window = parse_duration_ms(&since).ok_or_else(|| bad("since", "a duration such as 1h, 24h or 7d"))?;
        let gw = &self.door.gateway;
        // A page that only refreshes the numbers keeps the banks it has: counting opens each store,
        // and the access log would get a row for every refresh.
        let numbers_only = req.param("banks").as_deref() == Some("0");
        // The banks this caller may list, and the bank the numbers are about (none: all).
        let (rows, next, focus) = match &self.access.agent {
            Some(own) => {
                let record = gw.engine.store_manager().record(own).map_err(|e| refusal(&e))?;
                let name = record.map_or_else(String::new, |r| r.display_name);
                if let Some(other) = req.param("agent") {
                    self.access.may_see(&other)?;
                }
                (vec![json!({"agent_id": own, "display_name": name})], Value::Null, own.clone())
            }
            None if numbers_only => (vec![], Value::Null, req.param("agent").unwrap_or_default()),
            None => {
                // The gateway logs what an admin token does; this session has outlived its token.
                if matches!(self.access.cred, Credential::Trusted(_)) {
                    self.door.audit("admin_op", self.access, None, self.source, "agent list");
                }
                let input = match req.param("cursor") {
                    Some(c) => json!({"cursor": c}),
                    None => json!({}),
                };
                let (mut data, _) = self.op("AgentList", "", true, input)?;
                let rows = data["agents"].as_array().cloned().unwrap_or_default();
                (rows, data["next_cursor"].take(), req.param("agent").unwrap_or_default())
            }
        };
        let mut banks = Vec::new();
        let rows = if numbers_only { vec![] } else { rows };
        for row in rows {
            let id = row["agent_id"].as_str().unwrap_or_default();
            if row["state"].as_str().is_some_and(|s| s != "active") {
                continue;
            }
            // A bank archived since the listing is left out.
            let Ok(counts) = self.inspector(id).and_then(|i| i.counts().map_err(|e| refusal(&e))) else {
                continue;
            };
            banks.push(json!({
                "agent_id": id,
                "display_name": row["display_name"],
                "last_used_at": row["last_used_at"],
                "counts": {
                    "active": counts.current, "rules": counts.rules, "superseded": counts.superseded,
                    "conflicts": counts.conflicts, "retired": counts.retired, "episodes": counts.episodes,
                },
            }));
        }
        let (status, _) = self.op("Status", &focus, true, json!({}))?;
        let [embedder, verifier, curator] = gw.engine.model_states();
        #[cfg(feature = "embed")]
        let lanes = json!(agent_memory_embed::simd_f32_lanes());
        #[cfg(not(feature = "embed"))]
        let lanes = Value::Null;
        Ok(Response::json(
            200,
            &json!({
                "server": gw.info.name,
                "now": format_ms(gw.engine.now()),
                "since": since,
                "agent": (!focus.is_empty()).then_some(&focus),
                "banks": banks,
                "next_cursor": next,
                "status": status,
                "usage": self.usage(window, &focus),
                "models": {"embedder": embedder, "verifier": verifier, "curator": curator},
                "simd_lanes": lanes,
            }),
        ))
    }

    /// The usage log scored over the window; `null` when the server keeps none.
    fn usage(&self, window: i64, agent: &str) -> Value {
        let gw = &self.door.gateway;
        let Some(log) = gw.dogfood() else { return Value::Null };
        let tail = || -> std::io::Result<Vec<u8>> {
            let mut file = std::fs::File::open(log.path())?;
            let start = file.metadata()?.len().saturating_sub(LOG_TAIL);
            file.seek(SeekFrom::Start(start))?;
            let mut bytes = Vec::new();
            file.take(LOG_TAIL).read_to_end(&mut bytes)?;
            Ok(bytes)
        };
        let Ok(bytes) = tail() else { return Value::Null };
        let options = report::Options {
            since: Some(gw.engine.now().saturating_sub(window)),
            agent: Some(agent.to_string()).filter(|a| !a.is_empty()),
            examples: 0,
        };
        let mut board = report::score(&String::from_utf8_lossy(&bytes), &options).json();
        if self.access.agent.is_some() {
            board["abstain_reasons"] = Value::Null;
        }
        board
    }

    fn memories(&self, agent: &str, req: &Request) -> Answer {
        let kinds = req.param("kind").unwrap_or_default();
        let kinds = kinds
            .split(',')
            .filter(|k| !k.is_empty())
            .map(|k| {
                let wire = MemoryKind::from_str_name(&format!("MEMORY_KIND_{}", k.to_ascii_uppercase()));
                wire.and_then(|w| Kind::from_wire(w as i32))
                    .ok_or_else(|| bad("kind", "fact, event, lesson, preference, observation or rule"))
            })
            .collect::<Result<_, _>>()?;
        let status = req.param("status").unwrap_or_default();
        let listing = Listing {
            show: Show::from_word(&status).ok_or_else(|| bad("status", "active, superseded, conflict, retired or all"))?,
            kinds,
            text: req.param("q"),
            entity: req.param("entity"),
            as_of: req.param("as_of").map(|t| time("as_of", &t)).transpose()?,
            limit: number(req, "limit", DEFAULT_LIMIT, agent_memory_core::read::inspect::MAX_PAGE)?,
            offset: match req.param("cursor") {
                Some(c) => c
                    .strip_prefix("o:")
                    .and_then(|n| n.parse().ok())
                    .ok_or_else(|| bad("cursor", "not a cursor of this listing"))?,
                None => 0,
            },
        };
        let (rows, total, next) = self.inspector(agent)?.list(&listing).map_err(|e| refusal(&e))?;
        self.read(agent, "memories");
        Ok(Response::json(
            200,
            &json!({
                "memories": rows.iter().map(view).collect::<Vec<_>>(),
                "total": total,
                "next_cursor": next.map(|n| format!("o:{n}")),
            }),
        ))
    }

    fn graph(&self, agent: &str, req: &Request) -> Answer {
        let limit = number(req, "limit", DEFAULT_NODES, agent_memory_core::read::inspect::MAX_NODES)?;
        let g = self.inspector(agent)?.graph(limit).map_err(|e| refusal(&e))?;
        self.read(agent, "graph");
        Ok(Response::json(200, &graph(&g)))
    }

    fn entity(&self, agent: &str, r: &str) -> Answer {
        let (about, _) = self.op("About", agent, true, json!({"entity": r, "max_tokens": 4000}))?;
        // The answer's ref: the address may hold a name.
        self.read(agent, &format!("entity {}", about["entity"]["ref"].as_str().unwrap_or_default()));
        Ok(Response::json(200, &about))
    }

    fn trace(&self, agent: &str, r: &str) -> Answer {
        let (mut got, _) = self.op("Get", agent, true, json!({"refs": [r], "trace": true, "detail": true}))?;
        let lineage = self.inspector(agent)?.lineage(r).map_err(|e| refusal(&e))?;
        let views = |rows: &[View]| rows.iter().map(view).collect::<Vec<_>>();
        let mut memory = got["memories"][0].take();
        self.read(agent, &format!("memory {}", memory["ref"].as_str().unwrap_or_default()));
        // The chain's row of the same memory knows its neighbours, entities and thread.
        if let Some(row) = lineage.chain.iter().find(|v| memory["id"] == v.memory.id.as_str()) {
            let (Value::Object(memory), Value::Object(row)) = (&mut memory, view(row)) else {
                return Err(Response::error(500, "internal", "the memory has no fields"));
            };
            for (k, v) in row {
                if !matches!(k.as_str(), "detail" | "evidence" | "activation") {
                    memory.insert(k, v);
                }
            }
        }
        Ok(Response::json(
            200,
            &json!({
                "memory": memory,
                "episodes": got["episodes"].take(),
                "sessions": got["sessions"].take(),
                "chain": views(&lineage.chain),
                "conflicts": views(&lineage.conflicts),
            }),
        ))
    }

    fn recall(&self, agent: &str, body: &Value) -> Answer {
        let mut input = Map::new();
        for key in ["query", "k", "max_tokens"] {
            if !body[key].is_null() {
                input.insert(key.into(), body[key].clone());
            }
        }
        if let Some(t) = body["as_of"].as_str().filter(|t| !t.is_empty()) {
            input.insert("as_of".into(), json!(format_ms(time("as_of", t)?)));
        }
        let started = std::time::Instant::now();
        let (mut out, meta) = self.op("Recall", agent, true, Value::Object(input))?;
        self.read(agent, "recall");
        let elapsed = started.elapsed().as_secs_f64() * 1e3;
        out["elapsed_ms"] = json!((elapsed * 100.0).round() / 100.0);
        for key in ["abstain_reason", "degraded", "warnings", "truncated", "dropped", "tokens"] {
            out[key] = meta[key].clone();
        }
        Ok(Response::json(200, &out))
    }

    fn action(&self, agent: &str, body: &Value) -> Answer {
        if !self.access.writes {
            let why = "this login only reads by now: run agent-memoryd ui login again to make changes";
            return Err(Response::error(403, "login_expired_for_writes", why));
        }
        let r = body["ref"]
            .as_str()
            .filter(|r| r.starts_with("m-") || r.len() == 36)
            .ok_or_else(|| bad("ref", "the memory's ref"))?;
        let action = body["action"].as_str().unwrap_or_default();
        let reason = body["reason"].as_str().filter(|r| !r.trim().is_empty());
        let mut detail = format!("{action} {r}");
        let result = match action {
            "pin" | "unpin" => {
                let pinned = action == "pin";
                self.door.gateway.engine.pin(agent, r, pinned).map_err(|e| refusal(&e))?;
                json!({"pinned": pinned})
            }
            "reflect" => {
                let verdict = body["verdict"]
                    .as_str()
                    .filter(|v| matches!(*v, "helped" | "misled" | "irrelevant"))
                    .ok_or_else(|| bad("verdict", "helped, misled or irrelevant"))?;
                detail = format!("{detail} {verdict}");
                self.op("Reflect", agent, false, json!({ verdict: [r] }))?.0
            }
            "forget" => {
                if body["confirm"].as_str() != Some(r) {
                    return Err(bad("confirm", "repeat the memory's ref to confirm that it is forgotten"));
                }
                let input = json!({"refs": {"refs": [r]}, "reason": reason.unwrap_or("forgotten from the inspector")});
                self.op("Forget", agent, false, input)?.0
            }
            _ => return Err(bad("action", "pin, unpin, reflect or forget")),
        };
        self.door.audit("ui_action", self.access, Some(agent), self.source, &detail);
        Ok(Response::json(
            200,
            &json!({"ok": true, "action": action, "ref": r, "result": result}),
        ))
    }
}

fn neighbours(rows: &[Neighbour]) -> Value {
    rows.iter()
        .map(|n| {
            json!({
                "ref": n.r#ref, "text": n.text, "valid_from": format_ms(n.valid_from),
                "valid_to": n.valid_to.map(format_ms), "recorded_at": format_ms(n.recorded_at),
                "partial": n.partial,
            })
        })
        .collect()
}

/// A memory's AMP-JSON with its neighbours, entities, thread and record of use.
fn view(v: &View) -> Value {
    let mut m = to_json(&v.memory).to_value();
    m["pinned"] = json!(v.pinned);
    m["supersedes"] = neighbours(&v.supersedes);
    m["superseded_by"] = neighbours(&v.superseded_by);
    m["contradicts"] = neighbours(&v.contradicts);
    m["session"] = v.session.as_ref().map_or(Value::Null, |s| to_json(&s.to_wire()).to_value());
    m["entities"] = v
        .entities
        .iter()
        .map(|e| {
            let role = MentionRole::try_from(e.role).unwrap_or_default().as_str_name();
            let role = role.trim_start_matches("MENTION_ROLE_").to_ascii_lowercase();
            json!({"ref": e.r#ref, "name": e.name, "kind": e.kind, "role": role})
        })
        .collect();
    m["utility"] = v
        .utility
        .map_or(Value::Null, |u| json!({"helps": u.mu(), "spread": u.sigma(), "ratings": u.obs}));
    m["feedback"] = v
        .marks
        .iter()
        .map(|f| {
            let verdict = match f.verdict {
                MarkVerdict::Harmful => "misled",
                MarkVerdict::Irrelevant => "irrelevant",
            };
            json!({"verdict": verdict, "any_question": f.any, "at": format_ms(f.at)})
        })
        .collect();
    m
}

fn graph(g: &Graph) -> Value {
    let refs: std::collections::HashMap<_, _> = g.nodes.iter().map(|n| (n.node.rid, n.node.r#ref.as_str())).collect();
    let nodes: Vec<Value> = g
        .nodes
        .iter()
        .map(|n| {
            json!({
                "ref": n.node.r#ref, "name": n.node.name, "kind": n.node.kind, "is_self": n.node.is_self,
                "memory_count": n.memories, "conflicts": n.conflicts, "relationship_summary": n.summary,
            })
        })
        .collect();
    let edges: Vec<Value> = g
        .edges
        .iter()
        .map(|e| {
            let kind = match e.kind {
                EdgeKind::RelatesTo => "relates_to",
                EdgeKind::Mentions => "mentions",
                EdgeKind::Supersedes => "supersedes",
                EdgeKind::Contradicts => "contradicts",
            };
            json!({
                "from": refs.get(&e.from), "to": refs.get(&e.to), "type": kind, "label": e.label,
                "weight": e.weight, "memory": g.refs.get(&e.memory),
            })
        })
        .collect();
    json!({"nodes": nodes, "edges": edges, "sampled_memories": g.sampled, "total_memories": g.total})
}
