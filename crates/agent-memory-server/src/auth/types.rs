//! The records the credential service hands out (P1a A1).

use super::*;

#[derive(Debug, Clone)]
pub struct Device {
    pub id: String,
    pub agent_id: String,
    pub name: String,
    pub platform: String,
    pub protection: i32,
    pub public_key: Vec<u8>,
    pub enrolled_at: i64,
    pub last_used_at: Option<i64>,
    pub revoked: bool,
    pub enrolled_by: String,
}

#[derive(Debug, Clone)]
pub struct AdminKey {
    pub id: String,
    pub kind: i32,
    pub name: String,
    pub public_key: Vec<u8>,
    pub created_at: i64,
    pub revoked: bool,
}

impl AdminKey {
    /// `owner` or `service` (the audit's kind).
    pub fn kind_word(&self) -> &'static str {
        admin_kind(self.kind).word()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnrollState {
    Pending,
    Approved,
    Denied,
}

/// What a device asked for.
#[derive(Debug, Clone)]
pub struct NewEnrollment {
    pub agent_id: Option<String>,
    pub create: Option<(String, String)>,
    pub admin_key: bool,
    pub device_name: String,
    pub platform: String,
    pub protection: i32,
    pub public_key: Vec<u8>,
    pub source: String,
}

#[derive(Debug, Clone)]
pub struct Enrollment {
    pub id: String,
    pub code_hash: String,
    pub spec: NewEnrollment,
    pub nonce: Vec<u8>,
    pub created_at: i64,
    pub expires_at: i64,
    pub state: EnrollState,
    pub device_id: Option<String>,
    pub agent_result: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TokenRec {
    pub token_id: String,
    pub hash: String,
    pub credential_id: String,
    pub agent: Option<String>,
    pub role: Role,
    pub issued_at: i64,
    pub expires_at: i64,
    pub revoked: bool,
    pub label: String,
}

/// Who a valid token (or a valid proof) stands for.
#[derive(Debug, Clone, PartialEq)]
pub struct Principal {
    pub role: Role,
    pub agent: Option<String>,
    pub credential_id: String,
    pub token_id: String,
    pub expires_at_ms: i64,
    pub protection: i32,
}

impl Principal {
    /// The caller the dispatcher authorizes.
    pub fn caller(&self) -> Caller {
        match (self.role, &self.agent) {
            (Role::Admin, _) => Caller::admin(self.credential_id.clone()),
            (_, Some(a)) => Caller::agent(a.clone(), self.credential_id.clone()),
            _ => Caller::anonymous(),
        }
    }
}

/// A verified key proof.
#[derive(Debug, Clone, PartialEq)]
pub struct Identified {
    pub credential_id: String,
    pub agent: Option<String>,
    pub role: Role,
    pub protection: i32,
}

/// A freshly issued token (the plain text is shown once).
#[derive(Debug, Clone)]
pub struct Issued {
    pub token: String,
    pub token_id: String,
    pub expires_at_ms: i64,
    pub role: Role,
    pub agent: Option<String>,
    pub credential_id: String,
}

/// An enrollment just created.
#[derive(Debug, Clone)]
pub struct Started {
    pub id: String,
    pub user_code: String,
    pub nonce: Vec<u8>,
    pub expires_at: i64,
}

/// What an audit row is about besides its event: the acting credential, an agent, a detail.
#[derive(Debug, Clone, Default)]
pub struct AuditRow<'a> {
    pub credential: &'a str,
    pub agent: Option<&'a str>,
    pub source: Option<&'a str>,
    pub detail: &'a str,
}
