//! SC-12 (TLS: 1.3 only, ring, no plaintext listener, a token on every connection, the pin check
//! before any frame, a second pin during rotation, no session tickets, no early data), AC-4 (TLS
//! pinning) and AC-7 (a device proof is bound to its connection: the TLS exporter on TLS, the
//! server's challenge on the Unix socket).
#![forbid(unsafe_code)]

mod support;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use agent_memory_cli::keys;
use agent_memory_cli::transport::{self, ConnectError, Target, Wire};
use agent_memory_proto::frame;
use agent_memory_proto::proof;
use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1::frame::Body;
use agent_memory_proto::v1::{self, ErrorCode};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use support::*;

const T: Duration = Duration::from_secs(5);

fn pins(w: &World) -> Vec<[u8; 32]> {
    w.pins().iter().filter_map(|p| proof::parse_pin(p)).collect()
}

fn target(w: &World, pins: Vec<[u8; 32]>) -> Target {
    Target::Tls {
        host: "127.0.0.1".into(),
        port: w.tls_addr().port(),
        pins,
    }
}

/// Reads frames from a wire until one satisfies `done` (or the wire closes).
fn frames_until(wire: &mut Wire, mut done: impl FnMut(&v1::Frame) -> bool) -> Vec<v1::Frame> {
    wire.set_read_timeout(Some(T));
    let (mut buf, mut out) = (Vec::new(), Vec::new());
    loop {
        while let Some((f, used)) = frame::take(&buf).unwrap() {
            buf.drain(..used);
            let stop = done(&f);
            out.push(f);
            if stop {
                return out;
            }
        }
        let mut chunk = [0u8; 4096];
        match wire.read(&mut chunk) {
            Ok(0) | Err(_) => return out,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
}

fn is_result(f: &v1::Frame) -> bool {
    matches!(f.body, Some(Body::Result(_)))
}

#[derive(Debug)]
struct AcceptAll(rustls::crypto::WebPkiSupportedAlgorithms);

impl ServerCertVerifier for AcceptAll {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("no TLS 1.2".into()))
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.0)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.supported_schemes()
    }
}

fn client_config(alpn: &[&[u8]]) -> Arc<rustls::ClientConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let algs = provider.signature_verification_algorithms;
    let mut c = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAll(algs)))
        .with_no_client_auth();
    c.alpn_protocols = alpn.iter().map(|a| a.to_vec()).collect();
    // The most generous client: it stores any ticket and would send early data.
    c.resumption = rustls::client::Resumption::in_memory_sessions(8);
    c.enable_early_data = true;
    Arc::new(c)
}

fn handshake(w: &World, config: Arc<rustls::ClientConfig>) -> Result<(rustls::ClientConnection, TcpStream), std::io::Error> {
    let mut tcp = TcpStream::connect(w.tls_addr())?;
    tcp.set_read_timeout(Some(T))?;
    let mut conn = rustls::ClientConnection::new(config, ServerName::try_from("agent-memoryd").unwrap()).map_err(std::io::Error::other)?;
    while conn.is_handshaking() {
        conn.complete_io(&mut tcp)?;
    }
    Ok((conn, tcp))
}

#[test]
fn tls_1_3_alpn_amp_no_tickets_no_resumption_no_early_data() {
    let w = World::new();
    let config = client_config(&[b"amp/1"]);
    for round in 0..3 {
        let (mut conn, mut tcp) = handshake(&w, config.clone()).expect("handshake");
        assert_eq!(conn.protocol_version(), Some(rustls::ProtocolVersion::TLSv1_3));
        assert_eq!(conn.alpn_protocol(), Some(&b"amp/1"[..]));
        assert_eq!(
            conn.handshake_kind(),
            Some(rustls::HandshakeKind::Full),
            "round {round}: the server sends no tickets, so nothing resumes"
        );
        assert!(conn.early_data().is_none(), "no early data is offered without a ticket");
        // Talk a little, so any post-handshake ticket would have arrived and been stored.
        let bytes = [
            preface(),
            hello(None),
            call_frame(1, &method("Hello"), request(Default::default(), &v1::HelloInput::default())),
        ]
        .concat();
        conn.writer().write_all(&bytes).unwrap();
        let mut stream = rustls::Stream::new(&mut conn, &mut tcp);
        let mut buf = [0u8; 2048];
        assert!(stream.read(&mut buf).unwrap() > 0);
    }
}

