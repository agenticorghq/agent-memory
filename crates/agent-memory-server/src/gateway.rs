//! The gateway: what a connection hands each call to. It resolves the credential (an access token
//! on every call: revocation and expiry are checked on every use), answers the operations that
//! belong to the server's own layer (`hello`, `schema`, enrollment, `whoami`, `logout`, tokens,
//! devices; see `ops`), and sends every other operation to `Engine::handle`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use agent_memory_core::dispatch::reply::{self, RawRequest};
use agent_memory_core::{ApiError, Caller, CallerRole, Engine, Reply};
use agent_memory_proto::catalogue::{self, MethodSpec};
use agent_memory_proto::v1::{ErrorCode, Render, RequestMeta, ResponseMeta, ResponseStatus, Role};
use prost::Message;

use crate::auth::{Auth, AuthError, Principal};
use crate::ops;

/// What the server tells clients about itself (identity files, `hello`).
#[derive(Debug, Clone)]
pub struct ServerInfo {
    pub server_id: String,
    /// The URLs an identity file lists: `unix:default`, `tls://127.0.0.1:7720`.
    pub urls: Vec<String>,
    /// `sha256:<hex>` of the current and the next TLS key.
    pub pins: Vec<String>,
    /// `agent-memoryd/<version>`.
    pub name: String,
}

/// The transport of a connection, as far as authorization cares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transport {
    /// A Unix-domain socket whose peer was checked against the server's uid (hygiene, never an
    /// access right: nothing is approved or granted because of it, access §6.4).
    Unix { peer_uid: u32 },
    /// TLS over TCP: the peer's OS user is unknown.
    Tls,
    /// Calls made in process (the bench, tests): no transport.
    InProcess,
}

/// Facts about the connection a call arrived on.
#[derive(Debug, Clone)]
pub struct ConnInfo {
    pub transport: Transport,
    /// The peer's address or `unix`, for the pending-enrollment limits and the audit.
    pub source: String,
    /// The server's own OS user.
    pub server_uid: u32,
    /// The connection's number (0: in process); `enroll start` and an owner key's `enrollment
    /// approve` on one connection are the owner's self-approval.
    pub conn_id: u64,
}

impl ConnInfo {
    pub fn in_process() -> ConnInfo {
        ConnInfo {
            transport: Transport::InProcess,
            source: "in-process".into(),
            server_uid: agent_memory_platform::effective_uid(),
            conn_id: 0,
        }
    }
}

/// The credential a connection holds.
#[derive(Debug, Clone)]
pub enum Credential {
    Anonymous,
    /// An access token (`amt_…`), re-checked on every call.
    Token(String),
    /// A caller the embedding program vouches for (the bench, in-process tests).
    Trusted(Caller),
}

