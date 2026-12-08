//! P1a-A1: the registry's credential records on every backend (storage §5, §7.5; access §9).

use std::sync::Arc;

use agent_memory_core::credentials::*;
use agent_memory_core::storage::*;

use super::*;

fn store(b: &Arc<dyn Backend>, agent: &str) -> Result<(), String> {
    s(b.create(&NewStore {
        store_id: format!("st-{agent}"),
        agent: agent.into(),
        display_name: agent.into(),
        settings: vec![],
        created_at: 1,
    }))
    .map(|_| ())
}

fn dev(id: &str, agent: &str) -> DeviceRec {
    DeviceRec {
        id: id.into(),
        agent_id: agent.into(),
        public_key: vec![4; 65],
        protection: "file".into(),
        name: "laptop".into(),
        platform: "linux".into(),
        enrolled_by: "adm_owner".into(),
        enrolled_at: 10,
        last_used_at: None,
        revoked_at: None,
    }
}

fn adm(id: &str, kind: AdminKind) -> AdminKeyRec {
    AdminKeyRec {
        id: id.into(),
        kind,
        name: format!("{id}-name"),
        public_key: vec![4; 65],
        created_at: 11,
        revoked_at: None,
    }
}

fn tok(id: &str, hash: &str, credential: &str, agent: Option<&str>) -> TokenRec {
    TokenRec {
        id: id.into(),
        hash: hash.into(),
        role: if agent.is_some() { TokenRole::Agent } else { TokenRole::Admin },
        agent_id: agent.map(str::to_string),
        credential_id: credential.into(),
        label: String::new(),
        created_at: 20,
        expires_at: 20 + 3_600_000,
        revoked_at: None,
    }
}

fn enr(id: &str, code: &str) -> EnrollmentRec {
    EnrollmentRec {
        id: id.into(),
        code_hash: code.into(),
        agent_id: None,
        create: Some(("backend".into(), "Backend agent".into())),
        admin_key: false,
        public_key: vec![4; 65],
        protection: "file".into(),
        name: "laptop".into(),
        platform: "linux".into(),
        source: "unix".into(),
        nonce: vec![7; 32],
        state: EnrollmentState::Pending,
        created_at: 30,
        expires_at: 30 + 600_000,
        credential_id: None,
        agent_result: None,
    }
}

fn log(event: &str, credential: &str, kind: Option<&str>) -> AuthLogRow {
    AuthLogRow {
        seq: 0,
        at: 40,
        event: event.into(),
        credential_id: Some(credential.into()),
        agent_id: None,
        kind: kind.map(str::to_string),
        source: Some("unix".into()),
        detail: "{}".into(),
    }
}

fn apply(b: &Arc<dyn Backend>, changes: Vec<CredentialChange>) -> Result<(), String> {
    s(b.registry().apply(RegistryChange::Credentials(changes)))
}

