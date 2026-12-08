//! P1a-A1: the registry's credential tables (storage §7.5): devices, enrollments, admin
//! credentials, access tokens and the audit log. Secrets are never stored. Every
//! `RegistryChange::Credentials` is one `FULL` transaction.

use agent_memory_core::credentials::*;
use agent_memory_core::storage::{StoreError, StoreErrorKind};
use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::rows::{err, integrity};

fn protection_word(w: &str) -> &str {
    match w {
        "secure_enclave" | "tpm" | "keychain" | "secret_service" | "file" => w,
        _ => "file",
    }
}

fn device(r: &Row<'_>) -> rusqlite::Result<DeviceRec> {
    Ok(DeviceRec {
        id: r.get(0)?,
        agent_id: r.get(1)?,
        public_key: r.get(2)?,
        protection: r.get(3)?,
        name: r.get(4)?,
        platform: r.get(5)?,
        enrolled_by: r.get(6)?,
        enrolled_at: r.get(7)?,
        last_used_at: r.get(8)?,
        revoked_at: r.get(9)?,
    })
}

const DEVICE: &str =
    "SELECT id, agent_id, public_key, protection, name, platform, enrolled_by, enrolled_at, last_used_at, revoked_at FROM devices";

fn admin(r: &Row<'_>) -> rusqlite::Result<Result<AdminKeyRec, String>> {
    let kind: String = r.get(1)?;
    let (id, name, public_key, created_at, revoked_at) = (r.get(0)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?);
    Ok(AdminKind::from_word(&kind)
        .map(|kind| AdminKeyRec {
            id,
            kind,
            name,
            public_key,
            created_at,
            revoked_at,
        })
        .ok_or(kind))
}

const ADMIN: &str = "SELECT id, kind, name, public_key, created_at, revoked_at FROM admin_credentials";

fn token(r: &Row<'_>) -> rusqlite::Result<TokenRec> {
    let role: String = r.get(2)?;
    Ok(TokenRec {
        id: r.get(0)?,
        hash: r.get(1)?,
        role: if role == "admin" { TokenRole::Admin } else { TokenRole::Agent },
        agent_id: r.get(3)?,
        credential_id: r.get(4)?,
        label: r.get(5)?,
        created_at: r.get(6)?,
        expires_at: r.get(7)?,
        revoked_at: r.get(8)?,
    })
}

const TOKEN: &str = "SELECT id, hash, role, agent_id, credential_id, label, created_at, expires_at, revoked_at FROM access_tokens";

fn enrollment(r: &Row<'_>) -> rusqlite::Result<EnrollmentRec> {
    let create: Option<String> = r.get(3)?;
    let create = create.and_then(|text| {
        let pairs = crate::json::parse_object(&text)?;
        let get = |k: &str| pairs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        Some((get("handle")?, get("display_name")?))
    });
    let state: String = r.get(10)?;
    Ok(EnrollmentRec {
        id: r.get(0)?,
        code_hash: r.get(1)?,
        agent_id: r.get(2)?,
        create,
        public_key: r.get(4)?,
        protection: r.get(5)?,
        name: r.get(6)?,
        platform: r.get(7)?,
        source: r.get(8)?,
        nonce: r.get(9)?,
        state: EnrollmentState::from_word(&state),
        created_at: r.get(11)?,
        expires_at: r.get(12)?,
        admin_key: r.get::<_, i64>(13)? != 0,
        credential_id: r.get(14)?,
        agent_result: r.get(15)?,
    })
}

const ENROLLMENT: &str = "SELECT id, code_hash, agent_id, create_spec, public_key, protection, name, platform, source, nonce, state,
    created_at, expires_at, admin_key, credential_id, agent_result FROM enrollments";

pub fn token_by_hash(c: &Connection, hash: &str) -> Result<Option<AccessToken>, StoreError> {
    let Some(rec) = c
        .query_row(&format!("{TOKEN} WHERE hash = ?"), [hash], token)
        .optional()
        .map_err(|e| err("registry token", e))?
    else {
        return Ok(None);
    };
    let credential_revoked = credential_by_id(c, &rec.credential_id)?.is_some_and(|x| x.revoked());
    Ok(Some(AccessToken { rec, credential_revoked }))
}