#[test]
fn another_alpn_is_refused_and_there_is_no_plaintext_listener() {
    let w = World::new();
    assert!(
        handshake(&w, client_config(&[b"h2"])).is_err(),
        "ALPN h2 is not offered (the HTTP edge is P3b)"
    );
    // Without ALPN the handshake completes, then the server hangs up: it serves AMP only.
    let (mut conn, mut tcp) = handshake(&w, client_config(&[])).expect("the handshake itself completes");
    conn.writer().write_all(&[preface(), hello(None)].concat()).unwrap();
    let mut stream = rustls::Stream::new(&mut conn, &mut tcp);
    let mut b = [0u8; 64];
    assert!(
        stream.read(&mut b).map_or(true, |n| n == 0),
        "no AMP frame comes back without amp/1"
    );
    // Plain bytes on the TLS port are not an AMP preface: the connection just closes.
    let mut tcp = TcpStream::connect(w.tls_addr()).unwrap();
    tcp.set_read_timeout(Some(T)).unwrap();
    tcp.write_all(b"AMP\x01").unwrap();
    let mut b = [0u8; 16];
    let n = tcp.read(&mut b).unwrap_or(0);
    // At most a TLS alert came back; never an AMP frame.
    assert!(n == 0 || b[0] == 0x15, "{:?}", &b[..n]);
}

#[test]
fn the_pin_is_checked_before_any_frame_and_a_second_pin_works() {
    let w = World::new();
    let good = pins(&w);
    assert_eq!(good.len(), 2, "current and next");
    let wrong = [0x11u8; 32];
    match transport::connect(&target(&w, vec![wrong]), Some(&[preface(), hello(None)].concat()), T) {
        Err(ConnectError::WrongServer(m)) => assert!(m.contains("no pin"), "{m}"),
        other => panic!("{:?}", other.map(|_| ())),
    }
    assert!(
        w.running().shared.connection_count() == 0,
        "the refused client never got as far as a connection"
    );
    // One matching pin among several is enough: the next key's pin, the current key's.
    for pin_set in [vec![wrong, good[0]], vec![wrong, good[1], good[0]], vec![good[0]]] {
        let mut wire = transport::connect(&target(&w, pin_set), None, T).expect("pinned connect");
        wire.write_all(&[preface(), hello(None)].concat()).unwrap();
        let f = frames_until(&mut wire, |f| matches!(f.body, Some(Body::HelloOk(_))));
        assert!(matches!(f.last().unwrap().body, Some(Body::HelloOk(_))));
    }
    // The next key's pin alone does not match the current key.
    assert!(matches!(
        transport::connect(&target(&w, vec![good[1]]), None, T),
        Err(ConnectError::WrongServer(_))
    ));
}

#[test]
fn rotation_to_the_next_key_needs_no_edit_of_identity_files() {
    let mut w = World::new();
    let before = pins(&w);
    w.stop();
    // `tls rotate` (P1a) promotes the next key; do by hand what it does.
    for ext in ["key", "crt"] {
        let dir = w.layout.server_dir();
        std::fs::remove_file(dir.join(format!("tls-current.{ext}"))).unwrap();
        std::fs::copy(dir.join(format!("tls-next.{ext}")), dir.join(format!("tls-current.{ext}"))).unwrap();
    }
    w.restart();
    // The identity files carry both pins, so they still match: through the second one.
    transport::connect(&target(&w, before.clone()), None, T).expect("a client holding [current, next] still connects");
    assert!(
        matches!(
            transport::connect(&target(&w, vec![before[0]]), None, T),
            Err(ConnectError::WrongServer(_))
        ),
        "the old key's pin alone no longer does"
    );
    assert_eq!(pins(&w)[0], before[1], "the new current key is the old next key");
}