/// A request's bytes: the encoded `XRequest`, or AMP-JSON text.
#[derive(Debug, Clone, Copy)]
pub enum Payload<'a> {
    Binary(&'a [u8]),
    Json(&'a str),
}

/// Who a call is for, once its credential was resolved.
#[derive(Debug, Clone)]
pub struct Who {
    pub caller: Caller,
    pub principal: Option<Principal>,
}

impl Who {
    pub fn anonymous() -> Who {
        Who {
            caller: Caller::anonymous(),
            principal: None,
        }
    }
}

pub struct Gateway {
    pub engine: Arc<Engine>,
    pub auth: Arc<Auth>,
    pub info: ServerInfo,
    /// The model manager (P1a-A5), when the server manages the embedding model.
    #[cfg(feature = "embed")]
    pub models: Option<Arc<crate::model::ModelService>>,
    seq: AtomicU64,
    /// The data root, where uploads and import checkpoints live (P1a-A11).
    admin_dir: Option<PathBuf>,
    import_tuning: Mutex<crate::admin_import::ImportTuning>,
    running: crate::admin_import::Running,
    background: Option<Arc<crate::pipeline::Background>>,
    tls: Option<Arc<crate::identity::TlsRotation>>,
    /// Round 37: `[dogfood] log`, the record of the agents' memory use.
    dogfood: Option<Arc<crate::dogfood::Log>>,
    /// The inspector page's logins.
    ui: crate::inspect_http::session::UiSessions,
    /// Test support: every call except `hello` waits this long first, so a test can hold calls in
    /// flight to exercise cancel, deadlines, back-pressure and shutdown.
    delay: std::time::Duration,
}

impl Gateway {
    pub fn new(engine: Arc<Engine>, auth: Arc<Auth>, info: ServerInfo) -> Gateway {
        Gateway {
            engine,
            auth,
            info,
            #[cfg(feature = "embed")]
            models: None,
            seq: AtomicU64::new(1_000_000_000),
            admin_dir: None,
            import_tuning: Mutex::new(crate::admin_import::ImportTuning::default()),
            running: Default::default(),
            background: None,
            tls: None,
            dogfood: None,
            ui: Default::default(),
            delay: std::time::Duration::ZERO,
        }
    }

    /// The model manager behind `model list|install|use|gc`.
    #[cfg(feature = "embed")]
    pub fn with_models(mut self, models: Arc<crate::model::ModelService>) -> Gateway {
        self.models = Some(models);
        self
    }

    /// Test support: see the `delay` field.
    pub fn with_test_delay(mut self, delay: std::time::Duration) -> Gateway {
        self.delay = delay;
        self
    }

    /// Runs the live pipeline on a background thread after writes (the server does; the bench
    /// drives the pipeline itself).
    pub fn with_background(mut self, background: Arc<crate::pipeline::Background>) -> Gateway {
        self.background = Some(background);
        self
    }

    /// The data root: uploads and import checkpoints go below it.
    pub fn with_admin_dir(mut self, dir: PathBuf) -> Gateway {
        self.admin_dir = Some(dir);
        self
    }

    pub fn admin_dir(&self) -> Option<&Path> {
        self.admin_dir.as_deref()
    }

    /// What imports do between batches (the spec's 1,000; tests lower it and inject a kill).
    pub fn import_tuning(&self) -> crate::admin_import::ImportTuning {
        *self.import_tuning.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_import_tuning(&self, t: crate::admin_import::ImportTuning) {
        *self.import_tuning.lock().unwrap_or_else(|e| e.into_inner()) = t;
    }

    /// One import of a stream and agent at a time.
    pub(crate) fn running_guard(&self, name: &str) -> Result<crate::admin_import::RunGuard<'_>, ApiError> {
        self.running.guard(name)
    }

    /// Queues the pipeline of an agent that was written outside a call (an import).
    pub(crate) fn kick(&self, agent: &str) {
        if let Some(bg) = &self.background {
            bg.first_touch(agent);
            bg.notify(agent);
        }
    }

    /// The TLS rotation handle (`tls rotate`); without one the pins are the start-up ones.
    pub fn with_tls(mut self, tls: Arc<crate::identity::TlsRotation>) -> Gateway {
        self.tls = Some(tls);
        self
    }

    /// The pins identity files carry now: the current key's and the next key's.
    pub fn pins(&self) -> Vec<String> {
        self.tls.as_ref().map_or_else(|| self.info.pins.clone(), |t| t.pins())
    }

    /// Round 37: record recall, feedback, reflect, remember and captured prompts in `log`.
    pub fn with_dogfood(mut self, log: Arc<crate::dogfood::Log>) -> Gateway {
        self.dogfood = Some(log);
        self
    }

    /// The dogfood log, when `[dogfood] log` is on.
    pub fn dogfood(&self) -> Option<&Arc<crate::dogfood::Log>> {
        self.dogfood.as_ref()
    }

    pub fn ui(&self) -> &crate::inspect_http::session::UiSessions {
        &self.ui
    }

    /// The TLS rotation handle, when the server has a TLS identity.
    pub fn tls(&self) -> Option<&Arc<crate::identity::TlsRotation>> {
        self.tls.as_ref()
    }

    /// Hands a call to the engine, then queues the agent's pipeline after a write.
    fn engine_call(&self, who: &Who, spec: &MethodSpec, method: &str, payload: Payload<'_>) -> Reply {
        let reply = match payload {
            Payload::Binary(b) => self.engine.handle(&who.caller, method, b),
            Payload::Json(j) => self.engine.handle_json(&who.caller, method, j),
        };
        if let Some(bg) = &self.background {
            // Only the agent the engine authorized and found: a name a caller merely sends
            // (anonymous, refused or unknown) queues nothing and is never remembered.
            if let Some(agent) = reply.agent.clone() {
                bg.first_touch(&agent);
                if spec.writes && reply.ok() {
                    bg.notify(&agent);
                }
            }
        }
        reply
    }

    /// The next operation id of a server-layer operation (the engine numbers its own).
    pub(crate) fn next_op_id(&self) -> String {
        format!("s{}", self.seq.fetch_add(1, Ordering::SeqCst))
    }

    /// Resolves a credential. A token that fails is an error the caller turns into
    /// `unauthenticated` (or ignores for operations that need no credential).
    pub fn resolve(&self, cred: &Credential) -> Result<Who, AuthError> {
        match cred {
            Credential::Anonymous => Ok(Who::anonymous()),
            Credential::Token(t) => {
                let p = self.auth.check_token(t)?;
                Ok(Who {
                    caller: p.caller(),
                    principal: Some(p),
                })
            }
            Credential::Trusted(c) => Ok(Who {
                caller: c.clone(),
                principal: None,
            }),
        }
    }

    /// Handles one call. `method` is the rpc name or its full path. Every call gets exactly one
    /// reply.
    pub fn call(&self, conn: &ConnInfo, cred: &Credential, method: &str, payload: Payload<'_>) -> Reply {
        self.call_with(conn, cred, method, payload, None)
    }

    /// A call whose answer streams (`AgentExport`): `emit` takes each `ExportChunk`'s bytes and
    /// says whether the caller still wants more (false: cancelled or gone). The `Reply` is the
    /// stream's `Result`.
    pub fn call_stream(
        &self,
        conn: &ConnInfo,
        cred: &Credential,
        method: &str,
        payload: Payload<'_>,
        emit: &mut dyn FnMut(Vec<u8>) -> bool,
    ) -> Reply {
        self.call_with(conn, cred, method, payload, Some(emit))
    }

    fn call_with(
        &self,
        conn: &ConnInfo,
        cred: &Credential,
        method: &str,
        payload: Payload<'_>,
        stream: Option<&mut dyn FnMut(Vec<u8>) -> bool>,
    ) -> Reply {
        let logged = self
            .dogfood
            .as_ref()
            .zip(catalogue::by_method(method))
            .filter(|(_, s)| crate::dogfood::logged(s.name));
        let Some((log, spec)) = logged else {
            return self.call_inner(conn, cred, method, payload, stream);
        };
        let t = std::time::Instant::now();
        let reply = self.call_inner(conn, cred, method, payload, stream);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        let bytes = match payload {
            Payload::Binary(b) => Some(b.to_vec()),
            Payload::Json(j) => decode_json(spec, j).ok(),
        };
        // A dry run is somebody looking, not the agent using its memory.
        if let Some(b) = bytes.filter(|b| !peek_meta(b).dry_run) {
            log.call(spec.name, &b, &reply, ms, self.engine.now());
        }
        reply
    }

    fn call_inner(
        &self,
        conn: &ConnInfo,
        cred: &Credential,
        method: &str,
        payload: Payload<'_>,
        stream: Option<&mut dyn FnMut(Vec<u8>) -> bool>,
    ) -> Reply {
        let Some(spec) = catalogue::by_method(method) else {
            return self.engine.handle(&Caller::anonymous(), method, &[]);
        };
        if !self.delay.is_zero() && spec.name != "Hello" {
            std::thread::sleep(self.delay);
        }
        let started = std::time::Instant::now();
        let who = match self.resolve(cred) {
            Ok(w) => w,
            Err(e) if spec.role == Role::None => {
                let _ = e;
                Who::anonymous()
            }
            Err(e) => {
                self.engine
                    .telemetry()
                    .record_verb(None, spec.name, started.elapsed().as_secs_f64() * 1e3, Some("unauthenticated"));
                return self.refuse(spec, payload, unauthenticated(&e));
            }
        };
        if !ops::handled(spec) {
            if spec.role == Role::Admin && who.caller.role == CallerRole::Admin {
                let agent = match payload {
                    Payload::Binary(b) => Some(peek_meta(b).agent).filter(|a| !a.is_empty()),
                    Payload::Json(_) => None,
                };
                self.audit_admin(&who, spec, agent.as_deref(), conn);
            }
            return self.engine_call(&who, spec, method, payload);
        }
        // The server's own operations take the request as bytes.
        let bytes = match payload {
            Payload::Binary(b) => b.to_vec(),
            Payload::Json(j) => match decode_json(spec, j) {
                Ok(b) => b,
                Err(e) => {
                    self.engine.telemetry().record_verb(
                        who.caller.agent.as_deref(),
                        spec.name,
                        started.elapsed().as_secs_f64() * 1e3,
                        Some(&code_word(e.code)),
                    );
                    return self.refuse(spec, payload, e);
                }
            },
        };
        let raw = match RawRequest::decode(bytes.as_slice()) {
            Ok(r) => r,
            Err(_) => {
                self.engine.telemetry().record_verb(
                    who.caller.agent.as_deref(),
                    spec.name,
                    started.elapsed().as_secs_f64() * 1e3,
                    Some("invalid_input"),
                );
                return self.refuse(spec, payload, ApiError::invalid("input", "the request does not decode"));
            }
        };
        let meta = raw.meta.unwrap_or_default();
        let render = meta.render;
        let metric_agent = Some(meta.agent.as_str()).filter(|a| !a.is_empty()).or(who.caller.agent.as_deref());
        if let Err(e) = check_role(spec, &who, &meta) {
            self.engine.telemetry().record_verb(
                metric_agent,
                spec.name,
                started.elapsed().as_secs_f64() * 1e3,
                Some(&code_word(e.code)),
            );
            return self.finish(spec, render, Err(e));
        }
        let input = raw.input.unwrap_or_default();
        if spec.role == Role::Admin && who.caller.role == CallerRole::Admin {
            let agent = Some(meta.agent.as_str()).filter(|a| !a.is_empty());
            self.audit_admin(&who, spec, agent, conn);
        }
        let outcome = match (spec.name, stream) {
            ("AgentExport", Some(emit)) => crate::admin_export::export(self, &who, &input, emit).map(Some),
            ("AgentExport", None) => Err(ApiError::unsupported("agent export streams: call it as a stream")),
            _ => ops::run(self, conn, &who, spec, &meta, &input),
        };
        match outcome {
            Ok(Some(done)) => {
                self.engine
                    .telemetry()
                    .record_verb(metric_agent, spec.name, started.elapsed().as_secs_f64() * 1e3, None);
                self.finish(spec, render, Ok(done))
            }
            Ok(None) => self.engine_call(&who, spec, method, payload),
            Err(e) => {
                self.engine.telemetry().record_verb(
                    metric_agent,
                    spec.name,
                    started.elapsed().as_secs_f64() * 1e3,
                    Some(&code_word(e.code)),
                );
                self.finish(spec, render, Err(e))
            }
        }
    }

    /// Every admin operation is audited with the credential id and its kind (`owner`, `service`);
    /// a caller the embedding program vouches for (the bench, in-process tests) has no key.
    fn audit_admin(&self, who: &Who, spec: &MethodSpec, agent: Option<&str>, conn: &ConnInfo) {
        if who.principal.is_none() {
            return;
        }
        self.auth.audit_row(
            "admin_op",
            &crate::auth::AuditRow {
                credential: &who.caller.credential,
                agent,
                source: Some(&conn.source),
                detail: spec.cli,
            },
        );
    }

    fn refuse(&self, spec: &'static MethodSpec, payload: Payload<'_>, e: ApiError) -> Reply {
        let render = match payload {
            Payload::Binary(b) => RawRequest::decode(b).ok().and_then(|r| r.meta).and_then(|m| m.render),
            Payload::Json(j) => serde_json::from_str::<serde_json::Value>(j)
                .ok()
                .and_then(|v| v.get("meta")?.get("render")?.as_str().map(str::to_string))
                .map(|r| match r.as_str() {
                    "text" => Render::Text as i32,
                    "none" => Render::None as i32,
                    _ => Render::Json as i32,
                })
                .or(Some(Render::Json as i32)),
        };
        self.finish(spec, render, Err(e))
    }

    /// Builds the reply of a server-layer operation: the envelope, the text and AMP-JSON renders.
    pub(crate) fn finish(&self, spec: &'static MethodSpec, render: Option<i32>, result: Result<ops::Done, ApiError>) -> Reply {
        let mut meta = ResponseMeta {
            status: ResponseStatus::Completed as i32,
            operation_id: self.next_op_id(),
            ..Default::default()
        };
        let mut reply = match result {
            Ok(done) => {
                if let Some(engine) = done.meta.clone() {
                    meta = ResponseMeta {
                        operation_id: meta.operation_id,
                        ..engine
                    };
                }
                let text = (render == Some(Render::Text as i32)).then(|| if done.text.is_empty() { "ok\n".to_string() } else { done.text });
                reply::build(Some(spec), meta, None, Some(done.data), text)
            }
            Err(e) => return self.error_reply(Some(spec), render, e),
        };
        if render == Some(Render::Json as i32) {
            reply.rendered = Some(reply.to_amp_json().to_compact());
        }
        reply
    }

    /// The reply of a refused or interrupted call (`cancelled`, `deadline_exceeded`, a refused
    /// credential): the error envelope and its renders.
    pub fn error_reply(&self, spec: Option<&'static MethodSpec>, render: Option<i32>, e: ApiError) -> Reply {
        let meta = ResponseMeta {
            status: ResponseStatus::Completed as i32,
            operation_id: self.next_op_id(),
            ..Default::default()
        };
        let text = (render == Some(Render::Text as i32)).then(|| {
            let mut t = format!("error {}: {}\n", code_word(e.code), e.message);
            if !e.hint.is_empty() {
                t.push_str(&format!("hint: {}\n", e.hint));
            }
            t
        });
        let mut reply = reply::build(spec, meta, Some(e.to_wire()), None, text);
        if render == Some(Render::Json as i32) {
            reply.rendered = Some(reply.to_amp_json().to_compact());
        }
        reply
    }
}

fn code_word(code: ErrorCode) -> String {
    code.as_str_name().trim_start_matches("ERROR_CODE_").to_ascii_lowercase()
}

/// `unauthenticated` with the fix.
pub fn unauthenticated(e: &AuthError) -> ApiError {
    ApiError::new(ErrorCode::Unauthenticated, e.message()).hint("renew with the device key: agent-memory login")
}

fn decode_json(spec: &MethodSpec, json: &str) -> Result<Vec<u8>, ApiError> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|_| ApiError::invalid("input", "the request is not JSON"))?;
    agent_memory_proto::json::decode(spec.request, &value).map_err(|e| {
        let field = e.field.map(|f| f.strip_prefix("input.").map(str::to_string).unwrap_or(f));
        let mut err = ApiError::invalid(field.clone().unwrap_or_else(|| "input".into()), e.message);
        err.field = field;
        err
    })
}

