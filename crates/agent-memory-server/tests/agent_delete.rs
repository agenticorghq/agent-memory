//! A11 (part): `agent delete` (storage §12, access §6.7, AC-14): archive moves the store to
//! `trash/`, the registry says archived, every credential of the agent is revoked, an archived
//! agent answers `not_found`; `--purge` removes it for good.
#![forbid(unsafe_code)]

mod support;

use agent_memory_server::BackendChoice;
use support::*;

fn world() -> World {
    World::start(Opts {
        backend: BackendChoice::Sqlite,
        tls: false,
        ..Opts::default()
    })
}

#[test]
fn delete_archives_revokes_every_credential_and_the_agent_answers_not_found_ac_14() {
    let w = world();
    w.init_agent("backend");
    assert_eq!(w.cli(&["remember", "a memory that will be archived"]).code, 0);
    let id = agent_memory_cli::identity::find_all(&w.repo).remove(0).1.unwrap();
    let auth = &w.running().gateway.auth;
    let host = w.cli(&["token", "issue", &id.agent_id, "--ttl-s", "600"]);
    assert_eq!(host.code, 0, "{}", host.all());
    let token = host.out.lines().find(|l| l.starts_with("amt_")).unwrap().to_string();
    assert!(auth.check_token(&token).is_ok());
    let dir_before = w.layout.root.join("agents");
    let n_before = std::fs::read_dir(&dir_before).unwrap().count();
    let out = w.cli(&["agent", "delete", &id.agent_id]);
    assert_eq!(out.code, 0, "{}", out.all());
    assert!(
        out.out.contains("archived") && out.out.contains("credentials revoked"),
        "{}",
        out.out
    );
    // The store moved to trash/; the registry says archived.
    assert_eq!(std::fs::read_dir(&dir_before).unwrap().count(), n_before - 1);
    assert_eq!(std::fs::read_dir(w.layout.root.join("trash")).unwrap().count(), 1);
    let shown = w.cli(&["agent", "show", &id.agent_id]);
    assert!(shown.out.contains("archived"), "{}", shown.all());
    assert!(w.cli(&["agent", "list"]).out.contains("archived"));
    // Every credential is revoked: the device, its tokens, the host token.
    assert!(auth.check_token(&token).is_err(), "the host token is revoked");
    assert!(auth.devices(Some(&id.agent_id)).iter().all(|d| d.revoked));
    let denied = w.cli(&["recall", "archived"]);
    assert_eq!(denied.code, 1, "{}", denied.all());
    assert!(denied.err.contains("unauthenticated"), "{}", denied.err);
    // Deleting twice is a conflict; purging removes it for good.
    assert_eq!(w.cli(&["agent", "delete", &id.agent_id]).code, 1);
    let purged = w.cli(&["agent", "delete", &id.agent_id, "--purge"]);
    assert_eq!(purged.code, 0, "{}", purged.all());
    assert_eq!(std::fs::read_dir(w.layout.root.join("trash")).unwrap().count(), 0);
    assert_eq!(w.cli(&["agent", "show", &id.agent_id]).code, 1);
    let audit = w.audit();
    assert!(
        audit.contains("agent_archived") && audit.contains("agent_purged") && audit.contains("agent_credentials_revoked"),
        "{audit}"
    );
}

#[test]
fn an_agent_cannot_delete_itself_and_an_unknown_agent_is_not_found() {
    let w = World::start(Opts {
        admin: false,
        backend: BackendChoice::Sqlite,
        tls: false,
        ..Opts::default()
    });
    w.init_agent("backend");
    let id = agent_memory_cli::identity::find_all(&w.repo).remove(0).1.unwrap();
    let out = w.cli(&["agent", "delete", &id.agent_id]);
    assert_eq!(out.code, 1, "{}", out.all());
    assert!(out.err.contains("forbidden"), "{}", out.err);
    let mut admin = w.env.clone();
    admin.config_dir = w.root.join("admin-config");
    let missing = run_cli(&admin, &["agent", "delete", "agt_nope"]);
    assert_eq!(missing.code, 1, "{}", missing.all());
    assert!(missing.err.contains("not_found"), "{}", missing.err);
}
