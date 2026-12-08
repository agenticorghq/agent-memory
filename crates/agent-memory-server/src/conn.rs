//! The connection state machine (protocol §6, §10; server and CLI §4.2), one per accepted Unix
//! or TLS connection, the same for both:
//!
//! ```text
//! Accepted -> (preface) -> AwaitHello -> Ready | Unauthenticated | Challenged -> ... -> Closed
//! ```
//!
//! A reader thread parses frames in order and never waits for `HelloOk` before taking the next
//! frame (a pipelined `Hello` and `Call` need one round trip). Calls run on the worker pool, up to
//! 64 per connection (beyond that the reader stops reading: back-pressure), a connection's writes
//! in order on a serial queue, its reads in parallel; results come back by id. A writer thread owns
//! the write half. Every call gets exactly one `Result`: its own, or `cancelled` after a `Cancel`,
//! or `deadline_exceeded` after `RequestMeta.deadline_ms`, whichever claims it first; a write that
//! started is never answered early. Protocol errors send `GoAway` and close.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use agent_memory_core::ApiError;
use agent_memory_proto::catalogue::{self, MethodSpec};
use agent_memory_proto::frame::{self, ClientSequence, Incoming, Preface, ReadError, Reader};
use agent_memory_proto::proof;
use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1::frame::Body;
use agent_memory_proto::v1::{self, ErrorCode};

use crate::admit::Admission;
use crate::auth::AuthError;
use crate::gateway::{self, ConnInfo, Credential, Gateway, Payload};
use crate::ops;
use crate::pool::{CallState, Pool, SerialQueue, Slots, TimerKey, Timers};

/// The limits of a server, with the protocol's values as defaults (overridable for tests).
#[derive(Debug, Clone)]
pub struct Limits {
    /// No preface within this long: a silent close.
    pub preface_timeout: Duration,
    /// No call in flight for this long: `GoAway{"idle"}`.
    pub idle: Duration,
    /// In-flight calls get this long to finish at shutdown.
    pub drain: Duration,
    /// Calls in flight per connection.
    pub max_in_flight: usize,
    /// Worker threads that run calls.
    pub workers: usize,
    /// Live connections (Unix and TLS together); over this a new one is closed before a thread is
    /// spawned. `0`: no cap.
    pub max_connections: usize,
    /// Live connections per peer IP (TLS). `0`: no cap.
    pub max_connections_per_ip: usize,
    /// From accept to the first `Hello` (the TLS handshake included): a silent close after it.
    pub hello_deadline: Duration,
    /// The longest `deadline_ms` honoured; a larger one is clamped to it.
    pub max_call_deadline: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            preface_timeout: Duration::from_millis(frame::PREFACE_TIMEOUT_MS),
            idle: Duration::from_millis(frame::IDLE_MS),
            drain: Duration::from_millis(frame::DRAIN_MS),
            max_in_flight: frame::MAX_IN_FLIGHT,
            workers: std::thread::available_parallelism().map_or(8, |n| (n.get() * 2).max(8)),
            max_connections: 1024,
            max_connections_per_ip: 64,
            hello_deadline: Duration::from_secs(10),
            max_call_deadline: Duration::from_secs(3600),
        }
    }
}

/// What the connection state machine needs from the socket under it.
pub trait SocketControl: Send + Sync {
    fn set_read_timeout(&self, t: Option<Duration>);
    /// Stops reads (a blocked read returns); writes stay possible.
    fn shutdown_read(&self);
    /// Closes both directions.
    fn shutdown_both(&self);
}

/// How a client proves a key on this connection.
#[derive(Clone)]
pub enum Binding {
    /// TLS: the exporter value (computed at the handshake).
    Exporter([u8; 32]),
    /// The Unix socket: a challenge the server sends.
    Challenge,
}

