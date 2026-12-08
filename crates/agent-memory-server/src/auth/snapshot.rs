//! The JSON snapshot of the credential state (`server/auth.json`).

use serde_json::{json, Value};

use super::*;

fn hex(b: &[u8]) -> String {
    proof::hex(b)
}

fn unhex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks(2)
        .filter_map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
        .collect()
}

pub(super) fn state_to_json(s: &State) -> String {
    let devices: Vec<Value> = s
        .devices
        .values()
        .map(|d| {
            json!({"id": d.id, "agent_id": d.agent_id, "name": d.name, "platform": d.platform, "protection": d.protection,
                   "public_key": hex(&d.public_key), "enrolled_at": d.enrolled_at, "last_used_at": d.last_used_at,
                   "revoked": d.revoked, "enrolled_by": d.enrolled_by})
        })
        .collect();
    let admin_keys: Vec<Value> = s
        .admin_keys
        .values()
        .map(|k| json!({"id": k.id, "kind": k.kind, "name": k.name, "public_key": hex(&k.public_key), "created_at": k.created_at, "revoked": k.revoked}))
        .collect();
    let enrollments: Vec<Value> = s
        .enrollments
        .values()
        .map(|e| {
            json!({"id": e.id, "code_hash": e.code_hash, "agent_id": e.spec.agent_id,
                   "create": e.spec.create.as_ref().map(|(h, n)| json!({"handle": h, "display_name": n})),
                   "admin_key": e.spec.admin_key, "device_name": e.spec.device_name, "platform": e.spec.platform,
                   "protection": e.spec.protection, "public_key": hex(&e.spec.public_key), "source": e.spec.source,
                   "nonce": hex(&e.nonce), "created_at": e.created_at, "expires_at": e.expires_at, "state": e.state.word(),
                   "device_id": e.device_id, "agent_result": e.agent_result})
        })
        .collect();
    let tokens: Vec<Value> = s
        .tokens
        .values()
        .map(|t| {
            json!({"token_id": t.token_id, "hash": t.hash, "credential_id": t.credential_id, "agent": t.agent,
                   "role": t.role as i32, "issued_at": t.issued_at, "expires_at": t.expires_at, "revoked": t.revoked, "label": t.label})
        })
        .collect();
    let v = json!({"version": 1, "devices": devices, "admin_keys": admin_keys, "enrollments": enrollments, "tokens": tokens});
    serde_json::to_string(&v).unwrap_or_default()
}

pub(super) fn parse_state(text: &str) -> Result<State, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("auth.json: {e}"))?;
    let s = |x: &Value, k: &str| x.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let i = |x: &Value, k: &str| x.get(k).and_then(Value::as_i64).unwrap_or(0);
    let b = |x: &Value, k: &str| x.get(k).and_then(Value::as_bool).unwrap_or(false);
    let list = |k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    let mut st = State::default();
    for d in list("devices") {
        let dev = Device {
            id: s(&d, "id"),
            agent_id: s(&d, "agent_id"),
            name: s(&d, "name"),
            platform: s(&d, "platform"),
            protection: i(&d, "protection") as i32,
            public_key: unhex(&s(&d, "public_key")),
            enrolled_at: i(&d, "enrolled_at"),
            last_used_at: d.get("last_used_at").and_then(Value::as_i64),
            revoked: b(&d, "revoked"),
            enrolled_by: s(&d, "enrolled_by"),
        };
        st.devices.insert(dev.id.clone(), dev);
    }
    for k in list("admin_keys") {
        let key = AdminKey {
            id: s(&k, "id"),
            kind: i(&k, "kind") as i32,
            name: s(&k, "name"),
            public_key: unhex(&s(&k, "public_key")),
            created_at: i(&k, "created_at"),
            revoked: b(&k, "revoked"),
        };
        st.admin_keys.insert(key.id.clone(), key);
    }
    for e in list("enrollments") {
        let create = e
            .get("create")
            .filter(|c| !c.is_null())
            .map(|c| (s(c, "handle"), s(c, "display_name")));
        let rec = Enrollment {
            id: s(&e, "id"),
            code_hash: s(&e, "code_hash"),
            spec: NewEnrollment {
                agent_id: e.get("agent_id").and_then(Value::as_str).map(str::to_string),
                create,
                admin_key: b(&e, "admin_key"),
                device_name: s(&e, "device_name"),
                platform: s(&e, "platform"),
                protection: i(&e, "protection") as i32,
                public_key: unhex(&s(&e, "public_key")),
                source: s(&e, "source"),
            },
            nonce: unhex(&s(&e, "nonce")),
            created_at: i(&e, "created_at"),
            expires_at: i(&e, "expires_at"),
            state: match s(&e, "state").as_str() {
                "approved" => EnrollState::Approved,
                "denied" => EnrollState::Denied,
                _ => EnrollState::Pending,
            },
            device_id: e.get("device_id").and_then(Value::as_str).map(str::to_string),
            agent_result: e.get("agent_result").and_then(Value::as_str).map(str::to_string),
        };
        st.enrollments.insert(rec.id.clone(), rec);
    }
    for t in list("tokens") {
        let rec = TokenRec {
            token_id: s(&t, "token_id"),
            hash: s(&t, "hash"),
            credential_id: s(&t, "credential_id"),
            agent: t.get("agent").and_then(Value::as_str).map(str::to_string),
            role: Role::try_from(i(&t, "role") as i32).unwrap_or(Role::Agent),
            issued_at: i(&t, "issued_at"),
            expires_at: i(&t, "expires_at"),
            revoked: b(&t, "revoked"),
            label: s(&t, "label"),
        };
        st.tokens.insert(rec.hash.clone(), rec);
    }
    Ok(st)
}
