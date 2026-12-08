//! P1a A1: the registry's v2 migration (round 18): `admin_credentials` rebuilt for the kinds
//! `owner`, `service` and `fido2` with a required key; rows of the v1 kinds that P0 never wrote
//! are refused, and a refused migration leaves the registry at version 1.
#![forbid(unsafe_code)]

use agent_memory_store_sqlite::{SqliteRegistry, REGISTRY_STEPS};
use rusqlite::Connection;

fn v1(path: &std::path::Path, extra: &str) {
    let c = Connection::open(path).unwrap();
    c.execute_batch(REGISTRY_STEPS[0].sql).unwrap();
    c.execute_batch(extra).unwrap();
    c.execute_batch("PRAGMA user_version = 1").unwrap();
}

fn dir(tag: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("am-regv2-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn a_v1_registry_with_valid_rows_migrates_and_keeps_them() {
    let d = dir("ok");
    let path = d.join("registry.db");
    v1(
        &path,
        "INSERT INTO admin_credentials(id, kind, name, public_key, created_at) VALUES ('adm_a', 'service', 'host', x'04', 5);
         INSERT INTO admin_credentials(id, kind, name, public_key, created_at) VALUES ('adm_b', 'fido2', 'token', x'04', 6);",
    );
    let reg = SqliteRegistry::open(&path).expect("migrates");
    use agent_memory_core::storage::Registry;
    let snap = reg.credential_snapshot().unwrap();
    assert_eq!(snap.admin_keys.len(), 2);
    let c = Connection::open(&path).unwrap();
    let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(v, 2);
    // The new table refuses the removed kinds and a missing key.
    for bad in [
        "INSERT INTO admin_credentials(id, kind, name, public_key, created_at) VALUES ('x', 'polkit', 'n', x'04', 1)",
        "INSERT INTO admin_credentials(id, kind, name, public_key, created_at) VALUES ('x', 'unprotected', 'n', x'04', 1)",
        "INSERT INTO admin_credentials(id, kind, name, created_at) VALUES ('x', 'owner', 'n', 1)",
    ] {
        assert!(c.execute_batch(bad).is_err(), "{bad}");
    }
    c.execute_batch("INSERT INTO admin_credentials(id, kind, name, public_key, created_at) VALUES ('adm_c', 'owner', 'me', x'04', 7)")
        .unwrap();
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_v1_polkit_row_refuses_the_migration_and_leaves_version_1() {
    let d = dir("polkit");
    let path = d.join("registry.db");
    v1(
        &path,
        "INSERT INTO admin_credentials(id, kind, name, created_at) VALUES ('adm_p', 'polkit', 'person', 5);",
    );
    assert!(SqliteRegistry::open(&path).is_err(), "a polkit key cannot exist and is refused");
    let c = Connection::open(&path).unwrap();
    let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(v, 1, "the failed step rolled back");
    let n: i64 = c.query_row("SELECT count(*) FROM admin_credentials", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
    let _ = std::fs::remove_dir_all(d);
}
