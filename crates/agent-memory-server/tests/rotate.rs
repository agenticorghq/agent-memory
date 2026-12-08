//! A8: `tls rotate` on a running server (AC-4's rotation part, SC-12's second pin): the next key
//! becomes current without a restart, identity files written before the rotation keep working
//! through their second pin, and only an admin can rotate.
#![forbid(unsafe_code)]

mod support;

use std::time::Duration;

use agent_memory_cli::transport::{self, ConnectError, Target};
use agent_memory_proto::proof;
use support::*;

const T: Duration = Duration::from_secs(5);

fn pins(list: &[String]) -> Vec<[u8; 32]> {
    list.iter().filter_map(|p| proof::parse_pin(p)).collect()
}

fn target(w: &World, pins: Vec<[u8; 32]>) -> Target {
    Target::Tls {
        host: "127.0.0.1".into(),
        port: w.tls_addr().port(),
        pins,
    }
}

#[test]
fn rotating_promotes_the_next_key_and_old_identity_files_still_connect_ac_4() {
    let mut w = World::new();
    w.init_agent("backend");
    let before = w.pins();
    // The identity file written now carries [current, next].
    let tls_env = w.tls_env(&w.repo);
    assert_eq!(run_cli(&tls_env, &["remember", "written before the rotation"]).code, 0);
    let rotated = w.cli(&["tls", "rotate"]);
    assert_eq!(rotated.code, 0, "{}", rotated.all());
    let after: Vec<String> = rotated.out.lines().map(str::to_string).collect();
    assert_eq!(after.len(), 2, "{}", rotated.out);
    assert_eq!(after[0], before[1], "the old next key is the new current one");
    assert_ne!(after[1], before[0], "and a fresh key is next");
    assert_eq!(w.running().gateway.pins(), after);
    // A client holding the old pair connects (through the second pin); the old current pin alone no
    // longer does; the new pair does.
    transport::connect(&target(&w, pins(&before)), None, T).expect("the old pair still matches");
    assert!(matches!(
        transport::connect(&target(&w, pins(&before[..1])), None, T),
        Err(ConnectError::WrongServer(_))
    ));
    transport::connect(&target(&w, pins(&after)), None, T).expect("the new pair matches");
    // The CLI with the old identity file recalls what it wrote.
    let recalled = run_cli(&tls_env, &["recall", "written before the rotation"]);
    assert_eq!(recalled.code, 0, "{}", recalled.all());
    assert!(recalled.out.contains("before the rotation"), "{}", recalled.out);
    // New identity files carry the new pins.
    let second = w.init_agent("ui");
    let _ = second;
    let id = agent_memory_cli::identity::find_all(&w.repo)
        .into_iter()
        .find_map(|(_, p)| p.ok().filter(|i| i.handle == "ui"))
        .unwrap();
    assert_eq!(id.pins, after);
    assert!(w.audit().contains("tls_rotated"));
    // The keys on disk are the rotated ones: a restart presents the same current key.
    w.restart();
    assert_eq!(w.running().identity.pins(), after);
    transport::connect(&target(&w, pins(&after[..1])), None, T).expect("the promoted key is the current one after a restart");
}

#[test]
fn only_an_admin_rotates() {
    let w = World::start(Opts {
        admin: false,
        ..Opts::default()
    });
    w.init_agent("backend");
    let out = w.cli(&["tls", "rotate"]);
    assert_eq!(out.code, 1, "{}", out.all());
    assert!(out.err.contains("forbidden"), "{}", out.err);
    assert_eq!(w.running().gateway.pins(), w.pins(), "nothing rotated");
}
