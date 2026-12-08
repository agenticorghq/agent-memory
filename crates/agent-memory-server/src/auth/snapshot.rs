//! Reads P0's JSON snapshot of the credential state (`server/auth.json`) for the one-time import
//! into `registry.db` (P1a A1). Nothing writes the snapshot any more.

use serde_json::Value;

use super::*;

fn unhex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks(2)
        .filter_map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
        .collect()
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
