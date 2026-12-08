//! SC-1 (the frame codec on a live server), SC-4 (Unix socket), SC-5 (single instance), and the
//! connection rules of protocol §10: every protocol error answers `GoAway` and closes, a bad
//! request answers `invalid_input` and keeps the connection, every call gets exactly one `Result`.
#![forbid(unsafe_code)]

mod support;

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use agent_memory_proto::frame;
use agent_memory_proto::v1::frame::Body;
use agent_memory_proto::v1::{self, ErrorCode};
use support::*;

const WAIT: Duration = Duration::from_secs(3);

fn world_with(f: impl FnOnce(&mut Opts)) -> World {
    let mut o = Opts {
        tls: false,
        ..Opts::default()
    };
    f(&mut o);
    World::start(o)
}

fn hello_call() -> Vec<u8> {
    request(v1::RequestMeta::default(), &v1::HelloInput::default())
}

#[test]
fn wrong_magic_closes_silently() {
    let w = World::new();
    let mut c = Raw::connect(&w.sock);
    c.send(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n");
    assert!(c.closed_within(WAIT), "the server closes");
    // Not a word was written back (closed_within reads one byte and returns false on data).
}

#[test]
fn an_unknown_format_gets_a_format_1_go_away_then_close() {
    let w = World::new();
    let mut c = Raw::connect(&w.sock);
    c.send(b"AMP\x02");
    let f = c.recv(WAIT).expect("a GoAway");
    assert_eq!(f.id, 0);
    assert!(go_away_of(&f).reason.starts_with("format_unsupported"), "{:?}", go_away_of(&f));
    assert!(c.closed_within(WAIT));
}

#[test]
fn no_preface_in_time_closes_silently() {
    let w = world_with(|o| o.limits.preface_timeout = Duration::from_millis(300));
    let mut c = Raw::connect(&w.sock);
    let t = Instant::now();
    assert!(c.closed_within(WAIT));
    assert!(
        t.elapsed() >= Duration::from_millis(250),
        "not before the timeout: {:?}",
        t.elapsed()
    );
}

#[test]
fn protocol_errors_send_go_away_with_the_last_call_id_and_close() {
    let w = World::new();
    // The first frame is not a Hello.
    let mut c = Raw::connect(&w.sock);
    c.send(&[preface(), call_frame(1, &method("Hello"), hello_call())].concat());
    let g = c.recv(WAIT).unwrap();
    assert!(go_away_of(&g).reason.starts_with("protocol_error"), "{:?}", g);
    assert!(c.closed_within(WAIT));
    // A second Hello.
    let mut c = Raw::connect(&w.sock);
    c.send(&[preface(), hello(None), hello(None)].concat());
    let mut frames = vec![];
    while let Some(f) = c.recv(WAIT) {
        frames.push(f);
        if matches!(frames.last().unwrap().body, Some(Body::GoAway(_))) {
            break;
        }
    }
    assert!(matches!(frames[0].body, Some(Body::HelloOk(_))));
    assert!(go_away_of(frames.last().unwrap()).reason.contains("second hello"));
    // A reused id, and a lower one: GoAway reports the highest accepted.
    for bad in [3u64, 2] {
        let mut c = Raw::connect(&w.sock);
        c.send(
            &[
                preface(),
                hello(None),
                call_frame(1, &method("Hello"), hello_call()),
                call_frame(3, &method("Hello"), hello_call()),
            ]
            .concat(),
        );
        c.send(&call_frame(bad, &method("Hello"), hello_call()));
        let mut results = 0;
        let go_away = loop {
            let f = c.recv(WAIT).expect("frames until GoAway");
            match &f.body {
                Some(Body::Result(_)) => results += 1,
                Some(Body::GoAway(g)) => break g.clone(),
                _ => {}
            }
        };
        assert!(go_away.reason.starts_with("protocol_error"), "{}", go_away.reason);
        assert_eq!(go_away.last_call_id, 3, "the highest call id accepted (id {bad})");
        assert!(results <= 2);
        assert!(c.closed_within(WAIT));
    }
    // Call id 0, a server-only kind from the client, an empty frame.
    for bytes in [
        call_frame(0, &method("Hello"), hello_call()),
        frame::encode(5, Body::Result(v1::Result::default())),
        frame::encode(5, Body::GoAway(v1::GoAway::default())),
    ] {
        let mut c = Raw::connect(&w.sock);
        c.send(&[preface(), hello(None), bytes].concat());
        let mut saw = false;
        while let Some(f) = c.recv(WAIT) {
            if let Some(Body::GoAway(g)) = &f.body {
                assert!(g.reason.starts_with("protocol_error"), "{g:?}");
                saw = true;
                break;
            }
        }
        assert!(saw);
        assert!(c.closed_within(WAIT));
    }
}

#[test]
fn bad_lengths_and_undecodable_frames_close_with_go_away() {
    let w = World::new();
    for body in [
        vec![0, 0, 0, 0],                   // length 0
        vec![0, 0x40, 0, 1],                // 4 MiB + 1
        vec![0xff, 0xff, 0xff, 0xff],       // far over
        vec![0, 0, 0, 3, 0x22, 0xff, 0xff], // a frame that does not decode
    ] {
        let mut c = Raw::connect(&w.sock);
        c.send(&[preface(), hello(None), body].concat());
        let mut reason = None;
        while let Some(f) = c.recv(WAIT) {
            if let Some(Body::GoAway(g)) = &f.body {
                reason = Some(g.reason.clone());
                break;
            }
        }
        assert!(reason.expect("a GoAway").starts_with("protocol_error"));
        assert!(c.closed_within(WAIT));
    }
}

#[test]
fn a_bad_request_answers_invalid_input_and_keeps_the_connection() {
    let w = World::new();
    let mut c = Raw::connect(&w.sock);
    c.send(&[preface(), hello(None)].concat());
    // An undecodable request, an unknown method, then a good call, on one connection.
    c.send(&call_frame(1, &method("Schema"), vec![0xff, 0xff, 0xff]));
    c.send(&call_frame(2, "agentmemory.v1.AgentMemory/NoSuchThing", vec![]));
    c.send(&call_frame(3, &method("Hello"), hello_call()));
    let mut by_id = std::collections::BTreeMap::new();
    while by_id.len() < 3 {
        let f = c.recv(WAIT).expect("results");
        if let Some(Body::Result(r)) = &f.body {
            by_id.insert(f.id, r.clone());
        }
    }
    assert_eq!(by_id[&1].code, ErrorCode::InvalidInput as i32);
    assert_eq!(by_id[&2].code, ErrorCode::Unsupported as i32);
    assert_eq!(by_id[&3].code, 0);
}

#[test]
fn hello_and_call_in_one_write_get_hello_ok_and_a_result() {
    let w = World::new();
    let mut c = Raw::connect(&w.sock);
    let meta = v1::RequestMeta {
        render: Some(v1::Render::Text as i32),
        ..Default::default()
    };
    let req = request(meta, &v1::HelloInput::default());
    c.send(&[preface(), hello(None), call_frame(1, &method("Hello"), req)].concat());
    let first = c.recv(WAIT).unwrap();
    match first.body {
        Some(Body::HelloOk(h)) => {
            let o = h.output.unwrap();
            assert_eq!(o.protocol_major, 1);
            assert_eq!(o.server_id, w.server_id);
            assert!(o.single_user);
            assert_eq!(o.role, v1::Role::None as i32);
            assert!(h.error.is_none() && h.challenge.is_none());
        }
        other => panic!("{other:?}"),
    }
    let second = c.recv(WAIT).unwrap();
    assert_eq!(second.id, 1);
    let r = result_of(&second);
    assert_eq!(r.code, 0);
    assert_eq!(r.exit, v1::ExitClass::Ok as i32);
    assert!(
        String::from_utf8_lossy(&r.rendered).starts_with("agent-memoryd/"),
        "{:?}",
        r.rendered
    );
    assert!(r.response.is_empty(), "with render text the response is omitted (protocol §5)");
}

#[test]
fn a_protocol_major_the_server_does_not_speak_is_refused_in_hello_ok() {
    let w = World::new();
    let mut c = Raw::connect(&w.sock);
    let bytes = frame::encode(
        0,
        Body::Hello(v1::Hello {
            input: Some(v1::HelloInput {
                client: "t".into(),
                protocol: vec![7],
            }),
            auth: None,
        }),
    );
    c.send(
        &[
            preface(),
            bytes,
            call_frame(1, &method("Whoami"), request(Default::default(), &v1::WhoamiInput {})),
        ]
        .concat(),
    );
    let h = match c.recv(WAIT).unwrap().body {
        Some(Body::HelloOk(h)) => h,
        other => panic!("{other:?}"),
    };
    assert_eq!(h.error.unwrap().code, ErrorCode::VersionUnsupported as i32);
    assert_eq!(result_of(&c.recv(WAIT).unwrap()).code, ErrorCode::VersionUnsupported as i32);
}

#[test]
fn a_thousand_pipelined_calls_are_matched_by_id_and_answered_once() {
    let w = World::new();
    let mut c = Raw::connect(&w.sock);
    let mut wire = [preface(), hello(None)].concat();
    for id in 1..=1000u64 {
        wire.extend(call_frame(id, &method("Hello"), hello_call()));
    }
    // One write for all of it, from a thread, so the server's back-pressure (64 in flight) never
    // deadlocks against a client that has not read yet.
    let mut s = c.stream.try_clone().unwrap();
    let writer = std::thread::spawn(move || std::io::Write::write_all(&mut s, &wire).unwrap());
    let mut seen = BTreeSet::new();
    while seen.len() < 1000 {
        let f = c.recv(Duration::from_secs(10)).expect("a result");
        if let Some(Body::Result(r)) = &f.body {
            assert_eq!(r.code, 0);
            assert!(seen.insert(f.id), "id {} answered twice", f.id);
        }
    }
    writer.join().unwrap();
    assert_eq!(seen.iter().next(), Some(&1));
    assert_eq!(seen.iter().next_back(), Some(&1000));
    assert!(
        c.recv(Duration::from_millis(200)).is_none(),
        "nothing more than one Result per call"
    );
}

#[test]
fn cancel_answers_cancelled_once_and_a_started_write_keeps_its_result() {
    let w = world_with(|o| o.delay = Some(Duration::from_millis(500)));
    let mut c = Raw::connect(&w.sock);
    c.send(&[preface(), hello(None)].concat());
    // A read that is cancelled while it runs.
    c.send(&call_frame(
        1,
        &method("Schema"),
        request(Default::default(), &v1::SchemaInput { op: "remember".into() }),
    ));
    std::thread::sleep(Duration::from_millis(100));
    let t = Instant::now();
    c.send(&frame::encode(1, Body::Cancel(v1::Cancel {})));
    let mut results = vec![];
    while let Some(f) = c.recv(Duration::from_millis(900)) {
        if let Some(Body::Result(r)) = &f.body {
            results.push((f.id, r.code));
        }
    }
    assert_eq!(results, [(1, ErrorCode::Cancelled as i32)], "exactly one Result, the cancelled one");
    assert!(t.elapsed() < Duration::from_millis(1500));
    // A write (enroll start writes) that has started is not answered early: its own Result comes.
    let key = ring_key();
    let input = v1::EnrollStartInput {
        target: Some(v1::enroll_start_input::Target::Create(v1::EnrollCreate {
            handle: "cancel-me".into(),
            display_name: "Cancel me".into(),
        })),
        device_name: "d".into(),
        platform: "linux".into(),
        public_key: key,
        protection: v1::KeyProtection::File as i32,
        fido2_credential: None,
    };
    c.send(&call_frame(2, &method("EnrollStart"), request(Default::default(), &input)));
    std::thread::sleep(Duration::from_millis(100));
    c.send(&frame::encode(2, Body::Cancel(v1::Cancel {})));
    let mut got = vec![];
    while let Some(f) = c.recv(Duration::from_millis(1200)) {
        if let Some(Body::Result(r)) = &f.body {
            got.push((f.id, r.code));
        }
    }
    assert_eq!(got, [(2, 0)], "a write that started answers its own success");
}

fn ring_key() -> Vec<u8> {
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
    let rng = ring::rand::SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
    let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap();
    agent_memory_proto::proof::spki_from_point(pair.public_key().as_ref()).unwrap()
}

#[test]
fn a_deadline_answers_deadline_exceeded_and_a_queued_write_never_runs() {
    let w = world_with(|o| o.delay = Some(Duration::from_millis(400)));
    let mut c = Raw::connect(&w.sock);
    c.send(&[preface(), hello(None)].concat());
    let meta = v1::RequestMeta {
        deadline_ms: Some(80),
        ..Default::default()
    };
    c.send(&call_frame(
        1,
        &method("Schema"),
        request(meta, &v1::SchemaInput { op: "remember".into() }),
    ));
    let t = Instant::now();
    let mut f = c.recv(Duration::from_secs(2)).unwrap();
    if matches!(f.body, Some(Body::HelloOk(_))) {
        f = c.recv(Duration::from_secs(2)).unwrap();
    }
    assert_eq!((f.id, result_of(&f).code), (1, ErrorCode::DeadlineExceeded as i32));
    assert!(
        t.elapsed() < Duration::from_millis(350),
        "answered at the deadline, not when the call finished: {:?}",
        t.elapsed()
    );
    assert!(
        c.recv(Duration::from_millis(600)).is_none(),
        "the late result is dropped: one Result per call"
    );
    // Two writes on one connection run in order: the second waits behind the first (400 ms) and
    // its 50 ms deadline passes while it is queued, so it answers deadline_exceeded and never runs.
    let mk = |handle: &str| v1::EnrollStartInput {
        target: Some(v1::enroll_start_input::Target::Create(v1::EnrollCreate {
            handle: handle.into(),
            display_name: handle.into(),
        })),
        device_name: "d".into(),
        platform: "linux".into(),
        public_key: ring_key(),
        protection: v1::KeyProtection::File as i32,
        fido2_credential: None,
    };
    let before = w.running().gateway.auth.pending_enrollments().len();
    c.send(&call_frame(2, &method("EnrollStart"), request(Default::default(), &mk("first"))));
    c.send(&call_frame(
        3,
        &method("EnrollStart"),
        request(
            v1::RequestMeta {
                deadline_ms: Some(50),
                ..Default::default()
            },
            &mk("second"),
        ),
    ));
    let mut by_id = std::collections::BTreeMap::new();
    while by_id.len() < 2 {
        let f = c.recv(Duration::from_secs(3)).expect("two results");
        if let Some(Body::Result(r)) = &f.body {
            by_id.insert(f.id, r.code);
        }
    }
    assert_eq!(by_id[&3], ErrorCode::DeadlineExceeded as i32);
    assert_eq!(by_id[&2], 0);
    // The first was auto-approved (single user, same uid): nothing pending, and the second left no trace.
    let after = w.running().gateway.auth.pending_enrollments().len();
    assert_eq!(before, after);
    let devices = w.running().gateway.auth.devices(None).len();
    assert_eq!(devices, 1, "only the first write ran");
}

#[test]
fn the_server_stops_reading_at_the_in_flight_limit() {
    let w = world_with(|o| {
        o.delay = Some(Duration::from_millis(150));
        o.limits.max_in_flight = 2;
    });
    let mut c = Raw::connect(&w.sock);
    let mut wire = [preface(), hello(None)].concat();
    for id in 1..=6u64 {
        wire.extend(call_frame(
            id,
            &method("Schema"),
            request(Default::default(), &v1::SchemaInput { op: "recall".into() }),
        ));
    }
    let t = Instant::now();
    c.send(&wire);
    let mut n = 0;
    while n < 6 {
        let f = c.recv(Duration::from_secs(5)).expect("results");
        if matches!(f.body, Some(Body::Result(_))) {
            n += 1;
        }
    }
    // Six calls of 150 ms, two at a time: three waves, not one.
    assert!(t.elapsed() >= Duration::from_millis(420), "{:?}", t.elapsed());
}

#[test]
fn idle_connections_get_go_away_idle_but_not_while_a_call_is_in_flight() {
    let w = world_with(|o| {
        o.limits.idle = Duration::from_millis(300);
        o.delay = Some(Duration::from_millis(500));
    });
    let mut c = Raw::connect(&w.sock);
    c.send(&[preface(), hello(None)].concat());
    c.send(&call_frame(
        1,
        &method("Schema"),
        request(Default::default(), &v1::SchemaInput { op: "recall".into() }),
    ));
    let mut frames = vec![];
    let t = Instant::now();
    while let Some(f) = c.recv(Duration::from_secs(3)) {
        let done = matches!(f.body, Some(Body::GoAway(_)));
        frames.push((t.elapsed(), f));
        if done {
            break;
        }
    }
    let result_at = frames
        .iter()
        .find(|(_, f)| matches!(f.body, Some(Body::Result(_))))
        .map(|(t, _)| *t)
        .expect("the call's result");
    let go_away = frames
        .iter()
        .find(|(_, f)| matches!(f.body, Some(Body::GoAway(_))))
        .expect("GoAway idle");
    assert_eq!(go_away_of(&go_away.1).reason, "idle");
    assert_eq!(go_away_of(&go_away.1).last_call_id, 1);
    assert!(
        result_at >= Duration::from_millis(450),
        "the call was not interrupted by the idle timer: {result_at:?}"
    );
    assert!(go_away.0 > result_at, "idle counts from the end of the last call");
    assert!(c.closed_within(WAIT));
}

#[test]
fn graceful_shutdown_sends_go_away_and_finishes_the_calls_in_flight() {
    let mut w = world_with(|o| o.delay = Some(Duration::from_millis(400)));
    let mut c = Raw::connect(&w.sock);
    c.send(&[preface(), hello(None)].concat());
    for id in 1..=3u64 {
        c.send(&call_frame(
            id,
            &method("Schema"),
            request(Default::default(), &v1::SchemaInput { op: "recall".into() }),
        ));
    }
    std::thread::sleep(Duration::from_millis(100));
    let running = w.running.take().unwrap();
    let stopper = std::thread::spawn(move || running.shutdown());
    let mut go_away = None;
    let mut results = BTreeSet::new();
    while let Some(f) = c.recv(Duration::from_secs(5)) {
        match &f.body {
            Some(Body::GoAway(g)) => go_away = Some(g.clone()),
            Some(Body::Result(r)) => {
                assert_eq!(r.code, 0, "in-flight calls finish");
                results.insert(f.id);
            }
            _ => {}
        }
    }
    stopper.join().unwrap();
    let g = go_away.expect("GoAway shutdown");
    assert_eq!((g.reason.as_str(), g.last_call_id), ("shutdown", 3));
    assert_eq!(results, BTreeSet::from([1, 2, 3]));
}

#[test]
fn the_unix_socket_is_private_and_a_second_server_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new();
    let dir = w.sock.parent().unwrap();
    assert_eq!(std::fs::metadata(dir).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(std::fs::metadata(&w.sock).unwrap().permissions().mode() & 0o777, 0o600);
    // SC-5: a second `serve` on the same data root exits naming the listeners.
    let mut cfg = agent_memory_server::ServeConfig::new(w.layout.clone());
    cfg.backend = agent_memory_server::BackendChoice::Memory;
    cfg.unix_socket = Some(Some(w.root.join("run2").join("other.sock")));
    cfg.tls_listen = Some(None);
    let err = agent_memory_server::start(cfg).err().expect("refused");
    assert!(err.starts_with("already serving at unix:"), "{err}");
    assert!(err.contains(&w.sock.to_string_lossy().into_owned()), "{err}");
    assert!(err.contains("tls://127.0.0.1:"), "{err}");
}

/// SC-4: a connection from another OS user is refused, even when the file modes let it connect.
#[test]
fn another_os_user_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new();
    if agent_memory_platform::effective_uid() != 0 || std::process::Command::new("setpriv").arg("--version").output().is_err() {
        eprintln!("skipped: needs root and setpriv to become another user");
        return;
    }
    // Open the modes up so only the uid check stands between the other user and the server.
    std::fs::set_permissions(w.sock.parent().unwrap(), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::set_permissions(&w.sock, std::fs::Permissions::from_mode(0o666)).unwrap();
    std::fs::set_permissions(&w.root, std::fs::Permissions::from_mode(0o755)).unwrap();
    let script = format!(
        "import socket,sys\ns=socket.socket(socket.AF_UNIX)\ns.settimeout(3)\ns.connect({:?})\ntry:\n    s.sendall(b'AMP\\x01')\n    d=s.recv(100)\nexcept Exception:\n    d=b''\nprint(len(d))\n",
        w.sock.to_string_lossy()
    );
    let out = std::process::Command::new("setpriv")
        .args(["--reuid=65534", "--regid=65534", "--clear-groups", "python3", "-I", "-c", &script])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        stdout.trim(),
        "0",
        "the other user got nothing: {stdout} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    // The same connection as the server's own user works.
    let mut c = Raw::connect(&w.sock);
    c.send(&[preface(), hello(None)].concat());
    assert!(matches!(c.recv(WAIT).unwrap().body, Some(Body::HelloOk(_))));
}