/// Everything connections share.
pub struct Shared {
    pub gateway: Arc<Gateway>,
    pub limits: Limits,
    pub pool: Arc<Pool>,
    pub timers: Arc<Timers>,
    pub admission: Arc<Admission>,
    pub draining: AtomicBool,
    conns: Mutex<HashMap<u64, Arc<Conn>>>,
    next_conn: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Shared {
    pub fn new(gateway: Arc<Gateway>, limits: Limits) -> Arc<Shared> {
        let pool = Pool::new(limits.workers, "calls");
        Arc::new(Shared {
            admission: Admission::new(limits.max_connections, limits.max_connections_per_ip),
            gateway,
            limits,
            pool,
            timers: Timers::start(),
            draining: AtomicBool::new(false),
            conns: Mutex::new(HashMap::new()),
            next_conn: AtomicU64::new(1),
        })
    }

    /// Live connections.
    pub fn connection_count(&self) -> usize {
        lock(&self.conns).len()
    }

    /// Graceful shutdown (server and CLI §6.3): `GoAway{shutdown, last_call_id}` to every
    /// connection, stop taking calls, let the in-flight ones finish (the connections wait up to
    /// `limits.drain`). Returns when every connection has closed or the drain time is over.
    pub fn shutdown(&self) {
        self.draining.store(true, Ordering::SeqCst);
        let conns: Vec<Arc<Conn>> = lock(&self.conns).values().cloned().collect();
        for c in &conns {
            c.begin_drain();
        }
        let deadline = Instant::now() + self.limits.drain + Duration::from_millis(500);
        while Instant::now() < deadline && self.connection_count() > 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        for c in lock(&self.conns).values() {
            c.ctl.shutdown_both();
        }
    }
}

/// Bytes queued for the writer thread and not yet written: a streaming call waits while a client
/// that reads slowly has this much in flight, so an export never fills the server's memory.
struct Backlog {
    bytes: Mutex<usize>,
    cv: Condvar,
    closed: AtomicBool,
}

/// What a streaming call may have queued ahead of the writer.
const BACKLOG_LIMIT: usize = 4 << 20;

impl Backlog {
    fn new() -> Arc<Backlog> {
        Arc::new(Backlog {
            bytes: Mutex::new(0),
            cv: Condvar::new(),
            closed: AtomicBool::new(false),
        })
    }

    fn add(&self, n: usize) {
        *lock(&self.bytes) += n;
    }

    fn sub(&self, n: usize) {
        let mut g = lock(&self.bytes);
        *g = g.saturating_sub(n);
        self.cv.notify_all();
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.cv.notify_all();
    }

    /// Waits until less than the limit is queued; false when the connection closed, or the
    /// writer made no progress for a minute.
    fn wait_below(&self, limit: usize) -> bool {
        let mut g = lock(&self.bytes);
        let mut waited = Duration::ZERO;
        while *g >= limit {
            if self.closed.load(Ordering::SeqCst) || waited >= Duration::from_secs(60) {
                return false;
            }
            let step = Duration::from_millis(200);
            g = self.cv.wait_timeout(g, step).unwrap_or_else(|e| e.into_inner()).0;
            waited += step;
        }
        !self.closed.load(Ordering::SeqCst)
    }
}

enum Out {
    Bytes(Vec<u8>),
    /// Flush, then close the socket.
    Close,
}

/// The authentication state of a connection.
#[derive(Clone)]
enum AuthState {
    /// No valid credential (calls other than hello, schema and enrollment answer `unauthenticated`).
    Anonymous,
    Token(String),
    /// `HelloOk.challenge` sent; waiting for `Auth`. Calls are held until it arrives.
    Challenged {
        challenge: [u8; 32],
    },
    /// No common protocol major.
    VersionRefused,
}

#[derive(Default)]
struct Gate {
    draining: bool,
    last_call: u64,
}

/// A connection, shared with its calls.
pub struct Conn {
    shared: Arc<Shared>,
    info: ConnInfo,
    binding: Binding,
    ctl: Box<dyn SocketControl>,
    tx: Sender<Out>,
    backlog: Arc<Backlog>,
    auth: Mutex<AuthState>,
    gate: Mutex<Gate>,
    calls: Mutex<HashMap<u64, Arc<Pending>>>,
    slots: Slots,
    writes: Arc<SerialQueue>,
    last_activity: Mutex<Instant>,
    /// When the first `Hello` is due.
    hello_by: Instant,
}

struct Pending {
    /// The call's deadline timer, cancelled when the call ends.
    timer: Mutex<Option<TimerKey>>,
    state: Arc<CallState>,
    spec: Option<&'static MethodSpec>,
    render: Option<i32>,
}

impl Conn {
    fn send(&self, id: u64, body: Body) {
        let bytes = frame::encode(id, body);
        self.backlog.add(bytes.len());
        let _ = self.tx.send(Out::Bytes(bytes));
    }