pub fn credential_by_id(c: &Connection, id: &str) -> Result<Option<Credential>, StoreError> {
    if let Some(d) = c
        .query_row(&format!("{DEVICE} WHERE id = ?"), [id], device)
        .optional()
        .map_err(|e| err("registry credential", e))?
    {
        return Ok(Some(Credential::Device(d)));
    }
    match c
        .query_row(&format!("{ADMIN} WHERE id = ?"), [id], admin)
        .optional()
        .map_err(|e| err("registry credential", e))?
    {
        Some(Ok(k)) => Ok(Some(Credential::Admin(k))),
        Some(Err(_)) => Err(integrity("admin credential kind")),
        None => Ok(None),
    }
}

pub fn enrollment_by_code(c: &Connection, code_hash: &str) -> Result<Option<EnrollmentRec>, StoreError> {
    c.query_row(&format!("{ENROLLMENT} WHERE code_hash = ?"), [code_hash], enrollment)
        .optional()
        .map_err(|e| err("registry enrollment", e))
}

pub fn snapshot(c: &Connection) -> Result<CredentialSnapshot, StoreError> {
    fn all<T>(c: &Connection, sql: &str, f: impl FnMut(&Row<'_>) -> rusqlite::Result<T>) -> Result<Vec<T>, StoreError> {
        let mut st = c.prepare(sql).map_err(|e| err("registry snapshot", e))?;
        let rows = st.query_map([], f).map_err(|e| err("registry snapshot", e))?;
        rows.collect::<rusqlite::Result<_>>().map_err(|e| err("registry snapshot", e))
    }
    let mut admin_keys = Vec::new();
    for k in all(c, &format!("{ADMIN} ORDER BY id"), admin)? {
        admin_keys.push(k.map_err(|_| integrity("admin credential kind"))?);
    }
    Ok(CredentialSnapshot {
        devices: all(c, &format!("{DEVICE} ORDER BY id"), device)?,
        admin_keys,
        enrollments: all(c, &format!("{ENROLLMENT} ORDER BY id"), enrollment)?,
        tokens: all(c, &format!("{TOKEN} ORDER BY id"), token)?,
    })
}

pub fn auth_log(c: &Connection, after: i64, limit: u32) -> Result<Vec<AuthLogRow>, StoreError> {
    let mut st = c
        .prepare_cached(
            "SELECT seq, at, event, credential_id, agent_id, presence, source, detail FROM auth_log WHERE seq > ? ORDER BY seq LIMIT ?",
        )
        .map_err(|e| err("registry auth_log", e))?;
    let rows = st
        .query_map(params![after, i64::from(limit)], |r| {
            Ok(AuthLogRow {
                seq: r.get(0)?,
                at: r.get(1)?,
                event: r.get(2)?,
                credential_id: r.get(3)?,
                agent_id: r.get(4)?,
                kind: r.get(5)?,
                source: r.get(6)?,
                detail: r.get(7)?,
            })
        })
        .map_err(|e| err("registry auth_log", e))?;
    rows.collect::<rusqlite::Result<_>>().map_err(|e| err("registry auth_log", e))
}

fn put_device(c: &Connection, d: &DeviceRec) -> Result<(), StoreError> {
    c.execute(
        "INSERT INTO devices(id, agent_id, public_key, protection, name, platform, enrolled_by, enrolled_at, last_used_at, revoked_at)
         VALUES (?,?,?,?,?,?,?,?,?,?)
         ON CONFLICT(id) DO UPDATE SET protection = excluded.protection, name = excluded.name, platform = excluded.platform,
           last_used_at = excluded.last_used_at, revoked_at = excluded.revoked_at",
        params![
            d.id,
            d.agent_id,
            d.public_key,
            protection_word(&d.protection),
            d.name,
            d.platform,
            d.enrolled_by,
            d.enrolled_at,
            d.last_used_at,
            d.revoked_at
        ],
    )
    .map_err(|e| err("registry device", e))?;
    Ok(())
}

fn put_admin(c: &Connection, k: &AdminKeyRec) -> Result<(), StoreError> {
    c.execute(
        "INSERT INTO admin_credentials(id, kind, name, public_key, created_at, revoked_at) VALUES (?,?,?,?,?,?)
         ON CONFLICT(id) DO UPDATE SET kind = excluded.kind, name = excluded.name, revoked_at = excluded.revoked_at",
        params![k.id, k.kind.word(), k.name, k.public_key, k.created_at, k.revoked_at],
    )
    .map_err(|e| err("registry admin key", e))?;
    Ok(())
}

fn create_spec(e: &EnrollmentRec) -> Option<String> {
    e.create.as_ref().map(|(handle, display_name)| {
        crate::json::object(&[
            ("handle".to_string(), handle.clone()),
            ("display_name".to_string(), display_name.clone()),
        ])
    })
}

fn put_enrollment(c: &Connection, e: &EnrollmentRec, ignore: bool) -> Result<(), StoreError> {
    let verb = if ignore { "INSERT OR IGNORE" } else { "INSERT" };
    let tail = if ignore {
        ""
    } else {
        " ON CONFLICT(id) DO UPDATE SET state = excluded.state, credential_id = excluded.credential_id, agent_result = excluded.agent_result"
    };
    c.execute(
        &format!(
            "{verb} INTO enrollments(id, code_hash, agent_id, create_spec, public_key, protection, name, platform, source, nonce, state,
                created_at, expires_at, admin_key, credential_id, agent_result) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?){tail}"
        ),
        params![
            e.id,
            e.code_hash,
            e.agent_id,
            create_spec(e),
            e.public_key,
            e.protection,
            e.name,
            e.platform,
            e.source,
            e.nonce,
            e.state.word(),
            e.created_at,
            e.expires_at,
            i64::from(e.admin_key),
            e.credential_id,
            e.agent_result
        ],
    )
    .map_err(|e| err("registry enrollment", e))?;
    Ok(())
}

