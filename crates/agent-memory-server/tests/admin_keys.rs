//! AC-10, AC-13 and AC-17 (P1a A1): admin keys are the only way to be admin. The owner key from
//! `init`, a service key from `init --service-admin` or `admin key add`, the offline recovery
//! with the server stopped, revocation on the next call, and the audit's credential id and kind.
#![forbid(unsafe_code)]

mod support;

use agent_memory_server::init;
use support::*;

fn world() -> World {
    World::start(Opts {
        admin: true,
        tls: false,
        ..Opts::default()
    })
}

/// The environment of a host that holds a service key at `path`.
fn host_env(w: &World, path: &std::path::Path) -> agent_memory_cli::Env {
    let mut e = w.env.clone();
    e.config_dir = w.root.join("host-config");
    e.state_dir = w.root.join("host-state");
    e.set("AGENT_MEMORY_ADMIN_KEY", &path.to_string_lossy());
    e.set("AGENT_MEMORY_SERVER", &format!("unix:{}", w.sock.display()));
    e.set("AGENT_MEMORY_SERVER_ID", &w.server_id);
    e
}

#[test]
fn a_service_key_added_by_the_owner_administers_until_it_is_revoked_ac_10_13_17() {
    let w = world();
    let keyfile = w.root.join("host-private").join("service.key");
    let added = w.cli(&[
        "admin",
        "key",
        "add",
        "--kind",
        "service",
        "--name",
        "agentic-org",
        "--out",
        &keyfile.to_string_lossy(),
    ]);
    assert_eq!(added.code, 0, "{}", added.all());
    assert_eq!(agent_memory_platform::fs::mode_of(&keyfile).unwrap(), 0o600);
    let id = added.out.split_whitespace().nth(1).unwrap().to_string();
    assert!(id.starts_with("adm_"), "{}", added.out);
    let list = w.cli(&["admin", "key", "list"]);
    assert!(
        list.out.contains(&id) && list.out.contains("service") && list.out.contains("owner"),
        "{}",
        list.out
    );
    // The host administers with its key alone.
    let host = host_env(&w, &keyfile);
    let agents = run_cli(&host, &["agent", "list"]);
    assert_eq!(agents.code, 0, "{}", agents.all());
    // An agent token never reaches admin operations (AC-10), whoever holds it.
    let audit = w.audit();
    assert!(
        audit
            .lines()
            .any(|l| l.starts_with("admin_op") && l.contains(&id) && l.contains(" service ")),
        "the host's operation is audited with its id and kind: {audit}"
    );
    assert!(
        audit.lines().any(|l| l.starts_with("admin_key_added") && l.contains(" owner ")),
        "{audit}"
    );
    // Revoking the key ends it on the next call.
    let revoked = w.cli(&["admin", "key", "revoke", &id]);
    assert_eq!(revoked.code, 0, "{}", revoked.all());
    let after = run_cli(&host, &["agent", "list"]);
    assert_eq!(after.code, 1, "{}", after.all());
    assert!(after.err.contains("unauthenticated"), "{}", after.err);
    assert!(w.cli(&["admin", "key", "list"]).out.contains("revoked"));
    assert!(w.audit().contains("admin_key_revoked"));
    // A service key cannot be added with a kind the server does not know.
    assert_eq!(w.cli(&["admin", "key", "add", "--kind", "polkit"]).code, 2);
}

#[test]
fn init_creates_the_owner_key_and_a_service_key_and_never_overwrites_ac_17() {
    let w = world();
    // `init --service-admin <path>` in a second data root.
    let root = w.root.join("data2");
    let service = w.root.join("svc").join("host.key");
    let mut opts = init::InitOptions::new(
        agent_memory_server::Layout::new(&root),
        agent_memory_server::Settings {
            tls_listen: "127.0.0.1:0".into(),
            socket: Some(w.root.join("run2.sock").to_string_lossy().into_owned()),
        },
    );
    opts.config_dir = Some(w.root.join("cfg2"));
    opts.service_admin = Some(service.clone());
    let report = init::run(opts).unwrap();
    let (owner_id, owner_path) = report.admin.clone().unwrap();
    let (service_id, service_path) = report.service.clone().unwrap();
    assert_eq!(service_path, service);
    for p in [&owner_path, &service_path] {
        assert_eq!(std::fs::metadata(p).unwrap().len(), 180);
        assert_eq!(agent_memory_platform::fs::mode_of(p).unwrap(), 0o600);
    }
    assert!(owner_path.ends_with(format!("{owner_id}.key")));
    assert_eq!(std::fs::read_to_string(init::id_sidecar(&service_path)).unwrap().trim(), service_id);
    // A second `--service-admin` at the same path never replaces the key.
    let mut again = init::InitOptions::new(
        agent_memory_server::Layout::new(w.root.join("data3")),
        agent_memory_server::Settings::default(),
    );
    again.owner_admin_key = false;
    again.service_admin = Some(service.clone());
    assert!(init::run(again).is_err(), "an existing key file is never replaced");
}