    /// One `Event` of a streaming call; false when the connection cannot take it any more.
    fn send_event(&self, id: u64, item: Vec<u8>) -> bool {
        if !self.backlog.wait_below(BACKLOG_LIMIT) {
            return false;
        }
        self.send(id, Body::Event(v1::Event { item }));
        true
    }

    fn touch(&self) {
        *lock(&self.last_activity) = Instant::now();
    }

    /// The server is shutting down: stop taking calls and tell the client.
    fn begin_drain(&self) {
        let last = {
            let mut g = lock(&self.gate);
            if g.draining {
                return;
            }
            g.draining = true;
            g.last_call
        };
        self.send(0, frame::go_away("shutdown", last));
        self.ctl.shutdown_read();
    }

    fn go_away_and_close(&self, reason: String, last_call: u64) {
        self.send(0, frame::go_away(reason, last_call));
        let _ = self.tx.send(Out::Close);
    }

    // ---- hello and auth -----------------------------------------------------------------------

    fn hello_ok(
        &self,
        principal: Option<&crate::auth::Principal>,
        challenge: Option<Vec<u8>>,
        grant: Option<v1::Grant>,
        error: Option<v1::Error>,
    ) {
        let output = ops::hello_output(&self.shared.gateway, principal);
        self.send(
            0,
            Body::HelloOk(v1::HelloOk {
                output: Some(output),
                challenge,
                grant,
                error,
            }),
        );
    }

    fn handle_hello(&self, hello: v1::Hello) {
        let gw = &self.shared.gateway;
        let protocol = hello.input.as_ref().map(|i| i.protocol.clone()).unwrap_or_default();
        if !ops::protocol_ok(&protocol) {
            *lock(&self.auth) = AuthState::VersionRefused;
            let e = ApiError::new(ErrorCode::VersionUnsupported, "no common protocol major: this server speaks 1");
            self.hello_ok(None, None, None, Some(e.to_wire()));
            return;
        }
        match hello.auth {
            None => {
                *lock(&self.auth) = AuthState::Anonymous;
                self.hello_ok(None, None, None, None);
            }
            Some(v1::hello::Auth::AccessToken(token)) => match gw.auth.check_token(&token) {
                Ok(p) => {
                    *lock(&self.auth) = AuthState::Token(token);
                    self.hello_ok(Some(&p), None, None, None);
                }
                Err(e) => {
                    // The token stays the connection's credential: every call re-checks it and
                    // answers `unauthenticated` with the reason (expired, revoked), while
                    // `hello`, `schema` and enrollment still work.
                    *lock(&self.auth) = AuthState::Token(token);
                    self.hello_ok(None, None, None, Some(gateway::unauthenticated(&e).to_wire()));
                }
            },
            Some(v1::hello::Auth::Key(p)) => match &self.binding {
                Binding::Exporter(exporter) => self.finish_key_proof(&p, exporter, false),
                Binding::Challenge => {
                    let challenge = crate::util::random::<32>();
                    *lock(&self.auth) = AuthState::Challenged { challenge };
                    self.hello_ok(None, Some(challenge.to_vec()), None, None);
                }
            },
        }
    }

    /// A key proof over `binding`: on success the connection holds a fresh token and the client
    /// gets it as `HelloOk.grant`.
    fn finish_key_proof(&self, p: &v1::KeyProof, binding: &[u8], unix: bool) {
        let gw = &self.shared.gateway;
        match gw.auth.verify_proof_on(p, binding, unix) {
            Ok(who) => {
                let issued = match gw.auth.issue_for(&who) {
                    Ok(i) => i,
                    Err(e) => {
                        *lock(&self.auth) = AuthState::Anonymous;
                        let err = ApiError::new(ErrorCode::Internal, e.message());
                        self.hello_ok(None, None, None, Some(err.to_wire()));
                        return;
                    }
                };
                let principal = gw.auth.check_token(&issued.token).ok();
                *lock(&self.auth) = AuthState::Token(issued.token.clone());
                // An admin token is bound to the connection that proved the key (access 6.5): it
                // is never sent out, so it cannot be used anywhere else.
                let is_admin = issued.role == v1::Role::Admin;
                let grant = (!is_admin).then(|| v1::Grant {
                    access_token: issued.token,
                    expires_at: Some(ms_timestamp(issued.expires_at_ms)),
                    role: issued.role as i32,
                    agent_id: issued.agent.clone(),
                    credential_id: issued.credential_id.clone(),
                });
                self.hello_ok(principal.as_ref(), None, grant, None);
            }
            Err(e) => {
                *lock(&self.auth) = AuthState::Anonymous;
                if !matches!(e, AuthError::UnknownCredential) {
                    gw.auth.audit("proof_failed", &p.credential_id, &e.message());
                }
                self.hello_ok(None, None, None, Some(gateway::unauthenticated(&e).to_wire()));
            }
        }
    }

