//! Compatibility at the authenticated AMP boundary.
#![forbid(unsafe_code)]

mod support;

use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use agent_memory_cli::client::{self, CallError, Reply, Route, Who};
use agent_memory_cli::transport::Target;
use agent_memory_cli::{identity, keys, Env};
use agent_memory_core::dispatch::reply::RawResponse;
use agent_memory_platform::signer::Signer;
use agent_memory_proto::frame::{self, Preface, Reader};
use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1::frame::Body;
use agent_memory_proto::v1::{self, ErrorCode, ExitClass, Role};
use prost::Message;
use support::{method, request, run_cli, temp_root, Opts, World};

const WAIT: Duration = Duration::from_secs(3);
const QUIET: Duration = Duration::from_millis(30);
const SERVER: &str = "srv_compat";
const AGENT: &str = "agt_compat";
const TOKEN: &str = "amt_synthetic_compat";

// Read exactly through the last parsed frame so the quiet check can see even a partial Call.
struct Bytewise(UnixStream);

impl Read for Bytewise {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let len = buf.len().min(1);
        self.0.read(&mut buf[..len])
    }
}

type Wire = Reader<Bytewise>;

struct Peer {
    dir: PathBuf,
    env: Env,
    target: [Target; 1],
    listener: UnixListener,
}