fn put_token(c: &Connection, t: &TokenRec, ignore: bool) -> Result<(), StoreError> {
    let verb = if ignore { "INSERT OR IGNORE" } else { "INSERT" };
    let tail = if ignore {
        ""
    } else {
        " ON CONFLICT(id) DO UPDATE SET revoked_at = excluded.revoked_at"
    };
    c.execute(
        &format!(
            "{verb} INTO access_tokens(id, hash, role, agent_id, credential_id, label, created_at, expires_at, revoked_at)
             VALUES (?,?,?,?,?,?,?,?,?){tail}"
        ),
        params![
            t.id,
            t.hash,
            t.role.word(),
            t.agent_id,
            t.credential_id,
            t.label,
            t.created_at,
            t.expires_at,
            t.revoked_at
        ],
    )
    .map_err(|e| err("registry token", e))?;
    Ok(())
}

fn expect_one(n: usize, what: &str) -> Result<(), StoreError> {
    if n == 0 {
        return Err(StoreError::new(StoreErrorKind::NotFound, format!("no such {what}")));
    }
    Ok(())
}

fn apply_one(c: &Connection, change: &CredentialChange) -> Result<(), StoreError> {
    let e = |op: &'static str| move |x| err(op, x);
    match change {
        CredentialChange::PutDevice(d) => put_device(c, d)?,
        CredentialChange::TouchDevice { id, at } => {
            let n = c
                .execute(
                    "UPDATE devices SET last_used_at = max(coalesce(last_used_at, ?1), ?1) WHERE id = ?2",
                    params![at, id],
                )
                .map_err(e("registry device"))?;
            expect_one(n, "device")?;
        }
        CredentialChange::RevokeDevice { id, at } => {
            let n = c
                .execute(
                    "UPDATE devices SET revoked_at = coalesce(revoked_at, ?1) WHERE id = ?2",
                    params![at, id],
                )
                .map_err(e("registry device"))?;
            expect_one(n, "device")?;
            c.execute(
                "UPDATE access_tokens SET revoked_at = ?1 WHERE credential_id = ?2 AND revoked_at IS NULL",
                params![at, id],
            )
            .map_err(e("registry token"))?;
        }
        CredentialChange::PutAdminKey(k) => put_admin(c, k)?,
        CredentialChange::RevokeAdminKey { id, at } => {
            let n = c
                .execute(
                    "UPDATE admin_credentials SET revoked_at = coalesce(revoked_at, ?1) WHERE id = ?2",
                    params![at, id],
                )
                .map_err(e("registry admin key"))?;
            expect_one(n, "admin key")?;
            c.execute(
                "UPDATE access_tokens SET revoked_at = ?1 WHERE credential_id = ?2 AND revoked_at IS NULL",
                params![at, id],
            )
            .map_err(e("registry token"))?;
        }
        CredentialChange::PutEnrollment(x) => put_enrollment(c, x, false)?,
        CredentialChange::SetEnrollment {
            id,
            state,
            credential_id,
            agent_result,
        } => {
            let n = c
                .execute(
                    "UPDATE enrollments SET state = ?1, credential_id = coalesce(?2, credential_id),
                       agent_result = coalesce(?3, agent_result) WHERE id = ?4",
                    params![state.word(), credential_id, agent_result, id],
                )
                .map_err(e("registry enrollment"))?;
            expect_one(n, "enrollment")?;
        }
        CredentialChange::DeleteEnrollmentsBefore { at } => {
            c.execute("DELETE FROM enrollments WHERE expires_at < ?", [at])
                .map_err(e("registry enrollment"))?;
        }
        CredentialChange::PutToken(t) => put_token(c, t, false)?,
        CredentialChange::RevokeToken { id, at } => {
            let n = c
                .execute(
                    "UPDATE access_tokens SET revoked_at = coalesce(revoked_at, ?1) WHERE id = ?2",
                    params![at, id],
                )
                .map_err(e("registry token"))?;
            expect_one(n, "token")?;
        }
        CredentialChange::RevokeAgent { agent, at } => {
            c.execute(
                "UPDATE access_tokens SET revoked_at = ?1 WHERE revoked_at IS NULL AND
                   (agent_id = ?2 OR credential_id IN (SELECT id FROM devices WHERE agent_id = ?2))",
                params![at, agent],
            )
            .map_err(e("registry token"))?;
            c.execute(
                "UPDATE devices SET revoked_at = coalesce(revoked_at, ?1) WHERE agent_id = ?2",
                params![at, agent],
            )
            .map_err(e("registry device"))?;
        }
        CredentialChange::PruneTokens { before } => {
            c.execute("DELETE FROM access_tokens WHERE expires_at < ?", [before])
                .map_err(e("registry token"))?;
        }
        CredentialChange::Log(row) => {
            c.execute(
                "INSERT INTO auth_log(at, event, credential_id, agent_id, presence, source, detail) VALUES (?,?,?,?,?,?,?)",
                params![
                    row.at,
                    row.event,
                    row.credential_id,
                    row.agent_id,
                    row.kind,
                    row.source,
                    if row.detail.is_empty() { "{}" } else { row.detail.as_str() }
                ],
            )
            .map_err(e("registry auth_log"))?;
        }
        CredentialChange::Import(snap) => {
            for d in &snap.devices {
                c.execute(
                    "INSERT OR IGNORE INTO devices(id, agent_id, public_key, protection, name, platform, enrolled_by, enrolled_at, last_used_at, revoked_at)
                     VALUES (?,?,?,?,?,?,?,?,?,?)",
                    params![
                        d.id,
                        d.agent_id,
                        d.public_key,
                        protection_word(&d.protection),
                        d.name,
                        d.platform,
                        d.enrolled_by,
                        d.enrolled_at,
                        d.last_used_at,
                        d.revoked_at
                    ],
                )
                .map_err(e("registry device"))?;
            }
            for k in &snap.admin_keys {
                c.execute(
                    "INSERT OR IGNORE INTO admin_credentials(id, kind, name, public_key, created_at, revoked_at) VALUES (?,?,?,?,?,?)",
                    params![k.id, k.kind.word(), k.name, k.public_key, k.created_at, k.revoked_at],
                )
                .map_err(e("registry admin key"))?;
            }
            for x in &snap.enrollments {
                put_enrollment(c, x, true)?;
            }
            for t in &snap.tokens {
                put_token(c, t, true)?;
            }
        }
    }
    Ok(())
}

/// Applies the changes in one transaction (the connection's `synchronous = FULL`).
pub fn apply(c: &Connection, changes: &[CredentialChange]) -> Result<(), StoreError> {
    c.execute_batch("BEGIN IMMEDIATE").map_err(|e| err("registry begin", e))?;
    let r = changes.iter().try_for_each(|ch| apply_one(c, ch));
    match r {
        Ok(()) => c.execute_batch("COMMIT").map_err(|e| {
            let _ = c.execute_batch("ROLLBACK");
            err("registry commit", e)
        }),
        Err(e) => {
            let _ = c.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}