    /// `Auth` answers a Unix-socket challenge. Returns whether calls were being held for it.
    fn handle_auth(&self, auth: v1::Auth) -> bool {
        let challenge = match &*lock(&self.auth) {
            AuthState::Challenged { challenge } => *challenge,
            _ => return false,
        };
        match auth.key {
            Some(p) => {
                debug_assert_eq!(challenge.len(), proof::BINDING_LEN);
                self.finish_key_proof(&p, &challenge, true);
            }
            None => {
                *lock(&self.auth) = AuthState::Anonymous;
                let e = ApiError::new(ErrorCode::Unauthenticated, "the auth frame carries no key proof");
                self.hello_ok(None, None, None, Some(e.to_wire()));
            }
        }
        true
    }

    // ---- calls --------------------------------------------------------------------------------

    fn dispatch(self: &Arc<Self>, id: u64, call: v1::Call) {
        {
            let mut g = lock(&self.gate);
            if g.draining {
                return; // not processed: GoAway said so, and the client retries
            }
            g.last_call = id;
        }
        self.slots.acquire();
        let spec = catalogue::by_method(&call.method);
        let meta = gateway::peek_meta(&call.request);
        let write = spec.is_some_and(|s| s.writes);
        let state = CallState::new(write);
        let pending = Arc::new(Pending {
            timer: Mutex::new(None),
            state: state.clone(),
            spec,
            render: meta.render,
        });
        lock(&self.calls).insert(id, pending.clone());
        if let Some(ms) = meta.deadline_ms.filter(|ms| *ms > 0) {
            let weak: Weak<Conn> = Arc::downgrade(self);
            let wait = Duration::from_millis(u64::from(ms)).min(self.shared.limits.max_call_deadline);
            let key = self.shared.timers.at(Instant::now() + wait, move || {
                if let Some(c) = weak.upgrade() {
                    c.answer_early(id, ErrorCode::DeadlineExceeded, "the call's deadline passed before it finished");
                }
            });
            *lock(&pending.timer) = Some(key);
        }
        let conn = self.clone();
        let cred = match &*lock(&self.auth) {
            AuthState::Token(t) => Credential::Token(t.clone()),
            AuthState::VersionRefused => {
                let reply = self.version_refused(spec, meta.render);
                // Refused without running: take the call, answer it, free its slot.
                let _ = state.start();
                self.finish_call(id, &state, reply);
                return;
            }
            _ => Credential::Anonymous,
        };
        let job = move || {
            if !state.start() {
                // Answered while it waited (cancelled, or its deadline passed): never runs.
                conn.end_call(id);
                return;
            }
            let payload = if call.request.is_empty() && !call.json_request.is_empty() {
                Payload::Json(&call.json_request)
            } else {
                Payload::Binary(&call.request)
            };
            let reply = if spec.is_some_and(|s| s.streaming) {
                let (sender, st) = (conn.clone(), state.clone());
                conn.shared
                    .gateway
                    .call_stream(&conn.info, &cred, &call.method, payload, &mut |item| {
                        !st.is_answered() && sender.send_event(id, item)
                    })
            } else {
                conn.shared.gateway.call(&conn.info, &cred, &call.method, payload)
            };
            conn.finish_call(id, &state, reply);
        };
        if write {
            self.writes.push(&self.shared.pool, job);
        } else {
            self.shared.pool.submit(job);
        }
    }

    fn version_refused(&self, spec: Option<&'static MethodSpec>, render: Option<i32>) -> agent_memory_core::Reply {
        let e = ApiError::new(ErrorCode::VersionUnsupported, "no common protocol major: this server speaks 1");
        self.shared.gateway.error_reply(spec, render, e)
    }

    /// Sends the call's result if it is still the call's to send, then frees its slot.
    fn finish_call(&self, id: u64, state: &Arc<CallState>, reply: agent_memory_core::Reply) {
        if state.finish() {
            self.send_result(id, reply);
        }
        self.end_call(id);
    }

