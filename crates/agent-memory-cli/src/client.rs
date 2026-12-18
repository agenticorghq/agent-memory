//! The frame client (server and CLI §4.2, §7 and protocol §5, §7). Ordinary reads pipeline
//! `Hello` and `Call`. Capability-sensitive calls and writes to a known server wait for
//! the final `HelloOk`. Device-key proofs renew cached tokens using the TLS exporter or
//! the Unix socket challenge.

mod negotiation;
mod refusal;

use std::fmt;
use std::io;
use std::time::Duration;

use agent_memory_platform::signer::Signer;
use agent_memory_proto::frame::{self, FrameError, HELLO_WAIT_MS, PREFACE};
use agent_memory_proto::proof;
use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1::frame::Body;
use agent_memory_proto::v1::{self, ErrorCode, Render, Role};

use crate::env::Env;
use crate::keys;
use crate::tables::Op;
use crate::transport::{self, ConnectError, Deadline, Target, Wire};

/// The client's name in `Hello`.
pub const CLIENT: &str = concat!("agent-memory/", env!("CARGO_PKG_VERSION"));

/// How a call proves who it is.
pub enum Who<'a> {
    /// No credential: only `hello`, `schema` and enrollment.
    Anonymous,
    /// A host-injected access token (`AGENT_MEMORY_TOKEN`): no device key, no renewal.
    Host(&'a str),
    /// An enrolled device key: a cached token, renewed with a proof.
    Device {
        agent_id: &'a str,
        device_id: &'a str,
        key: &'a Signer,
    },
    /// An admin key: a proof every time, the token never cached.
    Admin { credential_id: &'a str, key: &'a Signer },
}

/// What a call needs to reach a server.
pub struct Route<'a> {
    pub env: &'a Env,
    /// The server id the identity file (or the host) expects; empty: not checked.
    pub server_id: &'a str,
    /// Tried in order; the first that is not offline answers.
    pub targets: &'a [Target],
    pub timeout: Duration,
}

/// The server's answer to a call.
pub struct Reply {
    pub hello_ok: v1::HelloOk,
    pub result: v1::Result,
    pub target: Target,
}

impl fmt::Debug for Reply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reply")
            .field("target", &self.target)
            .field("code", &self.result.code)
            .field("exit", &self.result.exit)
            .finish_non_exhaustive()
    }
}

impl Reply {
    pub fn server_id(&self) -> &str {
        self.hello_ok.output.as_ref().map_or("", |o| o.server_id.as_str())
    }

    pub fn ok(&self) -> bool {
        self.result.code == 0
    }

    pub fn unauthenticated(&self) -> bool {
        self.result.code == ErrorCode::Unauthenticated as i32
            || self
                .hello_ok
                .error
                .as_ref()
                .is_some_and(|e| e.code == ErrorCode::Unauthenticated as i32)
    }
}

/// Why a call produced no `Result`.
#[derive(Debug)]
pub enum CallError {
    /// The connection failed before a result. A write may have reached the server.
    Offline(String),
    /// The server's id or key is not the expected one: refused, never spooled.
    WrongServer(String),
    /// The server spoke out of turn or closed the connection.
    Protocol(String),
}

impl CallError {
    pub fn message(&self) -> &str {
        match self {
            CallError::Offline(m) | CallError::WrongServer(m) | CallError::Protocol(m) => m,
        }
    }
}

fn hello_frame(auth: Option<v1::hello::Auth>) -> Body {
    Body::Hello(v1::Hello {
        input: Some(v1::HelloInput {
            client: CLIENT.into(),
            protocol: vec![1],
        }),
        auth,
    })
}

fn call_frame(method: &str, request: &[u8], json: Option<&str>) -> Body {
    Body::Call(v1::Call {
        method: method.into(),
        request: if json.is_some() { Vec::new() } else { request.to_vec() },
        json_request: json.unwrap_or_default().to_string(),
    })
}