#[test]
fn with_every_admin_key_lost_a_one_shot_offline_add_recovers_ac_17() {
    let mut w = world();
    // Direct access to the data root is admin, but only with the server stopped.
    let cfg = w.root.join("recovered-config");
    let refused = init::add_admin_key_offline(&w.layout, agent_memory_proto::v1::AdminKeyKind::Owner, None, Some(&cfg), None);
    assert!(refused.unwrap_err().contains("running"), "the server holds the instance lock");
    // Revoke the only key, stop, recover.
    let old = w.running().gateway.auth.admin_keys().remove(0).id;
    w.running().gateway.auth.revoke_admin_key(&old, "adm_test").unwrap().unwrap();
    w.stop();
    let (id, path) = init::add_admin_key_offline(&w.layout, agent_memory_proto::v1::AdminKeyKind::Owner, None, Some(&cfg), None).unwrap();
    assert!(path.starts_with(&cfg) && agent_memory_platform::fs::mode_of(&path).unwrap() == 0o600);
    w.restart();
    // Memory backend: the restart seeds the credentials from registry.db; the new key is there.
    let keys = w.running().gateway.auth.admin_keys();
    assert!(keys.iter().any(|k| k.id == id && !k.revoked), "{keys:?}");
    let mut env = w.env.clone();
    env.config_dir = cfg;
    assert_eq!(run_cli(&env, &["agent", "list"]).code, 0);
}

#[test]
fn the_owner_key_approves_its_own_init_and_login_as_enroll_auto_ac_5() {
    let w = world();
    w.init_agent("backend");
    let owner = w.running().gateway.auth.admin_keys().remove(0).id;
    let audit = w.audit();
    let auto: Vec<&str> = audit.lines().filter(|l| l.starts_with("enroll_auto")).collect();
    assert_eq!(auto.len(), 1, "{audit}");
    assert!(
        auto[0].contains(&owner) && auto[0].contains(" owner "),
        "the key's id and kind: {}",
        auto[0]
    );
    // The device was enrolled by the owner key.
    let dev = w.running().gateway.auth.devices(None).remove(0);
    assert_eq!(dev.enrolled_by, owner);
}

#[test]
fn a_service_key_works_without_the_server_id_which_is_learned_on_the_pinned_connection() {
    let w = World::start(Opts {
        admin: true,
        tls: true,
        ..Opts::default()
    });
    let keyfile = w.root.join("host-private").join("service.key");
    let added = w.cli(&[
        "admin",
        "key",
        "add",
        "--kind",
        "service",
        "--name",
        "ci-host",
        "--out",
        &keyfile.to_string_lossy(),
    ]);
    assert_eq!(added.code, 0, "{}", added.all());
    let mut host = w.env.clone();
    host.config_dir = w.root.join("host-config");
    host.state_dir = w.root.join("host-state");
    host.set("AGENT_MEMORY_ADMIN_KEY", &keyfile.to_string_lossy());
    host.set("AGENT_MEMORY_SERVER", &format!("tls://{}", w.tls_addr()));
    host.set("AGENT_MEMORY_SERVER_PIN", &w.pins().join(","));
    // No AGENT_MEMORY_SERVER_ID: the id is learned from the server on the pinned connection.
    let listed = run_cli(&host, &["agent", "list"]);
    assert_eq!(listed.code, 0, "{}", listed.all());
    // The same over the Unix socket.
    let mut unix = host.clone();
    unix.set("AGENT_MEMORY_SERVER", &format!("unix:{}", w.sock.display()));
    unix.set("AGENT_MEMORY_SERVER_PIN", "");
    assert_eq!(run_cli(&unix, &["agent", "list"]).code, 0);
    // The variable stays an override: a wrong id is a proof for no server, as before.
    host.set("AGENT_MEMORY_SERVER_ID", "srv_not_this_server");
    let wrong = run_cli(&host, &["agent", "list"]);
    assert_eq!(wrong.code, 1, "{}", wrong.all());
    // The right id works too.
    host.set("AGENT_MEMORY_SERVER_ID", &w.server_id);
    assert_eq!(run_cli(&host, &["agent", "list"]).code, 0);
    // A wrong pin never gets as far as learning an id.
    let mut pinned = host.clone();
    pinned.set("AGENT_MEMORY_SERVER_ID", "");
    pinned.set("AGENT_MEMORY_SERVER_PIN", &format!("sha256:{}", "0".repeat(64)));
    let refused = run_cli(&pinned, &["agent", "list"]);
    assert_ne!(refused.code, 0, "{}", refused.all());
}