    fn end_call(&self, id: u64) {
        let ended = lock(&self.calls).remove(&id);
        if let Some(key) = ended.and_then(|p| lock(&p.timer).take()) {
            self.shared.timers.cancel(key);
        }
        self.touch();
        self.slots.release();
    }

    fn send_result(&self, id: u64, reply: agent_memory_core::Reply) {
        let omit_response = reply.rendered.is_some() && reply.code.is_none();
        let result = v1::Result {
            response: if omit_response { Vec::new() } else { reply.response },
            rendered: reply.rendered.map(String::into_bytes).unwrap_or_default(),
            exit: reply.exit as i32,
            code: reply.code.map_or(0, |c| c as i32),
        };
        self.send(id, Body::Result(result));
    }

    /// A `Cancel` or a deadline: answers now when that is still possible.
    fn answer_early(&self, id: u64, code: ErrorCode, message: &str) {
        let pending = lock(&self.calls).get(&id).cloned();
        let Some(p) = pending else { return };
        if p.state.claim_early() {
            let reply = self.shared.gateway.error_reply(p.spec, p.render, ApiError::new(code, message));
            self.send_result(id, reply);
        }
    }

    // ---- the reader loop ----------------------------------------------------------------------

    fn serve_frames<R: Read>(self: &Arc<Self>, reader: &mut Reader<R>, seq: &mut ClientSequence) {
        let mut held: Vec<(u64, v1::Call)> = Vec::new();
        let mut hello_seen = false;
        loop {
            let mut remaining = self.shared.limits.idle.saturating_sub(lock(&self.last_activity).elapsed());
            if !hello_seen {
                // The whole of accept, handshake and `Hello` has one deadline.
                let left = self.hello_by.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    self.go_away_and_close("hello_timeout".into(), seq.last_call_id());
                    return;
                }
                remaining = remaining.min(left);
            }
            self.ctl.set_read_timeout(Some(remaining.max(Duration::from_millis(1))));
            let frame = match reader.next() {
                Ok(Some(f)) => f,
                Ok(None) => return,
                Err(e) if e.is_timeout() => {
                    if self.slots.in_flight() == 0 && lock(&self.last_activity).elapsed() >= self.shared.limits.idle {
                        self.go_away_and_close("idle".into(), seq.last_call_id());
                        return;
                    }
                    continue;
                }
                Err(ReadError::Frame(e)) => {
                    self.go_away_and_close(format!("protocol_error: {e}"), seq.last_call_id());
                    return;
                }
                Err(_) => return,
            };
            self.touch();
            let incoming = match seq.accept(frame) {
                Ok(i) => i,
                Err(e) => {
                    self.go_away_and_close(e.reason(), seq.last_call_id());
                    return;
                }
            };
            match incoming {
                Incoming::Hello(h) => {
                    hello_seen = true;
                    self.handle_hello(h);
                }
                Incoming::Auth(a) => {
                    if self.handle_auth(a) {
                        for (id, call) in held.drain(..) {
                            self.dispatch(id, call);
                        }
                    }
                }
                Incoming::Cancel { id } => self.answer_early(id, ErrorCode::Cancelled, "the call was cancelled"),
                Incoming::Call { id, call } => {
                    if matches!(&*lock(&self.auth), AuthState::Challenged { .. }) {
                        // "Holds Call id 1 until Auth" (protocol §7.4), at most as many as the
                        // connection may have in flight; a call beyond that is refused `busy`.
                        lock(&self.gate).last_call = id;
                        if held.len() + self.slots.in_flight() >= self.shared.limits.max_in_flight {
                            let spec = catalogue::by_method(&call.method);
                            let render = gateway::peek_meta(&call.request).render;
                            let reply = self.shared.gateway.error_reply(spec, render, ApiError::busy(1_000));
                            self.send_result(id, reply);
                        } else {
                            held.push((id, call));
                        }
                    } else {
                        self.dispatch(id, call);
                    }
                }
            }
        }
    }
}

/// Serves one connection until it closes. `reader` and `writer` are the two halves of the stream
/// (the TLS layer, when there is one, is inside them); `ctl` controls the socket under them.
pub fn serve<R, W>(shared: Arc<Shared>, info: ConnInfo, binding: Binding, reader: R, writer: W, ctl: Box<dyn SocketControl>)
where
    R: Read,
    W: Write + Send + 'static,
{
    let hello_by = Instant::now() + shared.limits.hello_deadline;
    serve_by(shared, info, binding, reader, writer, ctl, hello_by);
}