/// Devices, admin keys, enrollments, tokens and the audit log: lookups, revocation that reaches
/// the tokens obtained with a credential, whole-or-nothing batches, the idempotent import.
pub(super) fn credential_records(kind: BackendKind) -> Result<(), String> {
    let inst = kind.make()?;
    let b = &inst.backend;
    let reg = b.registry();
    store(b, "agt_a")?;
    store(b, "agt_b")?;
    apply(
        b,
        vec![
            CredentialChange::PutDevice(dev("dev_1", "agt_a")),
            CredentialChange::PutDevice(dev("dev_2", "agt_b")),
            CredentialChange::PutAdminKey(adm("adm_owner", AdminKind::Owner)),
            CredentialChange::PutAdminKey(adm("adm_svc", AdminKind::Service)),
            CredentialChange::PutToken(tok("tok_d1", "h-d1", "dev_1", Some("agt_a"))),
            CredentialChange::PutToken(tok("tok_d2", "h-d2", "dev_2", Some("agt_b"))),
            CredentialChange::PutToken(tok("tok_o", "h-o", "adm_owner", None)),
            CredentialChange::PutToken(tok("tok_s", "h-s", "adm_svc", None)),
            // a host token: its credential is its own id
            CredentialChange::PutToken(tok("tok_host", "h-host", "tok_host", Some("agt_a"))),
            CredentialChange::PutEnrollment(enr("enr_1", "code-1")),
            CredentialChange::Log(log("enroll_requested", "", None)),
            CredentialChange::Log(log("admin_op", "adm_owner", Some("owner"))),
        ],
    )?;
    // Lookups.
    let t = s(reg.token(&"h-d1".to_string()))?.ok_or("token by hash")?;
    ensure!(
        t.rec.id == "tok_d1" && !t.credential_revoked && t.rec.role == TokenRole::Agent,
        "token: {t:?}"
    );
    ensure!(s(reg.token(&"nope".to_string()))?.is_none(), "unknown token hash");
    match s(reg.credential(&"dev_1".to_string()))? {
        Some(Credential::Device(d)) => ensure!(d.agent_id == "agt_a" && d.protection == "file", "device: {d:?}"),
        other => return Err(format!("dev_1: {other:?}")),
    }
    match s(reg.credential(&"adm_svc".to_string()))? {
        Some(Credential::Admin(k)) => ensure!(k.kind == AdminKind::Service && k.public_key.len() == 65, "admin key: {k:?}"),
        other => return Err(format!("adm_svc: {other:?}")),
    }
    ensure!(s(reg.credential(&"dev_zzz".to_string()))?.is_none(), "unknown credential");
    let e = s(reg.enrollment(&"code-1".to_string()))?.ok_or("enrollment by code")?;
    ensure!(
        e.create == Some(("backend".into(), "Backend agent".into())) && e.state == EnrollmentState::Pending && e.nonce == vec![7; 32],
        "enrollment: {e:?}"
    );
    // A token hash and a code hash are unique.
    let dup = apply(b, vec![CredentialChange::PutToken(tok("tok_x", "h-d1", "dev_1", Some("agt_a")))]);
    ensure!(dup.is_err(), "a second token with the same hash");
    let dup = apply(b, vec![CredentialChange::PutEnrollment(enr("enr_2", "code-1"))]);
    ensure!(dup.is_err(), "a second enrollment with the same code hash");
    // A batch is whole or nothing: the revocation is rolled back with the failing change.
    let bad = apply(
        b,
        vec![
            CredentialChange::RevokeDevice {
                id: "dev_1".into(),
                at: 50,
            },
            CredentialChange::RevokeToken {
                id: "tok_missing".into(),
                at: 50,
            },
        ],
    );
    ensure!(bad.is_err(), "a missing token fails the batch");
    ensure!(
        matches!(s(reg.credential(&"dev_1".to_string()))?, Some(Credential::Device(d)) if d.revoked_at.is_none()),
        "the failed batch changed nothing"
    );
    // Approving an enrollment, touching a device.
    apply(
        b,
        vec![
            CredentialChange::SetEnrollment {
                id: "enr_1".into(),
                state: EnrollmentState::Approved,
                credential_id: Some("dev_1".into()),
                agent_result: Some("agt_a".into()),
            },
            CredentialChange::TouchDevice {
                id: "dev_1".into(),
                at: 60,
            },
            CredentialChange::TouchDevice {
                id: "dev_1".into(),
                at: 55,
            },
        ],
    )?;
    let e = s(reg.enrollment(&"code-1".to_string()))?.ok_or("enrollment")?;
    ensure!(
        e.state == EnrollmentState::Approved && e.credential_id.as_deref() == Some("dev_1") && e.agent_result.as_deref() == Some("agt_a"),
        "approved: {e:?}"
    );
    // Revoking a device revokes the tokens obtained with it, and only those.
    apply(
        b,
        vec![CredentialChange::RevokeDevice {
            id: "dev_1".into(),
            at: 70,
        }],
    )?;
    let t = s(reg.token(&"h-d1".to_string()))?.ok_or("token")?;
    ensure!(
        t.rec.revoked_at == Some(70) && t.credential_revoked,
        "device revocation reaches its token: {t:?}"
    );
    ensure!(
        s(reg.token(&"h-d2".to_string()))?.is_some_and(|t| t.rec.revoked_at.is_none() && !t.credential_revoked),
        "another device's token is untouched"
    );
    ensure!(
        s(reg.token(&"h-host".to_string()))?.is_some_and(|t| t.rec.revoked_at.is_none()),
        "a host token is not the device's"
    );
    // An admin key's revocation ends its tokens; the other key's stay.
    apply(
        b,
        vec![CredentialChange::RevokeAdminKey {
            id: "adm_svc".into(),
            at: 80,
        }],
    )?;
    ensure!(
        s(reg.token(&"h-s".to_string()))?.is_some_and(|t| t.rec.revoked_at == Some(80) && t.credential_revoked),
        "the revoked key's token"
    );
    ensure!(
        s(reg.token(&"h-o".to_string()))?.is_some_and(|t| t.rec.revoked_at.is_none() && !t.credential_revoked),
        "the owner key's token"
    );
    // Agent-wide revocation: devices and every token bound to the agent, host tokens included.
    apply(
        b,
        vec![CredentialChange::RevokeAgent {
            agent: "agt_b".into(),
            at: 90,
        }],
    )?;
    ensure!(
        s(reg.token(&"h-d2".to_string()))?.is_some_and(|t| t.rec.revoked_at == Some(90)),
        "agent revocation reaches the device's token"
    );
    apply(
        b,
        vec![CredentialChange::RevokeAgent {
            agent: "agt_a".into(),
            at: 91,
        }],
    )?;
    ensure!(
        s(reg.token(&"h-host".to_string()))?.is_some_and(|t| t.rec.revoked_at == Some(91)),
        "agent revocation reaches a host token"
    );
    // The snapshot has every record; the audit log is ordered and carries the kind.
    let snap = s(reg.credential_snapshot())?;
    ensure!(
        snap.devices.len() == 2 && snap.admin_keys.len() == 2 && snap.tokens.len() == 5 && snap.enrollments.len() == 1,
        "snapshot: {snap:?}"
    );
    let rows = s(reg.auth_log(0, 10))?;
    ensure!(
        rows.len() == 2
            && rows[0].seq < rows[1].seq
            && rows[1].kind.as_deref() == Some("owner")
            && rows[1].credential_id.as_deref() == Some("adm_owner"),
        "auth_log: {rows:?}"
    );
    ensure!(s(reg.auth_log(rows[0].seq, 10))?.len() == 1, "auth_log after a seq");
    // Pruning expired tokens and old enrollments.
    apply(
        b,
        vec![
            CredentialChange::PruneTokens { before: 20 + 3_600_001 },
            CredentialChange::DeleteEnrollmentsBefore { at: 30 + 600_001 },
        ],
    )?;
    let snap = s(reg.credential_snapshot())?;
    ensure!(snap.tokens.is_empty() && snap.enrollments.is_empty(), "pruned: {snap:?}");
    Ok(())
}