#[test]
fn a_tls_connection_without_a_token_gets_only_hello_schema_and_enrollment() {
    let w = World::new();
    let mut wire = transport::connect(&target(&w, pins(&w)), None, T).unwrap();
    let rem = request(
        v1::RequestMeta {
            render: Some(v1::Render::Text as i32),
            ..Default::default()
        },
        &v1::RememberInput {
            text: "no credential, no write".into(),
            ..Default::default()
        },
    );
    let mut bytes = [preface(), hello(None)].concat();
    bytes.extend(call_frame(
        1,
        &method("Hello"),
        request(Default::default(), &v1::HelloInput::default()),
    ));
    bytes.extend(call_frame(
        2,
        &method("Schema"),
        request(Default::default(), &v1::SchemaInput { op: "remember".into() }),
    ));
    bytes.extend(call_frame(3, &method("Remember"), rem.clone()));
    bytes.extend(call_frame(
        4,
        &method("AgentList"),
        request(Default::default(), &v1::AgentListInput::default()),
    ));
    wire.write_all(&bytes).unwrap();
    let mut results = std::collections::BTreeMap::new();
    let mut seen = 0;
    for f in frames_until(&mut wire, |f| {
        seen += usize::from(is_result(f));
        seen == 4
    }) {
        if let Some(Body::Result(r)) = &f.body {
            results.insert(f.id, r.code);
        }
    }
    assert_eq!(results[&1], 0, "hello");
    assert_eq!(results[&2], 0, "schema");
    assert_eq!(results[&3], ErrorCode::Unauthenticated as i32, "remember needs a credential");
    assert_eq!(results[&4], ErrorCode::Unauthenticated as i32, "an admin operation too");
    // A bad token: HelloOk carries the refusal and calls answer the same.
    let mut wire = transport::connect(&target(&w, pins(&w)), None, T).unwrap();
    let bad = hello(Some(v1::hello::Auth::AccessToken(
        "amt_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into(),
    )));
    wire.write_all(&[preface(), bad, call_frame(1, &method("Remember"), rem)].concat())
        .unwrap();
    let fs = frames_until(&mut wire, is_result);
    match &fs[0].body {
        Some(Body::HelloOk(h)) => assert_eq!(h.error.as_ref().unwrap().code, ErrorCode::Unauthenticated as i32),
        other => panic!("{other:?}"),
    }
    assert_eq!(result_of(fs.last().unwrap()).code, ErrorCode::Unauthenticated as i32);
}

fn enrolled_device(w: &World) -> (String, String, agent_memory_cli::keys::DeviceKey) {
    w.init_agent("backend");
    let id = agent_memory_cli::identity::find_all(&w.repo).remove(0).1.unwrap();
    let dev = keys::load_device(&w.env, &id.server_id, &id.agent_id).unwrap().unwrap();
    (id.server_id, id.agent_id, dev)
}

fn proof_for(dev: &agent_memory_cli::keys::DeviceKey, server: &str, agent: &str, binding: &[u8], at_ms: i64) -> v1::KeyProof {
    proof_on(false, dev, server, agent, binding, at_ms)
}

fn proof_on(unix: bool, dev: &agent_memory_cli::keys::DeviceKey, server: &str, agent: &str, binding: &[u8], at_ms: i64) -> v1::KeyProof {
    let sig = dev
        .key
        .sign(&proof::auth_bytes_for(unix, server, binding, agent, &dev.device_id, at_ms as u64))
        .unwrap();
    v1::KeyProof {
        credential_id: dev.device_id.clone(),
        agent_id: Some(agent.to_string()),
        at: Some(ms_timestamp(at_ms)),
        signature: sig.to_vec(),
        authenticator_data: None,
    }
}