impl Peer {
    fn new() -> Self {
        let dir = temp_root("compat");
        let sock = dir.join("s.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut env = Env::isolated(&dir.join("cli"), dir.clone());
        env.default_socket = sock.clone();
        env.set("AGENT_MEMORY_TOKEN", TOKEN);
        env.set("AGENT_MEMORY_SERVER", "unix:default");
        env.set("AGENT_MEMORY_SERVER_ID", SERVER);
        Self {
            dir,
            env,
            target: [Target::Unix(sock)],
            listener,
        }
    }

    fn key(&self) -> Signer {
        let path = self.dir.join("credential.key");
        agent_memory_platform::keystore::create(&path).unwrap();
        agent_memory_platform::signer::load(&path).unwrap()
    }

    fn route<'a>(&'a self, server_id: &'a str) -> Route<'a> {
        Route {
            env: &self.env,
            server_id,
            targets: &self.target,
            timeout: WAIT,
        }
    }

    fn exchange<T>(&self, serve: impl FnOnce(&mut Wire) + Send, run: impl FnOnce() -> T) -> T {
        thread::scope(|scope| {
            let handler = scope.spawn(|| {
                let deadline = Instant::now() + WAIT;
                let stream = loop {
                    match self.listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(err) if err.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(err) => panic!("test peer accept failed: {err}"),
                    }
                };
                stream.set_read_timeout(Some(WAIT)).unwrap();
                stream.set_write_timeout(Some(WAIT)).unwrap();
                let mut wire = Reader::new(Bytewise(stream));
                assert_eq!(wire.read_preface().unwrap(), Preface::Complete);
                serve(&mut wire);
            });
            let output = run();
            handler.join().unwrap();
            output
        })
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn next(wire: &mut Wire) -> v1::Frame {
    wire.next().unwrap().expect("expected an AMP frame")
}

fn intro(wire: &mut Wire) -> v1::Hello {
    let v1::Frame {
        id: 0,
        body: Some(Body::Hello(hello)),
    } = next(wire)
    else {
        panic!("the client must start with Hello");
    };
    hello
}

fn host_intro(wire: &mut Wire) {
    let hello = intro(wire);
    assert!(matches!(hello.auth, Some(v1::hello::Auth::AccessToken(t)) if t == TOKEN));
    assert!(hello.input.unwrap().protocol.contains(&1));
}

fn send(wire: &Wire, id: u64, body: Body) {
    (&wire.get_ref().0).write_all(&frame::encode(id, body)).unwrap();
}

fn quiet(wire: &Wire) {
    let mut stream = &wire.get_ref().0;
    stream.set_read_timeout(Some(QUIET)).unwrap();
    let result = stream.read(&mut [0]);
    assert!(
        result.is_err_and(|e| matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)),
        "bytes arrived before final HelloOk"
    );
    stream.set_read_timeout(Some(WAIT)).unwrap();
}

fn no_more_calls(wire: &Wire) {
    assert_eq!(
        (&wire.get_ref().0).read(&mut [0]).unwrap(),
        0,
        "the client sent bytes instead of closing"
    );
}

fn challenge(wire: &mut Wire, advertise_brief: bool) {
    let hello = intro(wire);
    assert!(matches!(hello.auth, Some(v1::hello::Auth::Key(p)) if p.signature.is_empty()));
    quiet(wire);
    let mut pending = old_hello(SERVER);
    let output = pending.output.as_mut().unwrap();
    output.role = Role::None as i32;
    output.agent_id = None;
    output.capabilities.as_mut().unwrap().context_brief = advertise_brief;
    pending.challenge = Some(vec![23; 32]);
    send(wire, 0, Body::HelloOk(pending));
    let proof = next(wire);
    assert_eq!(proof.id, 0);
    assert!(matches!(proof.body, Some(Body::Auth(a)) if a.key.as_ref().is_some_and(|p| !p.signature.is_empty())));
}

fn old_hello(server_id: &str) -> v1::HelloOk {
    v1::HelloOk {
        output: Some(v1::HelloOutput {
            server: "previous-agent-memoryd".into(),
            protocol_major: 1,
            protocol_minor: 1,
            role: Role::Agent as i32,
            capabilities: Some(v1::Capabilities {
                lexical: "ready".into(),
                vector: "unavailable".into(),
                extraction: "none".into(),
                ..Default::default()
            }),
            server_id: server_id.into(),
            agent_id: Some(AGENT.into()),
        }),
        ..Default::default()
    }
}

fn take_call(wire: &mut Wire, expected: &str) -> (u64, v1::Call) {
    let v1::Frame {
        id,
        body: Some(Body::Call(call)),
    } = next(wire)
    else {
        panic!("expected a Call");
    };
    assert_eq!(call.method, expected);
    (id, call)
}

fn send_ok(wire: &Wire, id: u64, response: impl Message) {
    send(
        wire,
        id,
        Body::Result(v1::Result {
            response: response.encode_to_vec(),
            exit: ExitClass::Ok as i32,
            ..Default::default()
        }),
    );
}

fn unsupported(reply: Reply, field: &str) {
    assert_eq!(reply.result.code, ErrorCode::Unsupported as i32, "{field}");
    assert_eq!(reply.result.exit, ExitClass::Refused as i32, "{field}");
    let response = RawResponse::decode(reply.result.response.as_slice()).unwrap();
    let err = response.error.expect("the wire response carries an error");
    assert_eq!(err.code, ErrorCode::Unsupported as i32);
    assert_eq!(err.field.as_deref(), Some(field));
    assert!(!err.message.is_empty());
    assert!(err.hint.contains("upgrade"));
    assert!(response.data.is_none());
}

#[test]
fn previous_peer_refuses_each_typed_extension_before_receiving_the_request() {
    let peer = Peer::new();
    let meta = v1::RequestMeta {
        agent: AGENT.into(),
        idempotency_key: "compat-key".into(),
        ..Default::default()
    };
    let recall = |input: v1::RecallInput| request(meta.clone(), &input);
    let context = |input: v1::ContextInput| request(meta.clone(), &input);
    let add = |input: v1::WatchAddInput| request(meta.clone(), &input);
    let done = |input: v1::WatchDoneInput| request(meta.clone(), &input);
    let list = |input: v1::WatchListInput| request(meta.clone(), &input);
    let link = |input: v1::EntityLinkInput| request(meta.clone(), &input);
    // Explicit protobuf defaults still indicate that the caller requested the field.
    let samples = [
        (
            "Recall",
            "known_at_revision",
            recall(v1::RecallInput {
                known_at_revision: Some(0),
                ..Default::default()
            }),
        ),
        (
            "Context",
            "brief",
            context(v1::ContextInput {
                brief: Some(false),
                ..Default::default()
            }),
        ),
        (
            "Context",
            "bound_user",
            context(v1::ContextInput {
                bound_user: Some("example:owner".into()),
                ..Default::default()
            }),
        ),
        (
            "Context",
            "task",
            context(v1::ContextInput {
                task: Some("synthetic private task".into()),
                ..Default::default()
            }),
        ),
        (
            "Context",
            "max_tokens",
            context(v1::ContextInput {
                max_tokens: Some(0),
                ..Default::default()
            }),
        ),
        (
            "WatchAdd",
            "due_at",
            add(v1::WatchAddInput {
                due_at: Some(ms_timestamp(0)),
                ..Default::default()
            }),
        ),
        (
            "WatchDone",
            "action",
            done(v1::WatchDoneInput {
                action: Some("defer".into()),
                ..Default::default()
            }),
        ),
        (
            "WatchDone",
            "defer_until",
            done(v1::WatchDoneInput {
                defer_until: Some(ms_timestamp(1_000)),
                ..Default::default()
            }),
        ),
        (
            "WatchDone",
            "delivery_key",
            done(v1::WatchDoneInput {
                delivery_key: Some("".into()),
                ..Default::default()
            }),
        ),
        (
            "WatchList",
            "due_only",
            list(v1::WatchListInput {
                due_only: Some(false),
                ..Default::default()
            }),
        ),
        (
            "WatchList",
            "after_ref",
            list(v1::WatchListInput {
                after_ref: Some("".into()),
                ..Default::default()
            }),
        ),
        (
            "WatchList",
            "limit",
            list(v1::WatchListInput {
                limit: Some(0),
                ..Default::default()
            }),
        ),
        (
            "EntityLink",
            "bind_credential",
            link(v1::EntityLinkInput {
                bind_credential: Some("dev_compat".into()),
                ..Default::default()
            }),
        ),
    ];
    let key = peer.key();
    for (name, field, body) in samples {
        let admin = name == "EntityLink";
        let who = if admin {
            Who::Admin {
                credential_id: "adm_compat",
                key: &key,
            }
        } else {
            Who::Host(TOKEN)
        };
        for name in [name.to_string(), method(name)] {
            let reply = peer.exchange(
                |wire| {
                    let mut hello = old_hello(SERVER);
                    if admin {
                        challenge(wire, false);
                        let output = hello.output.as_mut().unwrap();
                        output.role = Role::Admin as i32;
                        output.agent_id = None;
                    } else {
                        host_intro(wire);
                    }
                    quiet(wire);
                    send(wire, 0, Body::HelloOk(hello));
                    no_more_calls(wire);
                },
                || client::call(&peer.route(SERVER), &who, &name, &body, None).unwrap(),
            );
            unsupported(reply, field);
        }
    }
}

#[test]
fn previous_peer_still_serves_pipelined_legacy_recall_and_preflighted_legacy_writes() {
    let peer = Peer::new();
    let recall = request(
        v1::RequestMeta::default(),
        &v1::RecallInput {
            query: Some("synthetic recall".into()),
            max_tokens: Some(40),
            ..Default::default()
        },
    );
    let recall_method = method("Recall");
    let reply = peer.exchange(
        |wire| {
            host_intro(wire);
            let (id, call) = take_call(wire, &recall_method);
            assert_eq!(call.request, recall);
            send(wire, 0, Body::HelloOk(old_hello(SERVER)));
            send_ok(wire, id, v1::RecallResponse::default());
        },
        || client::call(&peer.route(SERVER), &Who::Host(TOKEN), &recall_method, &recall, None).unwrap(),
    );
    assert!(reply.ok());

    let add = request(
        v1::RequestMeta {
            idempotency_key: "compat-watch".into(),
            ..Default::default()
        },
        &v1::WatchAddInput {
            text: "Review synthetic ticket when touched".into(),
            on_tool: Some("review".into()),
            ..Default::default()
        },
    );
    let add_method = method("WatchAdd");
    let reply = peer.exchange(
        |wire| {
            host_intro(wire);
            quiet(wire);
            send(wire, 0, Body::HelloOk(old_hello(SERVER)));
            let (id, call) = take_call(wire, &add_method);
            assert_eq!(call.request, add);
            send_ok(wire, id, v1::WatchAddResponse::default());
        },
        || client::call(&peer.route(SERVER), &Who::Host(TOKEN), &add_method, &add, None).unwrap(),
    );
    assert!(reply.ok());
}

#[test]
fn wrong_or_missing_server_identity_blocks_pinned_writes() {
    let peer = Peer::new();
    let method = method("WatchDone");
    let body = request(
        v1::RequestMeta::default(),
        &v1::WatchDoneInput {
            r#ref: "w-compat".into(),
            ..Default::default()
        },
    );
    for server_id in ["srv_other", ""] {
        let result = peer.exchange(
            |wire| {
                host_intro(wire);
                quiet(wire);
                send(wire, 0, Body::HelloOk(old_hello(server_id)));
                no_more_calls(wire);
            },
            || client::call(&peer.route(SERVER), &Who::Host(TOKEN), &method, &body, None),
        );
        assert!(matches!(result, Err(CallError::WrongServer(_))), "{server_id}");
    }
}

#[test]
fn refused_hello_returns_unauthenticated_without_sending_the_write() {
    let peer = Peer::new();
    let body = request(
        v1::RequestMeta::default(),
        &v1::WatchDoneInput {
            r#ref: "w-compat".into(),
            ..Default::default()
        },
    );
    let reply = peer.exchange(
        |wire| {
            host_intro(wire);
            quiet(wire);
            let mut hello = old_hello(SERVER);
            let output = hello.output.as_mut().unwrap();
            output.role = Role::None as i32;
            output.agent_id = None;
            hello.error = Some(v1::Error {
                code: ErrorCode::Unauthenticated as i32,
                message: "access token expired".into(),
                ..Default::default()
            });
            send(wire, 0, Body::HelloOk(hello));
            no_more_calls(wire);
        },
        || client::call(&peer.route(SERVER), &Who::Host(TOKEN), "WatchDone", &body, None).unwrap(),
    );
    assert!(reply.unauthenticated());
    assert_eq!(reply.result.code, ErrorCode::Unauthenticated as i32);
}

#[test]
fn a_chain_checks_capabilities_before_sending_its_follow_up() {
    let peer = Peer::new();
    let hello = request(v1::RequestMeta::default(), &v1::HelloInput::default());
    let scheduled = request(
        v1::RequestMeta::default(),
        &v1::WatchAddInput {
            text: "review synthetic ticket later".into(),
            due_at: Some(ms_timestamp(1_000)),
            ..Default::default()
        },
    );
    let first = method("Hello");
    let reply = peer.exchange(
        |wire| {
            host_intro(wire);
            send(wire, 0, Body::HelloOk(old_hello(SERVER)));
            let (id, _) = take_call(wire, &first);
            send_ok(wire, id, v1::HelloResponse::default());
            no_more_calls(wire);
        },
        || {
            client::call_chain(&peer.route(SERVER), &Who::Host(TOKEN), (&first, &hello), &mut |first| {
                assert_eq!(first.code, 0);
                Some((method("WatchAdd"), scheduled.clone()))
            })
            .unwrap()
        },
    );
    unsupported(reply, "due_at");
}

#[test]
fn previous_peer_typed_cli_errors_have_consistent_text_and_json() {
    let peer = Peer::new();
    for format in ["text", "json"] {
        let output = peer.exchange(
            |wire| {
                host_intro(wire);
                quiet(wire);
                send(wire, 0, Body::HelloOk(old_hello(SERVER)));
                no_more_calls(wire);
            },
            || {
                run_cli(
                    &peer.env,
                    &["recall", "synthetic history", "--known-at-revision", "0", "--format", format],
                )
            },
        );
        assert_eq!(output.code, 1, "{}", output.all());
        assert!(!output.all().contains(TOKEN));
        if format == "text" {
            assert!(output.out.is_empty());
            assert!(output.err.contains("unsupported"));
            assert!(output.err.contains("upgrade"));
        } else {
            assert!(output.err.is_empty());
            let json: serde_json::Value = serde_json::from_str(&output.out).unwrap();
            assert_eq!(json["ok"], false);
            assert!(json["data"].is_null());
            assert_eq!(json["error"]["code"], "unsupported");
            assert_eq!(json["error"]["field"], "known_at_revision");
        }
    }
}

#[test]
fn device_waits_for_the_final_hello_after_a_unix_key_challenge() {
    let peer = Peer::new();
    let key = peer.key();
    let who = Who::Device {
        agent_id: AGENT,
        device_id: "dev_compat",
        key: &key,
    };
    let body = request(
        v1::RequestMeta::default(),
        &v1::ContextInput {
            brief: Some(true),
            ..Default::default()
        },
    );
    for agent_id in [AGENT, "agt_other"] {
        let reply = peer.exchange(
            |wire| {
                challenge(wire, true);
                quiet(wire);
                let mut hello = old_hello(SERVER);
                hello.output.as_mut().unwrap().agent_id = Some(agent_id.into());
                send(wire, 0, Body::HelloOk(hello));
                no_more_calls(wire);
            },
            || client::call(&peer.route(SERVER), &who, "Context", &body, None).unwrap(),
        );
        if agent_id == AGENT {
            unsupported(reply, "brief");
        } else {
            assert!(reply.unauthenticated());
        }
    }
}

#[test]
fn pending_hello_uses_the_explicit_route_timeout() {
    let peer = Peer::new();
    let body = request(
        v1::RequestMeta::default(),
        &v1::ContextInput {
            brief: Some(true),
            ..Default::default()
        },
    );
    let result = peer.exchange(
        |wire| {
            host_intro(wire);
            no_more_calls(wire);
        },
        || {
            let mut route = peer.route(SERVER);
            route.timeout = Duration::from_millis(100);
            let start = Instant::now();
            let result = client::call(&route, &Who::Host(TOKEN), "Context", &body, None);
            assert!(start.elapsed() < Duration::from_secs(1), "Hello exceeded the explicit deadline");
            result
        },
    );
    assert!(matches!(result, Err(CallError::Offline(_))));
}

fn call_daemon(route: &Route<'_>, who: &Who<'_>, name: &str, meta: v1::RequestMeta, input: impl Message) -> Reply {
    let reply = client::call(route, who, &method(name), &request(meta, &input), None).unwrap();
    assert!(reply.ok(), "{name}: code {}", reply.result.code);
    reply
}

fn data<T: Message + Default>(reply: &Reply) -> T {
    let response = RawResponse::decode(reply.result.response.as_slice()).unwrap();
    T::decode(response.data.expect("successful response data").as_slice()).unwrap()
}

fn current_hello(reply: &Reply, server_id: &str, role: Role, agent_id: Option<&str>) {
    assert!(reply.hello_ok.error.is_none());
    assert!(reply.hello_ok.challenge.is_none());
    let hello = reply.hello_ok.output.as_ref().unwrap();
    assert_eq!(hello.server_id, server_id);
    assert_eq!(hello.agent_id.as_deref(), agent_id);
    assert_eq!(hello.role, role as i32);
    // Minor 3 adds the event_span_unverified response warning.
    assert_eq!((hello.protocol_major, hello.protocol_minor), (1, 3));
    let capabilities = hello.capabilities.as_ref().unwrap();
    assert!(capabilities.knowledge_revision);
    assert!(capabilities.context_brief);
    assert!(capabilities.scheduled_watches);
    assert!(capabilities.credential_binding);
}

#[test]
fn current_daemon_serves_negotiated_controls_over_unix_device_and_admin_auth() {
    let mut world = World::start(Opts {
        virtual_clock: true,
        tls: false,
        ..Opts::default()
    });
    world.env.set("AGENT_MEMORY_KEYSTORE", "file");
    world.init_agent("compat");
    let entry = identity::find_all(&world.repo).remove(0).1.unwrap();
    let device = keys::load_device(&world.env, &world.server_id, &entry.agent_id).unwrap().unwrap();
    let (admin_id, admin_key) = keys::admin_key(&world.env, &world.server_id).unwrap().unwrap();
    let target = [Target::Unix(world.sock.clone())];
    let route = Route {
        env: &world.env,
        server_id: &world.server_id,
        targets: &target,
        timeout: WAIT,
    };
    let admin = Who::Admin {
        credential_id: &admin_id,
        key: &admin_key,
    };
    let agent = Who::Device {
        agent_id: &entry.agent_id,
        device_id: &device.device_id,
        key: &device.key,
    };
    let meta = |key: &str| v1::RequestMeta {
        agent: entry.agent_id.clone(),
        idempotency_key: key.into(),
        ..Default::default()
    };
    let link = call_daemon(
        &route,
        &admin,
        "EntityLink",
        meta("compat-binding"),
        v1::EntityLinkInput {
            identity: Some("example:reviewer".into()),
            name: Some("Example Reviewer".into()),
            kind: Some("person".into()),
            bind_credential: Some(device.device_id.clone()),
            ..Default::default()
        },
    );
    current_hello(&link, &world.server_id, Role::Admin, None);
    assert!(link.hello_ok.grant.is_none());
    let person = data::<v1::EntityLinkOutput>(&link).node.unwrap();

    keys::cache_remove(&world.env, &world.server_id, &entry.agent_id);
    let context = call_daemon(
        &route,
        &agent,
        "Context",
        meta(""),
        v1::ContextInput {
            brief: Some(true),
            bound_user: Some(person.r#ref),
            max_tokens: Some(400),
            ..Default::default()
        },
    );
    current_hello(&context, &world.server_id, Role::Agent, Some(&entry.agent_id));
    assert!(context.hello_ok.grant.is_some(), "the Unix challenge issued a device grant");
    assert_eq!(data::<v1::ContextOutput>(&context).brief.unwrap().user_status, "bound");
    let query = v1::RecallInput {
        query: Some("synthetic history".into()),
        ..Default::default()
    };
    let latest = call_daemon(&route, &agent, "Recall", meta(""), query.clone());
    assert!(latest.hello_ok.grant.is_none(), "the device token was cached");
    let revision = data::<v1::RecallOutput>(&latest).knowledge_revision.unwrap();
    let historical = call_daemon(
        &route,
        &agent,
        "Recall",
        meta(""),
        v1::RecallInput {
            known_at_revision: Some(revision),
            ..query
        },
    );
    assert_eq!(data::<v1::RecallOutput>(&historical).knowledge_revision, Some(revision));

    let due_at = ms_timestamp(world.clock.now_ms() + 1_000);
    let created = data::<v1::WatchAddOutput>(&call_daemon(
        &route,
        &agent,
        "WatchAdd",
        meta("compat-schedule"),
        v1::WatchAddInput {
            text: "Review the synthetic ticket".into(),
            due_at: Some(due_at),
            ..Default::default()
        },
    ))
    .watchpoint
    .unwrap();
    assert_eq!(created.state.as_deref(), Some("scheduled"));
    assert_eq!(created.due_at, Some(due_at));
    world.virtual_clock.as_ref().unwrap().advance(1_000).unwrap();
    let listed = data::<v1::WatchListOutput>(&call_daemon(
        &route,
        &agent,
        "WatchList",
        meta(""),
        v1::WatchListInput {
            due_only: Some(true),
            limit: Some(1),
            ..Default::default()
        },
    ));
    assert_eq!(listed.watchpoints.len(), 1);
    let due = listed.watchpoints.into_iter().next().unwrap();
    assert_eq!(due.r#ref, created.r#ref);
    assert_eq!(due.state.as_deref(), Some("due"));
    assert!(due.delivery_key.is_some());
    let acknowledged = data::<v1::WatchDoneOutput>(&call_daemon(
        &route,
        &agent,
        "WatchDone",
        meta("compat-ack"),
        v1::WatchDoneInput {
            r#ref: due.r#ref,
            action: Some("acknowledge".into()),
            delivery_key: due.delivery_key,
            ..Default::default()
        },
    ))
    .watchpoint
    .unwrap();
    assert!(acknowledged.acknowledged_at.is_some());
    assert!(acknowledged.done_at.is_none());
}