/// The snapshot import inserts what is absent and changes nothing that exists, so repeating it
/// (a crash before the file was renamed) is harmless.
pub(super) fn credential_import_is_idempotent(kind: BackendKind) -> Result<(), String> {
    let inst = kind.make()?;
    let b = &inst.backend;
    store(b, "agt_a")?;
    let snap = CredentialSnapshot {
        devices: vec![dev("dev_1", "agt_a")],
        admin_keys: vec![adm("adm_owner", AdminKind::Owner)],
        enrollments: vec![enr("enr_1", "code-1")],
        tokens: vec![tok("tok_1", "h-1", "dev_1", Some("agt_a"))],
    };
    apply(b, vec![CredentialChange::Import(Box::new(snap.clone()))])?;
    apply(
        b,
        vec![CredentialChange::RevokeToken {
            id: "tok_1".into(),
            at: 99,
        }],
    )?;
    // Importing again must not bring the revoked token back.
    apply(b, vec![CredentialChange::Import(Box::new(snap.clone()))])?;
    let now = s(b.registry().credential_snapshot())?;
    ensure!(
        now.devices.len() == 1 && now.admin_keys.len() == 1 && now.tokens.len() == 1,
        "no duplicates: {now:?}"
    );
    ensure!(
        now.tokens[0].revoked_at == Some(99),
        "the revoked token stays revoked: {:?}",
        now.tokens
    );
    Ok(())
}

/// Every credential survives a restart of a durable backend (the memory backend has none).
pub(super) fn credentials_survive_reopen(kind: BackendKind) -> Result<(), String> {
    let inst = kind.make()?;
    let b = &inst.backend;
    store(b, "agt_a")?;
    apply(
        b,
        vec![
            CredentialChange::PutDevice(dev("dev_1", "agt_a")),
            CredentialChange::PutAdminKey(adm("adm_owner", AdminKind::Owner)),
            CredentialChange::PutToken(tok("tok_1", "h-1", "dev_1", Some("agt_a"))),
            CredentialChange::Log(log("token_issued", "dev_1", None)),
        ],
    )?;
    let Some(dir) = &inst.dir else { return Ok(()) };
    let mut cfg = agent_memory_store_sqlite::SqliteConfig::new(dir.path.clone());
    if kind == BackendKind::SqliteNormal {
        cfg.durability = agent_memory_store_sqlite::Durability::Normal;
    }
    let again = s(agent_memory_store_sqlite::SqliteBackend::open(cfg))?;
    let snap = s(again.registry().credential_snapshot())?;
    ensure!(
        snap.devices.len() == 1 && snap.admin_keys.len() == 1 && snap.tokens.len() == 1,
        "after reopen: {snap:?}"
    );
    ensure!(s(again.registry().auth_log(0, 10))?.len() == 1, "the audit survives");
    Ok(())
}
