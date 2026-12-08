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

#[test]
fn a_second_rotation_inside_the_window_is_refused_unless_forced() {
    let mut w = World::start(Opts {
        virtual_clock: true,
        ..Opts::default()
    });
    let clock = w.virtual_clock.clone().unwrap();
    w.init_agent("backend");
    let first = w.cli(&["tls", "rotate"]);
    assert_eq!(first.code, 0, "{}", first.all());
    let pins_after_first = w.running().gateway.pins();
    // Two hours later, with no pin update in between: refused, with the reason and the way out.
    clock.advance(2 * 3600 * 1000).unwrap();
    let again = w.cli(&["tls", "rotate"]);
    assert_eq!(again.code, 1, "{}", again.all());
    assert!(again.err.contains("conflict"), "{}", again.err);
    assert!(
        again
            .err
            .contains("clients pinned to the previous key will fail; update identity-file pins first"),
        "{}",
        again.err
    );
    assert!(again.err.contains("--force"), "{}", again.err);
    assert_eq!(w.running().gateway.pins(), pins_after_first, "nothing rotated");
    // The refusal survives a restart: the time is on disk.
    w.restart();
    assert!(w.running().gateway.tls().unwrap().last_rotated_ms().is_some());
    assert_eq!(w.cli(&["tls", "rotate"]).code, 1);
    assert_eq!(w.running().gateway.pins(), pins_after_first);
    // `--force` rotates anyway, and the window restarts from it.
    let forced = w.cli(&["tls", "rotate", "--force"]);
    assert_eq!(forced.code, 0, "{}", forced.all());
    let pins_forced: Vec<String> = forced.out.lines().map(str::to_string).collect();
    assert_eq!(pins_forced[0], pins_after_first[1], "the next key became current");
    assert_eq!(w.cli(&["tls", "rotate"]).code, 1);
    // After the window (24 hours by default) it rotates without a flag.
    w.virtual_clock.clone().unwrap().advance(25 * 3600 * 1000).unwrap();
    let later = w.cli(&["tls", "rotate"]);
    assert_eq!(later.code, 0, "{}", later.all());
    // The window is configurable.
    let tls = w.running().gateway.tls().unwrap().clone();
    tls.set_window(Duration::from_secs(600));
    assert_eq!(w.cli(&["tls", "rotate"]).code, 1, "inside ten minutes");
    w.virtual_clock.clone().unwrap().advance(11 * 60 * 1000).unwrap();
    assert_eq!(w.cli(&["tls", "rotate"]).code, 0, "after ten minutes");
    let audit = w.audit();
    // The log of this run: the forced rotation, the one after the window and the one after ten
    // minutes (the refusals are admin operations that rotated nothing).
    assert_eq!(audit.matches("tls_rotated").count(), 3, "{audit}");
}