fn proof_for(who: &Who, server_id: &str, binding: &[u8], at_ms: i64, unix: bool) -> Result<v1::KeyProof, String> {
    let (key, agent, cred) = match who {
        Who::Device { agent_id, device_id, key } => (*key, *agent_id, *device_id),
        Who::Admin { credential_id, key } => (*key, "", *credential_id),
        _ => return Err("no key to sign with".into()),
    };
    let bytes = proof::auth_bytes_for(unix, server_id, binding, agent, cred, at_ms as u64);
    let signature = key.sign(&bytes).map_err(|e| e.to_string())?;
    Ok(v1::KeyProof {
        credential_id: cred.to_string(),
        agent_id: (!agent.is_empty()).then(|| agent.to_string()),
        at: Some(ms_timestamp(at_ms)),
        signature: signature.to_vec(),
        authenticator_data: None,
    })
}

/// A frame reader over a wire, with the buffer kept between reads.
struct Frames<'a> {
    wire: &'a mut Wire,
    buf: Vec<u8>,
}

impl Frames<'_> {
    fn next(&mut self, deadline: Deadline) -> Result<Option<v1::Frame>, CallError> {
        loop {
            match frame::take(&self.buf) {
                Ok(Some((f, used))) => {
                    self.buf.drain(..used);
                    return Ok(Some(f));
                }
                Ok(None) => {}
                Err(e @ (FrameError::Length(_) | FrameError::Decode)) => return Err(CallError::Protocol(e.to_string())),
            }
            let mut chunk = [0u8; 8192];
            match self.wire.read_before(&mut chunk, deadline) {
                Ok(0) => return Ok(None),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                    return Err(CallError::Offline("the server did not answer in time".into()))
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(CallError::Offline(format!("the connection failed: {e}"))),
            }
        }
    }
}

fn connect_error(e: ConnectError) -> CallError {
    match e {
        ConnectError::Offline(m) => CallError::Offline(m),
        ConnectError::WrongServer(m) => CallError::WrongServer(m),
        ConnectError::Other(m) => CallError::Protocol(m),
    }
}

/// The next call of a chain on one connection, given the result of the call that just finished
/// (`None`: the chain is over).
pub type Next<'a> = &'a mut dyn FnMut(&v1::Result) -> Option<(String, Vec<u8>)>;

/// Takes the payload of each `Event` frame of a streaming call (`AgentExport`).
pub type Events<'a> = &'a mut dyn FnMut(&[u8]);

#[derive(Clone, Copy)]
struct Request<'a> {
    method: &'a str,
    bytes: &'a [u8],
    json: Option<&'a str>,
}

impl Request<'_> {
    fn frame(self) -> Body {
        call_frame(self.method, self.bytes, self.json)
    }

    fn operation(self) -> Option<&'static Op> {
        negotiation::operation(self.method)
    }

    fn requirement(self) -> Option<negotiation::Requirement> {
        // Raw JSON is validated against the server's schema, including unknown fields.
        self.json
            .is_none()
            .then(|| negotiation::requirement(self.operation(), self.bytes))
            .flatten()
    }

    fn preflight(
        self,
        hello: &v1::HelloOk,
        who: &Who,
        require_agent: bool,
        requirement: Option<&negotiation::Requirement>,
    ) -> Result<(), v1::Result> {
        let meta = negotiation::meta(self.bytes);
        let render = meta.render.map_or_else(
            || if self.json.is_some() { Render::Json } else { Render::None },
            |value| Render::try_from(value).unwrap_or_default(),
        );
        negotiation::check_call(hello, who, self.operation(), require_agent, requirement, &meta)
            .map_err(|error| refusal::result(error, render))
    }
}

struct Progress {
    deadline: Deadline,
    write_sent: bool,
}

impl Progress {
    fn new(timeout: Duration) -> Self {
        Self {
            deadline: Deadline::new(timeout),
            write_sent: false,
        }
    }