/// Roles for the server-layer operations (interfaces §4): `none` for anyone; `agent` for an agent
/// credential or an admin; `admin` for an admin only, never when acting as an agent.
fn check_role(spec: &MethodSpec, who: &Who, meta: &RequestMeta) -> Result<(), ApiError> {
    if spec.role == Role::None {
        return Ok(());
    }
    match who.caller.role {
        CallerRole::Anonymous => Err(ApiError::new(ErrorCode::Unauthenticated, "no valid credential").hint("run: agent-memory login")),
        CallerRole::Agent if spec.role == Role::Admin => Err(ApiError::forbidden(format!("{} is an admin operation", spec.cli))
            .hint(format!("ask the admin to run: agent-memory {} ...", spec.cli))),
        CallerRole::Admin if spec.role == Role::Admin && meta.act_as == Some(agent_memory_proto::v1::ActAs::Agent as i32) => {
            Err(ApiError::forbidden(format!("{} is an admin operation", spec.cli)))
        }
        _ => Ok(()),
    }
}

/// The top-level `meta` field of an encoded `XRequest`, decoded alone (no copy of the input).
pub(crate) fn peek_meta(request: &[u8]) -> RequestMeta {
    use prost::encoding::decode_varint;
    let mut buf = request;
    while !buf.is_empty() {
        let Ok(key) = decode_varint(&mut buf) else { break };
        let (tag, wire) = (key >> 3, key & 7);
        match wire {
            2 => {
                let Ok(len) = decode_varint(&mut buf) else { break };
                let len = len as usize;
                if len > buf.len() {
                    break;
                }
                if tag == 1 {
                    return RequestMeta::decode(&buf[..len]).unwrap_or_default();
                }
                buf = &buf[len..];
            }
            0 => {
                if decode_varint(&mut buf).is_err() {
                    break;
                }
            }
            1 if buf.len() >= 8 => buf = &buf[8..],
            5 if buf.len() >= 4 => buf = &buf[4..],
            _ => break,
        }
    }
    RequestMeta::default()
}
