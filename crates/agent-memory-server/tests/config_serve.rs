//! F2: the configuration file reaches a running server (architecture §12): listeners, token and
//! device-code lifetimes, recall and limits; a flag-level override beats the file, a bad value is
//! an error naming the key, an unknown key a warning.
#![forbid(unsafe_code)]

mod support;

use agent_memory_server::config_file::FileConfig;
use agent_memory_server::init::{self, InitOptions};
use agent_memory_server::{BackendChoice, Layout, ServeConfig, Settings};
use support::temp_root;

fn started(file: &str, tweak: impl FnOnce(&mut ServeConfig, &std::path::Path)) -> (agent_memory_server::Running, std::path::PathBuf) {
    let root = temp_root("cf");
    let layout = Layout::new(root.join("data"));
    let settings = Settings {
        tls_listen: "127.0.0.1:0".into(),
        socket: Some(root.join("run/s.sock").to_string_lossy().into_owned()),
    };
    let mut o = InitOptions::new(layout.clone(), settings);
    o.owner_admin_key = true;
    o.config_dir = Some(root.join("config"));
    init::run(o).expect("init");
    let mut cfg = ServeConfig::new(layout);
    cfg.backend = BackendChoice::Memory;
    cfg.file = FileConfig::from_text(file, "config.toml").expect("a valid file");
    tweak(&mut cfg, &root);
    (agent_memory_server::start(cfg).expect("start"), root)
}

#[test]
fn the_file_sets_the_listeners_lifetimes_and_limits() {
    let (r, root) = started(
        "[server]\nlisten = [\"tls://127.0.0.1:0\"]\n[auth]\nagent_token_minutes = 5\nenrollment_minutes = 3\n[limits]\nnotes_max_tokens = 900\n",
        |_, _| {},
    );
    assert!(r.unix_path.is_none(), "listen names no unix socket, so none is opened");
    assert!(r.tls_addr.is_some());
    assert_eq!(r.gateway.auth.enroll_ttl_ms(), 3 * 60_000);
    r.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_flag_level_override_beats_the_file_and_no_file_keeps_the_settings() {
    let (r, root) = started("[server]\nlisten = [\"tls://127.0.0.1:0\"]\n", |cfg, root| {
        cfg.unix_socket = Some(Some(root.join("run/over.sock")));
    });
    assert!(
        r.unix_path.as_ref().is_some_and(|p| p.ends_with("over.sock")),
        "the override opens its socket"
    );
    r.shutdown();
    let _ = std::fs::remove_dir_all(root);
    let (r, root) = started("", |cfg, _| cfg.tls_listen = Some(None));
    assert!(
        r.unix_path.is_some() && r.tls_addr.is_none(),
        "settings.json's socket, the flag's no TLS"
    );
    assert_eq!(r.gateway.auth.enroll_ttl_ms(), 600_000, "the default device-code lifetime");
    r.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn bad_values_and_unknown_keys() {
    let e = FileConfig::from_text("[recall]\ndeadline_ms = 5\n", "config.toml").unwrap_err();
    assert!(e.contains("recall.deadline_ms") && e.contains("config.toml:2"), "{e}");
    let c = FileConfig::from_text("[recall]\nvector_wait_ms = 5\n", "config.toml").unwrap();
    assert!(c.warnings[0].contains("unknown key recall.vector_wait_ms"));
}