    fn write(&mut self, wire: &mut Wire, bytes: &[u8], deadline: Deadline, writes: bool) -> Result<(), CallError> {
        deadline.remaining().map_err(|e| CallError::Offline(e.to_string()))?;
        self.write_sent |= writes;
        wire.write_before(bytes, deadline).map_err(|e| CallError::Offline(e.to_string()))
    }

    fn offline(&self, message: String) -> CallError {
        if self.write_sent {
            CallError::Offline(format!("{message}, and the write may already have committed"))
        } else {
            CallError::Offline(message)
        }
    }
}

fn hello_auth(who: &Who, token: Option<&str>, now_ms: i64) -> Option<v1::hello::Auth> {
    let (credential_id, agent_id) = match (token, who) {
        (Some(t), _) => return Some(v1::hello::Auth::AccessToken(t.into())),
        (None, Who::Host(t)) => return Some(v1::hello::Auth::AccessToken((*t).into())),
        (None, Who::Device { agent_id, device_id, .. }) => (*device_id, Some((*agent_id).into())),
        (None, Who::Admin { credential_id, .. }) => (*credential_id, None),
        (None, Who::Anonymous) => return None,
    };
    // Marker proof for the Unix socket. The signature follows the server's challenge.
    Some(v1::hello::Auth::Key(v1::KeyProof {
        credential_id: credential_id.into(),
        agent_id,
        at: Some(ms_timestamp(now_ms)),
        signature: Vec::new(),
        authenticator_data: None,
    }))
}

