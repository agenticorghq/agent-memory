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

#[test]
fn the_housekeeping_thread_sweeps_stale_uploads_checkpoints_and_old_archives() {
    let mut w = world();
    w.init_agent("backend");
    w.stop();
    let root = w.layout.root.clone();
    let age = |p: &std::path::Path, days: u64| {
        std::fs::File::open(p)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(days * 24 * 3600))
            .unwrap();
    };
    let put = |rel: &str, days: u64| {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"x").unwrap();
        age(&p, days);
    };
    put("uploads/up_stale.part", 2);
    put("uploads/up_stale.export", 2);
    put("uploads/up_fresh.part", 0);
    put("imports/stale.json", 2);
    put("imports/fresh.json", 0);
    for (name, days) in [("gone--111111111111", 31), ("kept--222222222222", 5)] {
        let d = root.join("trash").join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("memory.db"), b"x").unwrap();
        age(&d, days);
    }
    w.restart();
    let t = std::time::Instant::now();
    while root.join("trash/gone--111111111111").exists() {
        assert!(t.elapsed() < std::time::Duration::from_secs(10), "the sweep did not run");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    for gone in ["uploads/up_stale.part", "uploads/up_stale.export", "imports/stale.json"] {
        assert!(!root.join(gone).exists(), "{gone}");
    }
    for kept in ["uploads/up_fresh.part", "imports/fresh.json", "trash/kept--222222222222/memory.db"] {
        assert!(root.join(kept).exists(), "{kept}");
    }
}

#[test]
fn purge_removes_an_archive_saved_under_the_suffixed_name() {
    let w = world();
    w.init_agent("backend");
    let id = agent_memory_cli::identity::find_all(&w.repo).remove(0).1.unwrap();
    assert_eq!(w.cli(&["agent", "delete", &id.agent_id]).code, 0);
    let trash = w.layout.root.join("trash");
    let first = std::fs::read_dir(&trash).unwrap().next().unwrap().unwrap().path();
    // A copy of the archive attached again, then archived again: its name is taken.
    let copy = w.root.join("copy");
    let cp = std::process::Command::new("cp").arg("-r").arg(&first).arg(&copy).status().unwrap();
    assert!(cp.success());
    let attached = w.cli(&["agent", "attach", copy.to_str().unwrap(), "--agent-id", &id.agent_id]);
    assert_eq!(attached.code, 0, "{}", attached.all());
    assert_eq!(w.cli(&["agent", "delete", &id.agent_id]).code, 0);
    assert_eq!(
        std::fs::read_dir(&trash).unwrap().count(),
        2,
        "the second archive got a suffixed name"
    );
    let purged = w.cli(&["agent", "delete", &id.agent_id, "--purge"]);
    assert_eq!(purged.code, 0, "{}", purged.all());
    assert_eq!(std::fs::read_dir(&trash).unwrap().count(), 0, "both archives are gone");
}