#[test]
fn a_device_proof_is_bound_to_its_tls_connection_ac_7() {
    let w = World::new();
    let (server, agent, dev) = enrolled_device(&w);
    let now = agent_memory_core::ports::Clock::now_ms(&agent_memory_core::ports::SystemClock);
    let whoami = || {
        call_frame(
            1,
            &method("Whoami"),
            request(
                v1::RequestMeta {
                    render: Some(v1::Render::None as i32),
                    ..Default::default()
                },
                &v1::WhoamiInput {},
            ),
        )
    };
    let mut a = transport::connect(&target(&w, pins(&w)), None, T).unwrap();
    let mut b = transport::connect(&target(&w, pins(&w)), None, T).unwrap();
    let (ex_a, ex_b) = (a.exporter().unwrap(), b.exporter().unwrap());
    assert_ne!(ex_a, ex_b);
    // The proof made for A, replayed on B: refused.
    let proof_a = proof_for(&dev, &server, &agent, &ex_a, now);
    b.write_all(&[preface(), hello(Some(v1::hello::Auth::Key(proof_a.clone()))), whoami()].concat())
        .unwrap();
    let fs = frames_until(&mut b, is_result);
    match &fs[0].body {
        Some(Body::HelloOk(h)) => {
            assert_eq!(h.error.as_ref().unwrap().code, ErrorCode::Unauthenticated as i32);
            assert!(h.grant.is_none());
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(result_of(fs.last().unwrap()).code, ErrorCode::Unauthenticated as i32);
    // On A it works: a grant in HelloOk and the pipelined call answered with it.
    a.write_all(&[preface(), hello(Some(v1::hello::Auth::Key(proof_a))), whoami()].concat())
        .unwrap();
    let fs = frames_until(&mut a, is_result);
    match &fs[0].body {
        Some(Body::HelloOk(h)) => {
            let g = h.grant.as_ref().expect("a grant");
            assert!(g.access_token.starts_with("amt_") && g.access_token.len() == 47);
            assert_eq!(g.agent_id.as_deref(), Some(agent.as_str()));
            assert_eq!(h.output.as_ref().unwrap().role, v1::Role::Agent as i32);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(result_of(fs.last().unwrap()).code, 0);
    // A stale time (outside ±120 s) is refused, on a fresh connection with the right binding.
    let mut c = transport::connect(&target(&w, pins(&w)), None, T).unwrap();
    let stale = proof_for(&dev, &server, &agent, &c.exporter().unwrap(), now - 121_000);
    c.write_all(&[preface(), hello(Some(v1::hello::Auth::Key(stale))), whoami()].concat())
        .unwrap();
    let fs = frames_until(&mut c, is_result);
    assert!(matches!(&fs[0].body, Some(Body::HelloOk(h)) if h.error.is_some()));
}

#[test]
fn over_the_unix_socket_the_server_challenges_and_the_proof_signs_the_challenge() {
    let w = World::new();
    let (server, agent, dev) = enrolled_device(&w);
    let now = agent_memory_core::ports::Clock::now_ms(&agent_memory_core::ports::SystemClock);
    let marker = v1::KeyProof {
        credential_id: dev.device_id.clone(),
        agent_id: Some(agent.clone()),
        at: Some(ms_timestamp(now)),
        signature: vec![],
        authenticator_data: None,
    };
    let whoami = || {
        call_frame(
            1,
            &method("Whoami"),
            request(
                v1::RequestMeta {
                    render: Some(v1::Render::None as i32),
                    ..Default::default()
                },
                &v1::WhoamiInput {},
            ),
        )
    };
    // A proof over the wrong challenge fails; over the right one, the held call is released.
    for honest in [false, true] {
        let mut c = Raw::connect(&w.sock);
        c.send(&[preface(), hello(Some(v1::hello::Auth::Key(marker.clone()))), whoami()].concat());
        let challenge = match c.recv(T).unwrap().body {
            Some(Body::HelloOk(h)) => h.challenge.expect("a challenge"),
            other => panic!("{other:?}"),
        };
        assert_eq!(challenge.len(), 32);
        let signed = if honest { challenge.clone() } else { vec![7u8; 32] };
        let proof = proof_on(true, &dev, &server, &agent, &signed, now);
        c.send(&frame::encode(0, Body::Auth(v1::Auth { key: Some(proof) })));
        let h = match c.recv(T).unwrap().body {
            Some(Body::HelloOk(h)) => h,
            other => panic!("{other:?}"),
        };
        let r = c.recv(T).unwrap();
        if honest {
            assert!(h.grant.is_some() && h.error.is_none());
            assert_eq!(result_of(&r).code, 0, "the call held for the proof ran with the grant");
        } else {
            assert_eq!(h.error.unwrap().code, ErrorCode::Unauthenticated as i32);
            assert_eq!(result_of(&r).code, ErrorCode::Unauthenticated as i32);
        }
    }
}