/// One attempt on one target.
#[allow(clippy::too_many_arguments)]
fn attempt(
    route: &Route,
    target: &Target,
    who: &Who,
    token: Option<&str>,
    request: Request<'_>,
    require_agent: bool,
    mut more: Option<Next<'_>>,
    mut events: Option<Events<'_>>,
    progress: &mut Progress,
) -> Result<Reply, CallError> {
    let hello_deadline = progress.deadline.limit(Duration::from_millis(HELLO_WAIT_MS));
    let keyed = matches!(who, Who::Device { .. } | Who::Admin { .. }) && token.is_none();
    let keyed_tls = keyed && matches!(target, Target::Tls { .. });
    let required = request.requirement();
    let writes = request.operation().is_some_and(|op| op.writes);
    let gated = require_agent || required.is_some() || (writes && !route.server_id.is_empty());

    let mut first = PREFACE.to_vec();
    let mut wire = if keyed_tls {
        let wire = transport::connect_before(target, None, hello_deadline).map_err(connect_error)?;
        let binding = wire.exporter().ok_or_else(|| CallError::Protocol("no TLS exporter".into()))?;
        let key = proof_for(who, route.server_id, &binding, route.env.now_ms(), false).map_err(CallError::Protocol)?;
        frame::put(&mut first, 0, hello_frame(Some(v1::hello::Auth::Key(key))));
        wire
    } else {
        frame::put(&mut first, 0, hello_frame(hello_auth(who, token, route.env.now_ms())));
        if !gated && !writes {
            frame::put(&mut first, 1, request.frame());
        }
        // Keep the TLS first flight for reads. For locally unpinned writes the separate
        // write below lets us tell a failed handshake from an uncertain operation.
        let piggyback = (gated || !writes).then_some(first.as_slice());
        transport::connect_before(target, piggyback, hello_deadline).map_err(connect_error)?
    };
    if keyed_tls || !wire.is_tls() || (!gated && writes) {
        if !gated && (keyed_tls || writes) {
            frame::put(&mut first, 1, request.frame());
        }
        progress.write(&mut wire, &first, hello_deadline, writes && !gated)?;
    }

    let mut rd = Frames {
        wire: &mut wire,
        buf: Vec::new(),
    };
    let mut hello_ok = None;
    let mut answered_challenge = false;
    let mut call_id = 1u64;
    let mut read_deadline = hello_deadline;
    loop {
        let Some(f) = rd.next(read_deadline)? else {
            return Err(CallError::Offline("the connection closed before the result".into()));
        };
        match f.body {
            Some(Body::HelloOk(h)) if f.id == 0 && hello_ok.is_none() => {
                if let Some(challenge) = &h.challenge {
                    if keyed_tls
                        || !keyed
                        || answered_challenge
                        || h.error.is_some()
                        || h.grant.is_some()
                        || challenge.len() != proof::BINDING_LEN
                    {
                        return Err(CallError::Protocol("the server sent an unexpected authentication challenge".into()));
                    }
                    negotiation::check_server(&h, route.server_id)?;
                    let key = proof_for(who, route.server_id, challenge, route.env.now_ms(), true).map_err(CallError::Protocol)?;
                    let bytes = frame::encode(0, Body::Auth(v1::Auth { key: Some(key) }));
                    progress.write(rd.wire, &bytes, hello_deadline, false)?;
                    answered_challenge = true;
                    continue;
                }
                negotiation::check_server(&h, route.server_id)?;
                if keyed && !keyed_tls && !answered_challenge && h.error.is_none() {
                    return Err(CallError::Protocol("the server skipped the Unix authentication challenge".into()));
                }
                if gated {
                    if let Err(result) = request.preflight(&h, who, require_agent, required.as_ref()) {
                        return Ok(Reply {
                            hello_ok: h,
                            result,
                            target: target.clone(),
                        });
                    }
                    let bytes = frame::encode(call_id, request.frame());
                    progress.write(rd.wire, &bytes, progress.deadline, writes)?;
                }
                hello_ok = Some(h);
                read_deadline = progress.deadline;
            }
            Some(Body::HelloOk(_)) => return Err(CallError::Protocol("the server sent an unexpected HelloOk".into())),
            Some(Body::Event(e)) if f.id == call_id && hello_ok.is_some() => {
                if let Some(on) = events.as_mut() {
                    on(&e.item);
                    // A stream has an idle timeout once events start arriving.
                    read_deadline = Deadline::new(route.timeout);
                }
            }
            Some(Body::Result(r)) if f.id == call_id => {
                let hello = hello_ok
                    .as_ref()
                    .ok_or_else(|| CallError::Protocol("the server sent a result before HelloOk".into()))?;
                if let Some((method, request_bytes)) = more.as_mut().and_then(|next| next(&r)) {
                    let request = Request {
                        method: &method,
                        bytes: &request_bytes,
                        json: None,
                    };
                    let required = request.requirement();
                    let writes = request.operation().is_some_and(|op| op.writes);
                    if require_agent || required.is_some() || (writes && !route.server_id.is_empty()) {
                        if let Err(result) = request.preflight(hello, who, require_agent, required.as_ref()) {
                            return Ok(Reply {
                                hello_ok: hello_ok.unwrap_or_default(),
                                result,
                                target: target.clone(),
                            });
                        }
                    }
                    call_id += 1;
                    let bytes = frame::encode(call_id, request.frame());
                    progress.write(rd.wire, &bytes, progress.deadline, writes)?;
                    continue;
                }
                return Ok(Reply {
                    hello_ok: hello_ok.unwrap_or_default(),
                    result: r,
                    target: target.clone(),
                });
            }
            Some(Body::GoAway(_)) => return Err(CallError::Protocol("the server closed the connection".into())),
            _ => {}
        }
    }
}

/// Call with the renewal rules of access §6.4. A refused cached token gets one renewal
/// with the same request and idempotency key before the route deadline.
pub fn call(route: &Route, who: &Who, method: &str, request: &[u8], json: Option<&str>) -> Result<Reply, CallError> {
    call_request(
        route,
        who,
        Request {
            method,
            bytes: request,
            json,
        },
        false,
        None,
    )
}

