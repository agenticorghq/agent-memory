//! Audit fix 5: connection limits. A global and a per-IP cap that refuse before a thread is spawned,
//! one deadline over the TLS handshake and `Hello`, call timers that end with their call, a
//! clamped `deadline_ms`, and held calls that count against the in-flight slots.
#![forbid(unsafe_code)]

mod support;

use std::io::Read;
use std::net::TcpStream;
use std::time::{Duration, Instant};

use agent_memory_proto::v1::frame::Body;
use agent_memory_proto::v1::{self, ErrorCode};
use support::*;

const WAIT: Duration = Duration::from_secs(3);

fn world_with(tls: bool, f: impl FnOnce(&mut Opts)) -> World {
    let mut o = Opts { tls, ..Opts::default() };
    f(&mut o);
    World::start(o)
}

fn schema_call(id: u64, meta: v1::RequestMeta) -> Vec<u8> {
    call_frame(id, &method("Schema"), request(meta, &v1::SchemaInput { op: "recall".into() }))
}

/// A connection that has said hello and been answered.
fn live(w: &World) -> Raw {
    let mut c = Raw::connect(&w.sock);
    c.send(&[preface(), hello(None)].concat());
    let f = c.recv(WAIT).expect("HelloOk");
    assert!(matches!(f.body, Some(Body::HelloOk(_))));
    c
}

/// Whether a plain TCP connection to the TLS port is closed by the server within `wait`.
fn tcp_closed_within(s: &mut TcpStream, wait: Duration) -> bool {
    let end = Instant::now() + wait;
    let mut b = [0u8; 64];
    while Instant::now() < end {
        s.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        match s.read(&mut b) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => return true,
        }
    }
    false
}

#[test]
fn the_global_cap_refuses_over_cap_connections_and_a_closed_one_frees_its_place() {
    let w = world_with(false, |o| o.limits.max_connections = 3);
    let (a, b, c) = (live(&w), live(&w), live(&w));
    assert_eq!(w.running().shared.admission.live(), 3);
    let mut over = Raw::connect(&w.sock);
    assert!(over.closed_within(WAIT), "the fourth connection is closed without a word");
    assert_eq!(w.running().shared.admission.live(), 3, "and cost no place");
    drop(a);
    let t = Instant::now();
    while w.running().shared.admission.live() > 2 && t.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(10));
    }
    let _d = live(&w);
    drop((b, c));
}

#[test]
fn the_per_ip_cap_applies_to_tls_peers() {
    let w = world_with(true, |o| {
        o.limits.max_connections_per_ip = 2;
        o.limits.hello_deadline = Duration::from_secs(30);
    });
    let addr = w.tls_addr();
    let (_a, _b) = (TcpStream::connect(addr).unwrap(), TcpStream::connect(addr).unwrap());
    let mut third = TcpStream::connect(addr).unwrap();
    assert!(tcp_closed_within(&mut third, WAIT), "the third connection of one IP is closed");
    // The Unix socket is not subject to the per-IP cap.
    let _u = live(&w);
}

#[test]
fn a_slow_tls_handshake_is_cut_off_by_one_overall_deadline() {
    let w = world_with(true, |o| o.limits.hello_deadline = Duration::from_millis(600));
    let mut s = TcpStream::connect(w.tls_addr()).unwrap();
    let t = Instant::now();
    // A trickle of bytes resets any per-read timeout; only an overall deadline ends it.
    use std::io::Write;
    let mut closed = false;
    while t.elapsed() < Duration::from_secs(5) {
        let _ = s.write_all(&[0x16]);
        if tcp_closed_within(&mut s, Duration::from_millis(100)) {
            closed = true;
            break;
        }
    }
    assert!(closed, "closed");
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
}

#[test]
fn no_hello_by_the_deadline_closes_the_connection() {
    let w = world_with(false, |o| o.limits.hello_deadline = Duration::from_millis(400));
    let mut c = Raw::connect(&w.sock);
    c.send(&preface());
    let t = Instant::now();
    let f = c.recv(WAIT).expect("a GoAway");
    assert!(matches!(&f.body, Some(Body::GoAway(g)) if g.reason == "hello_timeout"), "{f:?}");
    assert!(c.closed_within(WAIT));
    assert!(t.elapsed() >= Duration::from_millis(300), "{:?}", t.elapsed());
    // A client that says hello in time is not affected.
    let _ok = live(&w);
}

#[test]
fn a_calls_timer_is_cancelled_when_the_call_finishes() {
    let w = world_with(false, |_| {});
    let mut c = live(&w);
    let before = w.running().shared.timers.pending();
    for id in 1..=20u64 {
        c.send(&schema_call(
            id,
            v1::RequestMeta {
                deadline_ms: Some(u32::MAX),
                ..Default::default()
            },
        ));
    }
    let mut n = 0;
    while n < 20 {
        if let Some(Body::Result(_)) = c.recv(WAIT).expect("results").body {
            n += 1;
        }
    }
    let t = Instant::now();
    while w.running().shared.timers.pending() > before && t.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(w.running().shared.timers.pending(), before, "no timer outlives its call");
}

#[test]
fn deadline_ms_is_clamped_to_the_maximum() {
    let w = world_with(false, |o| {
        o.limits.max_call_deadline = Duration::from_millis(100);
        o.delay = Some(Duration::from_millis(600));
    });
    let mut c = live(&w);
    let t = Instant::now();
    c.send(&schema_call(
        1,
        v1::RequestMeta {
            deadline_ms: Some(u32::MAX),
            ..Default::default()
        },
    ));
    let f = c.recv(WAIT).expect("a result");
    let Some(Body::Result(r)) = &f.body else { panic!("{f:?}") };
    assert_eq!(r.code, ErrorCode::DeadlineExceeded as i32, "the huge deadline became 100 ms");
    assert!(t.elapsed() < Duration::from_millis(550), "{:?}", t.elapsed());
}

#[test]
fn calls_held_for_auth_count_against_the_in_flight_slots() {
    let w = world_with(false, |o| o.limits.max_in_flight = 3);
    let mut c = Raw::connect(&w.sock);
    c.send(&[preface(), hello(Some(v1::hello::Auth::Key(v1::KeyProof::default())))].concat());
    let f = c.recv(WAIT).expect("HelloOk with a challenge");
    assert!(matches!(f.body, Some(Body::HelloOk(_))));
    for id in 1..=8u64 {
        c.send(&schema_call(id, Default::default()));
    }
    // Three are held; the other five are refused `busy` at once, never queued.
    let mut busy = 0;
    while busy < 5 {
        let f = c.recv(WAIT).expect("busy results");
        if let Some(Body::Result(r)) = &f.body {
            assert_eq!(r.code, ErrorCode::Busy as i32);
            busy += 1;
        }
    }
    assert!(c.recv(Duration::from_millis(300)).is_none(), "the three held calls stay held");
}
