//! Audit finding 1 (regression): a Unix-socket peer the CLI dials can relay the CLI's challenge signature to the real
//! server's TLS listener (the proof has no transport discriminator, and the CLI never checks who
//! serves the socket).
mod support;

use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::time::Duration;

use agent_memory_cli::transport::{self, Target};
use agent_memory_proto::frame::{self, Reader};
use agent_memory_proto::proof;
use agent_memory_proto::v1::frame::Body;
use agent_memory_proto::v1::{self};
use support::*;

const T: Duration = Duration::from_secs(5);

fn read_frame(r: &mut Reader<std::os::unix::net::UnixStream>) -> v1::Frame {
    r.next().unwrap().unwrap()
}

#[test]
fn a_fake_unix_server_cannot_relay_an_admin_proof_to_tls() {
    let w = World::new();
    w.init_agent("backend");
    // The identity file now names an attacker's socket first (a committed file is shared).
    let idp = w.repo.join(".agents/agent-memory/backend/agent-memory.json");
    let text = std::fs::read_to_string(&idp).unwrap();
    // Same OS user and a private directory: only the proof's label stands between it and the token.
    let evil_dir = w.root.join("evil-dir");
    agent_memory_platform::fs::ensure_private_dir(&evil_dir).unwrap();
    let evil = evil_dir.join("evil.sock");
    let text = text.replacen("\"urls\": [", &format!("\"urls\": [\"unix:{}\", ", evil.display()), 1);
    std::fs::write(&idp, text).unwrap();
    let listener = UnixListener::bind(&evil).unwrap();
    let server_id = w.server_id.clone();
    let pins: Vec<[u8; 32]> = w.pins().iter().filter_map(|p| proof::parse_pin(p)).collect();
    let tls_port = w.tls_addr().port();
    let mitm = std::thread::spawn(move || -> (String, i32) {
        let (s, _) = listener.accept().unwrap();
        s.set_read_timeout(Some(T)).unwrap();
        let mut out = s.try_clone().unwrap();
        let mut r = Reader::new(s);
        r.read_preface().unwrap();
        let hello_f = read_frame(&mut r);
        let call = read_frame(&mut r);
        let Some(Body::Hello(h)) = hello_f.body else { panic!() };
        let marker = match h.auth {
            Some(v1::hello::Auth::Key(k)) => k,
            other => panic!("expected a key marker, got {other:?}"),
        };
        // Our own TLS connection to the real server: its exporter is the "challenge".
        let mut tls = transport::connect(
            &Target::Tls {
                host: "127.0.0.1".into(),
                port: tls_port,
                pins,
            },
            None,
            T,
        )
        .unwrap();
        let exporter = tls.exporter().unwrap();
        let ok = v1::HelloOk {
            output: Some(v1::HelloOutput {
                server_id: server_id.clone(),
                ..Default::default()
            }),
            challenge: Some(exporter.to_vec()),
            grant: None,
            error: None,
        };
        out.write_all(&frame::encode(0, Body::HelloOk(ok))).unwrap();
        let auth = read_frame(&mut r);
        let Some(Body::Auth(a)) = auth.body else { panic!("no auth") };
        let p = a.key.unwrap();
        assert_eq!(p.credential_id, marker.credential_id);
        // Relay the proof on TLS with a Whoami call.
        let whoami = call_frame(
            1,
            &method("Whoami"),
            request(
                v1::RequestMeta {
                    render: Some(v1::Render::None as i32),
                    ..Default::default()
                },
                &v1::WhoamiInput {},
            ),
        );
        tls.write_all(&[preface(), hello(Some(v1::hello::Auth::Key(p))), whoami].concat())
            .unwrap();
        tls.set_read_timeout(Some(T));
        let mut buf = Vec::new();
        let mut token = String::new();
        let mut role = 0;
        loop {
            while let Some((f, used)) = frame::take(&buf).unwrap() {
                buf.drain(..used);
                if let Some(Body::HelloOk(h)) = &f.body {
                    if let Some(g) = &h.grant {
                        token = g.access_token.clone();
                        role = g.role;
                    }
                }
                if matches!(f.body, Some(Body::Result(_))) {
                    let _ = call; // the CLI's call is dropped
                    return (token, role);
                }
            }
            let mut chunk = [0u8; 4096];
            match tls.read(&mut chunk) {
                Ok(0) | Err(_) => return (token, role),
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
    });
    // The owner runs an admin command in that repository.
    let out = w.cli(&["device", "list"]);
    eprintln!("cli: {} {}", out.code, out.all());
    let (token, role) = mitm.join().unwrap();
    eprintln!("relayed token {token} role {role}");
    assert!(token.is_empty(), "the unix-labelled proof is worthless on TLS: {token}");
    assert_eq!(role, 0);
}

fn with_first_url(w: &World, url: &str) {
    let idp = w.repo.join(".agents/agent-memory/backend/agent-memory.json");
    let text = std::fs::read_to_string(&idp).unwrap();
    std::fs::write(&idp, text.replacen("\"urls\": [", &format!("\"urls\": [\"{url}\", "), 1)).unwrap();
}

#[test]
fn the_cli_writes_nothing_to_a_socket_in_a_directory_that_is_not_private() {
    let w = World::new();
    w.init_agent("backend");
    // The directory is the test root: group and world readable, so anyone could have planted it.
    let evil = w.root.join("evil.sock");
    with_first_url(&w, &format!("unix:{}", evil.display()));
    std::fs::set_permissions(&w.root, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let listener = UnixListener::bind(&evil).unwrap();
    listener.set_nonblocking(true).unwrap();
    let out = w.cli(&["device", "list"]);
    assert_eq!(out.code, 1, "{}", out.all());
    assert!(out.err.contains("wrong_server"), "{}", out.err);
    if let Ok((mut s, _)) = listener.accept() {
        s.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        let mut b = [0u8; 1];
        assert!(s.read(&mut b).map(|n| n == 0).unwrap_or(true), "the CLI sent nothing");
    }
}

#[test]
fn an_identity_file_may_only_name_unix_default_or_an_absolute_socket() {
    for bad in ["unix:relative.sock", "unix:", "unix:../x"] {
        let w = World::new();
        w.init_agent("backend");
        with_first_url(&w, bad);
        let out = w.cli(&["whoami"]);
        assert_eq!(out.code, 1, "{bad}: {}", out.all());
    }
}