pub(crate) fn call_as_agent(route: &Route, who: &Who, method: &str, request: &[u8]) -> Result<Reply, CallError> {
    call_request(
        route,
        who,
        Request {
            method,
            bytes: request,
            json: None,
        },
        true,
        None,
    )
}

/// A call that streams (`AgentExport`). Each event's payload is passed to the callback.
pub fn call_stream(route: &Route, who: &Who, method: &str, request: &[u8], on_event: Events<'_>) -> Result<Reply, CallError> {
    call_request(
        route,
        who,
        Request {
            method,
            bytes: request,
            json: None,
        },
        false,
        Some(on_event),
    )
}

fn call_request(
    route: &Route,
    who: &Who,
    request: Request<'_>,
    require_agent: bool,
    mut events: Option<Events<'_>>,
) -> Result<Reply, CallError> {
    let mut progress = Progress::new(route.timeout);
    let mut last = String::from("no server address is known");
    for target in route.targets {
        let mut forward = |item: &[u8]| {
            if let Some(on) = events.as_mut() {
                on(item);
            }
        };
        match call_on(route, target, who, request, require_agent, &mut forward, &mut progress) {
            Err(CallError::Offline(message)) => {
                last = message;
                if progress.write_sent && route.server_id.is_empty() {
                    break;
                }
            }
            other => return other,
        }
    }
    Err(progress.offline(last))
}

fn call_on(
    route: &Route,
    target: &Target,
    who: &Who,
    request: Request<'_>,
    require_agent: bool,
    events: Events<'_>,
    progress: &mut Progress,
) -> Result<Reply, CallError> {
    let device = match who {
        Who::Device { agent_id, device_id, .. } => Some((*agent_id, *device_id)),
        _ => None,
    };
    if let Some((agent_id, device_id)) = device {
        if let Some(cached) = keys::cache_get_device(route.env, route.server_id, agent_id, device_id) {
            let reply = attempt(
                route,
                target,
                who,
                Some(&cached.token),
                request,
                require_agent,
                None,
                Some(&mut *events),
                progress,
            )?;
            if !reply.unauthenticated() {
                return Ok(reply);
            }
            keys::cache_remove(route.env, route.server_id, agent_id);
        }
    }
    let reply = attempt(route, target, who, None, request, require_agent, None, Some(events), progress)?;
    if let (Some((agent_id, device_id)), Some(grant), Some(hello)) = (device, &reply.hello_ok.grant, &reply.hello_ok.output) {
        if reply.hello_ok.error.is_none()
            && hello.role() == Role::Agent
            && hello.agent_id.as_deref() == Some(agent_id)
            && grant.role() == Role::Agent
            && grant.agent_id.as_deref() == Some(agent_id)
            && grant.credential_id == device_id
        {
            if let Some(exp) = &grant.expires_at {
                keys::cache_put_device(
                    route.env,
                    route.server_id,
                    agent_id,
                    device_id,
                    &grant.access_token,
                    agent_memory_proto::time::timestamp_ms(exp),
                );
            }
        }
    }
    Ok(reply)
}

/// Several calls on one connection. `next` sees each server result until it ends the
/// chain. A local refusal ends the chain and is returned to the caller.
pub fn call_chain(route: &Route, who: &Who, first: (&str, &[u8]), next: Next<'_>) -> Result<Reply, CallError> {
    let mut progress = Progress::new(route.timeout);
    let mut last = String::from("no server address is known");
    let request = Request {
        method: first.0,
        bytes: first.1,
        json: None,
    };
    for target in route.targets {
        match attempt(route, target, who, None, request, false, Some(&mut *next), None, &mut progress) {
            Err(CallError::Offline(message)) => {
                last = message;
                if progress.write_sent && route.server_id.is_empty() {
                    break;
                }
            }
            other => return other,
        }
    }
    Err(progress.offline(last))
}
