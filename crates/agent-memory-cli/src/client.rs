//! The frame client (server and CLI §4.2, §7; protocol §5, §7): one connection per call, the
//! preface, `Hello` and `Call` written together, `HelloOk` and `Result` read back. A cached token
//! is the normal case (one round trip); a device-key proof renews it (TLS: the proof signs the
//! connection's exporter, no extra round trip; Unix socket: the server's challenge, one more).

use std::io::{Read, Write};
use std::time::{Duration, Instant};

use agent_memory_platform::signer::Signer;
use agent_memory_proto::frame::{self, FrameError, HELLO_WAIT_MS, PREFACE};
use agent_memory_proto::proof;
use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1::frame::Body;
use agent_memory_proto::v1::{self, ErrorCode};

use crate::env::Env;
use crate::keys;
use crate::transport::{self, ConnectError, Target, Wire};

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
#[derive(Debug)]
pub struct Reply {
    pub hello_ok: v1::HelloOk,
    pub result: v1::Result,
    pub target: Target,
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
    /// Nobody answered in time (the offline rule): writes may be spooled.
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

fn frames(bytes: &mut Vec<u8>, frames: Vec<(u64, Body)>) {
    for (id, body) in frames {
        frame::put(bytes, id, body);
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
    fn next(&mut self) -> Result<Option<v1::Frame>, CallError> {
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
            match self.wire.read(&mut chunk) {
                Ok(0) => return Ok(None),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                    return Err(CallError::Offline("the server did not answer in time".into()))
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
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

/// One attempt on one target.
#[allow(clippy::too_many_arguments)]
fn attempt(
    route: &Route,
    target: &Target,
    who: &Who,
    token: Option<&str>,
    method: &str,
    request: &[u8],
    json: Option<&str>,
    mut more: Option<Next<'_>>,
    mut events: Option<Events<'_>>,
) -> Result<Reply, CallError> {
    let mut first = PREFACE.to_vec();
    let keyed = matches!(who, Who::Device { .. } | Who::Admin { .. }) && token.is_none();
    let call = call_frame(method, request, json);
    let mut wire;
    if keyed && matches!(target, Target::Tls { .. }) {
        // The proof signs the exporter, which exists only after the handshake.
        wire = transport::connect(target, None, route.timeout).map_err(connect_error)?;
        let binding = wire.exporter().ok_or_else(|| CallError::Protocol("no TLS exporter".into()))?;
        let key_proof = proof_for(who, route.server_id, &binding, route.env.now_ms(), false).map_err(CallError::Protocol)?;
        frames(&mut first, vec![(0, hello_frame(Some(v1::hello::Auth::Key(key_proof)))), (1, call)]);
        wire.write_all(&first).map_err(|e| CallError::Offline(e.to_string()))?;
    } else {
        let auth = match (token, who) {
            (Some(t), _) => Some(v1::hello::Auth::AccessToken(t.to_string())),
            (None, Who::Host(t)) => Some(v1::hello::Auth::AccessToken((*t).to_string())),
            // The Unix socket: a marker proof; the server answers with its challenge.
            (None, Who::Device { agent_id, device_id, .. }) => Some(v1::hello::Auth::Key(v1::KeyProof {
                credential_id: (*device_id).to_string(),
                agent_id: Some((*agent_id).to_string()),
                at: Some(ms_timestamp(route.env.now_ms())),
                signature: Vec::new(),
                authenticator_data: None,
            })),
            (None, Who::Admin { credential_id, .. }) => Some(v1::hello::Auth::Key(v1::KeyProof {
                credential_id: (*credential_id).to_string(),
                agent_id: None,
                at: Some(ms_timestamp(route.env.now_ms())),
                signature: Vec::new(),
                authenticator_data: None,
            })),
            (None, Who::Anonymous) => None,
        };
        frames(&mut first, vec![(0, hello_frame(auth)), (1, call)]);
        wire = transport::connect(target, Some(&first), route.timeout).map_err(connect_error)?;
        if !wire.is_tls() {
            wire.write_all(&first).map_err(|e| CallError::Offline(e.to_string()))?;
        }
    }
    wire.set_read_timeout(Some(Duration::from_millis(HELLO_WAIT_MS)));
    let mut rd = Frames {
        wire: &mut wire,
        buf: Vec::new(),
    };
    let mut hello_ok: Option<v1::HelloOk> = None;
    let started = Instant::now();
    let mut answered_challenge = false;
    let mut call_id = 1u64;
    loop {
        let Some(f) = rd.next()? else {
            return Err(CallError::Offline("the connection closed before the result".into()));
        };
        match f.body {
            Some(Body::HelloOk(h)) => {
                if let (Some(challenge), false, true) = (&h.challenge, answered_challenge, keyed) {
                    // The Unix socket's challenge: sign it and answer with an `Auth` frame.
                    let key_proof = proof_for(who, route.server_id, challenge, route.env.now_ms(), true).map_err(CallError::Protocol)?;
                    let bytes = frame::encode(0, Body::Auth(v1::Auth { key: Some(key_proof) }));
                    rd.wire.write_all(&bytes).map_err(|e| CallError::Offline(e.to_string()))?;
                    answered_challenge = true;
                    continue;
                }
                if hello_ok.is_none() {
                    let server = h.output.as_ref().map_or("", |o| o.server_id.as_str());
                    if !route.server_id.is_empty() && !server.is_empty() && server != route.server_id {
                        return Err(CallError::WrongServer(format!(
                            "the server is {server}, the identity file says {}",
                            route.server_id
                        )));
                    }
                }
                hello_ok = Some(h);
                // Past HelloOk the call has the caller's time to finish.
                rd.wire.set_read_timeout(Some(
                    route.timeout.saturating_sub(started.elapsed()).max(Duration::from_millis(100)),
                ));
            }
            Some(Body::Event(e)) if f.id == call_id => {
                if let Some(on) = events.as_mut() {
                    on(&e.item);
                }
                // A stream lives as long as it makes progress: each event restarts the wait.
                rd.wire.set_read_timeout(Some(route.timeout));
            }
            Some(Body::Result(r)) if f.id == call_id => {
                if let Some(next) = more.as_mut() {
                    if let Some((m, req)) = next(&r) {
                        call_id += 1;
                        let bytes = frame::encode(call_id, call_frame(&m, &req, None));
                        rd.wire.write_all(&bytes).map_err(|e| CallError::Offline(e.to_string()))?;
                        continue;
                    }
                }
                let hello_ok = hello_ok.unwrap_or_default();
                return Ok(Reply {
                    hello_ok,
                    result: r,
                    target: target.clone(),
                });
            }
            Some(Body::GoAway(g)) => return Err(CallError::Protocol(format!("the server closed the connection: {}", g.reason))),
            _ => {}
        }
    }
}

/// A call with the renewal rules of access §6.4: a cached token first; when it is missing, expired
/// or revoked, one renewal with the device key and the same request (the same idempotency key).
/// The grant's token is cached for the next process.
pub fn call(route: &Route, who: &Who, method: &str, request: &[u8], json: Option<&str>) -> Result<Reply, CallError> {
    let mut last: Option<CallError> = None;
    for target in route.targets {
        match call_on(route, target, who, method, request, json, None) {
            Err(CallError::Offline(m)) => last = Some(CallError::Offline(m)),
            other => return other,
        }
    }
    Err(last.unwrap_or_else(|| CallError::Offline("no server address is known".into())))
}

/// A call that streams (`AgentExport`): `on_event` gets each event's payload as it arrives, and the
/// reply is the stream's `Result`. The first target that answers serves the whole stream.
pub fn call_stream(route: &Route, who: &Who, method: &str, request: &[u8], on_event: Events<'_>) -> Result<Reply, CallError> {
    let mut last: Option<CallError> = None;
    for target in route.targets {
        match call_on(route, target, who, method, request, None, Some(&mut *on_event)) {
            Err(CallError::Offline(m)) => last = Some(CallError::Offline(m)),
            other => return other,
        }
    }
    Err(last.unwrap_or_else(|| CallError::Offline("no server address is known".into())))
}

fn call_on(
    route: &Route,
    target: &Target,
    who: &Who,
    method: &str,
    request: &[u8],
    json: Option<&str>,
    mut events: Option<Events<'_>>,
) -> Result<Reply, CallError> {
    let cache_key = match who {
        Who::Device { agent_id, .. } => Some(*agent_id),
        _ => None,
    };
    let mut forward = |item: &[u8]| {
        if let Some(on) = events.as_mut() {
            on(item);
        }
    };
    if let Some(who_id) = cache_key {
        if let Some(cached) = keys::cache_get(route.env, route.server_id, who_id) {
            let reply = attempt(
                route,
                target,
                who,
                Some(&cached.token),
                method,
                request,
                json,
                None,
                Some(&mut forward),
            )?;
            if !reply.unauthenticated() {
                return Ok(reply);
            }
            keys::cache_remove(route.env, route.server_id, who_id);
        }
    }
    let reply = attempt(route, target, who, None, method, request, json, None, Some(&mut forward))?;
    if let (Some(who_id), Some(grant)) = (cache_key, reply.hello_ok.grant.as_ref()) {
        if let Some(exp) = &grant.expires_at {
            keys::cache_put(
                route.env,
                route.server_id,
                who_id,
                &grant.access_token,
                agent_memory_proto::time::timestamp_ms(exp),
            );
        }
    }
    Ok(reply)
}

/// Several calls on one connection (the owner's self-approval, access §6.3: `enroll start`, then
/// `enrollment approve` with an admin token, then `enroll poll`): `first` goes with `Hello`, and
/// `next` is asked for the following call after each result. The reply is the last call's.
pub fn call_chain(route: &Route, who: &Who, first: (&str, &[u8]), next: Next<'_>) -> Result<Reply, CallError> {
    let mut last: Option<CallError> = None;
    for target in route.targets {
        // Each target restarts the chain, so the callback sees every chain from its first result.
        match attempt(route, target, who, None, first.0, first.1, None, Some(&mut *next), None) {
            Err(CallError::Offline(m)) => last = Some(CallError::Offline(m)),
            other => return other,
        }
    }
    Err(last.unwrap_or_else(|| CallError::Offline("no server address is known".into())))
}
