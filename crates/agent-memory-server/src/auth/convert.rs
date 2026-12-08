//! Registry records to the service's in-memory records and back (P1a A1).

use super::*;

pub(super) fn protection_word(p: i32) -> &'static str {
    match p {
        1 => "secure_enclave",
        2 => "tpm",
        3 => "keychain",
        6 => "fido2",
        _ => "file",
    }
}

pub(super) fn protection_code(w: &str) -> i32 {
    match w {
        "secure_enclave" => 1,
        "tpm" => 2,
        "keychain" => 3,
        "fido2" => 6,
        _ => 5,
    }
}

pub(super) fn admin_kind(code: i32) -> AdminKind {
    match code {
        c if c == AdminKeyKind::Owner as i32 => AdminKind::Owner,
        c if c == AdminKeyKind::Fido2 as i32 => AdminKind::Fido2,
        _ => AdminKind::Service,
    }
}

pub(super) fn admin_kind_code(k: AdminKind) -> i32 {
    match k {
        AdminKind::Owner => AdminKeyKind::Owner as i32,
        AdminKind::Service => AdminKeyKind::Service as i32,
        AdminKind::Fido2 => AdminKeyKind::Fido2 as i32,
    }
}

pub(super) fn device_rec(d: &Device) -> rec::DeviceRec {
    rec::DeviceRec {
        id: d.id.clone(),
        agent_id: d.agent_id.clone(),
        public_key: d.public_key.clone(),
        protection: protection_word(d.protection).into(),
        name: d.name.clone(),
        platform: d.platform.clone(),
        enrolled_by: d.enrolled_by.clone(),
        enrolled_at: d.enrolled_at,
        last_used_at: d.last_used_at,
        revoked_at: d.revoked.then_some(d.enrolled_at.max(d.last_used_at.unwrap_or(0))),
    }
}

pub(super) fn device_of(r: rec::DeviceRec) -> Device {
    Device {
        id: r.id,
        agent_id: r.agent_id,
        name: r.name,
        platform: r.platform,
        protection: protection_code(&r.protection),
        public_key: r.public_key,
        enrolled_at: r.enrolled_at,
        last_used_at: r.last_used_at,
        revoked: r.revoked_at.is_some(),
        enrolled_by: r.enrolled_by,
    }
}

pub(super) fn admin_rec(k: &AdminKey) -> rec::AdminKeyRec {
    rec::AdminKeyRec {
        id: k.id.clone(),
        kind: admin_kind(k.kind),
        name: k.name.clone(),
        public_key: k.public_key.clone(),
        created_at: k.created_at,
        revoked_at: k.revoked.then_some(k.created_at),
    }
}

pub(super) fn admin_of(r: rec::AdminKeyRec) -> AdminKey {
    AdminKey {
        id: r.id,
        kind: admin_kind_code(r.kind),
        name: r.name,
        public_key: r.public_key,
        created_at: r.created_at,
        revoked: r.revoked_at.is_some(),
    }
}

pub(super) fn enrollment_rec(e: &Enrollment) -> rec::EnrollmentRec {
    rec::EnrollmentRec {
        id: e.id.clone(),
        code_hash: e.code_hash.clone(),
        agent_id: e.spec.agent_id.clone(),
        create: e.spec.create.clone(),
        admin_key: e.spec.admin_key,
        public_key: e.spec.public_key.clone(),
        protection: protection_word(e.spec.protection).into(),
        name: e.spec.device_name.clone(),
        platform: e.spec.platform.clone(),
        source: e.spec.source.clone(),
        nonce: e.nonce.clone(),
        state: match e.state {
            EnrollState::Pending => EnrollmentState::Pending,
            EnrollState::Approved => EnrollmentState::Approved,
            EnrollState::Denied => EnrollmentState::Denied,
        },
        created_at: e.created_at,
        expires_at: e.expires_at,
        credential_id: e.device_id.clone(),
        agent_result: e.agent_result.clone(),
    }
}

pub(super) fn enrollment_of(r: rec::EnrollmentRec) -> Enrollment {
    Enrollment {
        id: r.id,
        code_hash: r.code_hash,
        spec: NewEnrollment {
            agent_id: r.agent_id,
            create: r.create,
            admin_key: r.admin_key,
            device_name: r.name,
            platform: r.platform,
            protection: protection_code(&r.protection),
            public_key: r.public_key,
            source: r.source,
        },
        nonce: r.nonce,
        created_at: r.created_at,
        expires_at: r.expires_at,
        // An enrollment that expired while the server was down is simply pending past its expiry.
        state: match r.state {
            EnrollmentState::Approved => EnrollState::Approved,
            EnrollmentState::Denied => EnrollState::Denied,
            _ => EnrollState::Pending,
        },
        device_id: r.credential_id,
        agent_result: r.agent_result,
    }
}

pub(super) fn token_rec(t: &TokenRec) -> rec::TokenRec {
    rec::TokenRec {
        id: t.token_id.clone(),
        hash: t.hash.clone(),
        role: if t.role == Role::Admin {
            rec::TokenRole::Admin
        } else {
            rec::TokenRole::Agent
        },
        agent_id: t.agent.clone(),
        credential_id: t.credential_id.clone(),
        label: t.label.clone(),
        created_at: t.issued_at,
        expires_at: t.expires_at,
        revoked_at: t.revoked.then_some(t.issued_at),
    }
}

pub(super) fn token_of(r: rec::TokenRec) -> TokenRec {
    TokenRec {
        token_id: r.id,
        hash: r.hash,
        credential_id: r.credential_id,
        agent: r.agent_id,
        role: if r.role == rec::TokenRole::Admin {
            Role::Admin
        } else {
            Role::Agent
        },
        issued_at: r.created_at,
        expires_at: r.expires_at,
        revoked: r.revoked_at.is_some(),
        label: r.label,
    }
}

impl State {
    pub(super) fn from_snapshot(s: rec::CredentialSnapshot) -> State {
        let mut st = State::default();
        for d in s.devices {
            let d = device_of(d);
            st.devices.insert(d.id.clone(), d);
        }
        for k in s.admin_keys {
            let k = admin_of(k);
            st.admin_keys.insert(k.id.clone(), k);
        }
        for e in s.enrollments {
            let e = enrollment_of(e);
            st.enrollments.insert(e.id.clone(), e);
        }
        for t in s.tokens {
            let t = token_of(t);
            st.tokens.insert(t.hash.clone(), t);
        }
        st
    }

    /// The credential's audit kind: `owner` or `service` for an admin key.
    pub(super) fn kind_of(&self, credential: &str) -> Option<&'static str> {
        self.admin_keys.get(credential).map(AdminKey::kind_word)
    }
}

impl State {
    pub(super) fn into_snapshot(self) -> rec::CredentialSnapshot {
        rec::CredentialSnapshot {
            devices: self.devices.values().map(device_rec).collect(),
            admin_keys: self.admin_keys.values().map(admin_rec).collect(),
            enrollments: self.enrollments.values().map(enrollment_rec).collect(),
            tokens: self.tokens.values().map(token_rec).collect(),
        }
    }
}