/// [`serve`] with the instant by which the first `Hello` is due (a TLS connection counts its
/// handshake in it).
pub fn serve_by<R, W>(
    shared: Arc<Shared>,
    mut info: ConnInfo,
    binding: Binding,
    reader: R,
    writer: W,
    ctl: Box<dyn SocketControl>,
    hello_by: Instant,
) where
    R: Read,
    W: Write + Send + 'static,
{
    let (tx, rx) = channel::<Out>();
    let backlog = Backlog::new();
    let id = shared.next_conn.fetch_add(1, Ordering::SeqCst);
    info.conn_id = id;
    let conn = Arc::new(Conn {
        slots: Slots::new(shared.limits.max_in_flight),
        shared: shared.clone(),
        info,
        binding,
        ctl,
        tx,
        backlog: backlog.clone(),
        auth: Mutex::new(AuthState::Anonymous),
        gate: Mutex::new(Gate::default()),
        calls: Mutex::new(HashMap::new()),
        writes: Arc::new(SerialQueue::default()),
        last_activity: Mutex::new(Instant::now()),
        hello_by,
    });
    let writer_conn = Arc::downgrade(&conn);
    let writer_thread = std::thread::Builder::new()
        .name(format!("conn-{id}-w"))
        .spawn(move || write_loop(rx, writer, writer_conn, backlog))
        .expect("spawn a writer thread");
    lock(&shared.conns).insert(id, conn.clone());
    if shared.draining.load(Ordering::SeqCst) {
        conn.begin_drain();
    }

    let mut reader = Reader::new(reader);
    let mut seq = ClientSequence::new();
    conn.ctl.set_read_timeout(Some(shared.limits.preface_timeout));
    match reader.read_preface() {
        Ok(Preface::Complete) => conn.serve_frames(&mut reader, &mut seq),
        Ok(Preface::UnsupportedFormat(_)) => {
            let _ = conn.tx.send(Out::Bytes(frame::format_unsupported()));
        }
        // Wrong magic, no preface in time, or a broken transport: close without a word.
        Ok(_) | Err(_) => {}
    }
    // Let the calls in flight finish (writes first, 5 s at most), then close.
    conn.slots.wait_idle(shared.limits.drain);
    let _ = conn.tx.send(Out::Close);
    let _ = writer_thread.join();
    conn.ctl.shutdown_both();
    lock(&shared.conns).remove(&id);
}

fn write_loop<W: Write>(rx: Receiver<Out>, mut writer: W, conn: Weak<Conn>, backlog: Arc<Backlog>) {
    let mut buf: Vec<u8> = Vec::new();
    'outer: while let Ok(first) = rx.recv() {
        let mut closing = false;
        match first {
            Out::Bytes(b) => buf.extend_from_slice(&b),
            Out::Close => closing = true,
        }
        // Everything already queued goes out in one write.
        while !closing {
            match rx.try_recv() {
                Ok(Out::Bytes(b)) => buf.extend_from_slice(&b),
                Ok(Out::Close) => closing = true,
                Err(_) => break,
            }
        }
        if !buf.is_empty() {
            if writer.write_all(&buf).and_then(|()| writer.flush()).is_err() {
                backlog.close();
                if let Some(c) = conn.upgrade() {
                    c.ctl.shutdown_both();
                }
                break 'outer;
            }
            backlog.sub(buf.len());
            buf.clear();
        }
        if closing {
            break;
        }
    }
    backlog.close();
    if let Some(c) = conn.upgrade() {
        c.ctl.shutdown_both();
    }
}

/// The socket controls of the two transports.
pub struct StreamControl<S> {
    pub stream: S,
}

impl SocketControl for StreamControl<std::os::unix::net::UnixStream> {
    fn set_read_timeout(&self, t: Option<Duration>) {
        let _ = self.stream.set_read_timeout(t);
    }
    fn shutdown_read(&self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Read);
    }
    fn shutdown_both(&self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

impl SocketControl for StreamControl<std::net::TcpStream> {
    fn set_read_timeout(&self, t: Option<Duration>) {
        let _ = self.stream.set_read_timeout(t);
    }
    fn shutdown_read(&self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Read);
    }
    fn shutdown_both(&self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}
