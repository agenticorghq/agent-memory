//! P1a-A1: the credential records of the registry (access §9, storage §5, §7.5) and the changes
//! applied to them. Secrets are never stored: keys as public keys, tokens and codes as blake3
//! hashes. The records are plain data; the server's `Auth` service decides who may do what, the
//! backends only persist (every `RegistryChange::Batch` is one transaction).

use crate::model::memory::Millis;

/// The blake3 hash (hex) of an access token.
pub type TokenHash = String;
/// The blake3 hash (hex) of a normalized enrollment user code.
pub type CodeHash = String;

/// A device credential: one enrolled key of one agent on one machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRec {
    /// `dev_<ulid>`.
    pub id: String,
    pub agent_id: String,
    /// P-256 SubjectPublicKeyInfo or the raw point, as the server stores it.
    pub public_key: Vec<u8>,
    /// `secure_enclave | tpm | keychain | secret_service | file`.
    pub protection: String,
    pub name: String,
    pub platform: String,
    /// The approving admin credential id (automatic approvals: the owner key's id).
    pub enrolled_by: String,
    pub enrolled_at: Millis,
    pub last_used_at: Option<Millis>,
    pub revoked_at: Option<Millis>,
}

/// The kind of an admin key (round 18).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminKind {
    Owner,
    Service,
    /// A later option; stored so that a restored registry is never refused.
    Fido2,
}

impl AdminKind {
    pub fn word(self) -> &'static str {
        match self {
            AdminKind::Owner => "owner",
            AdminKind::Service => "service",
            AdminKind::Fido2 => "fido2",
        }
    }

    pub fn from_word(w: &str) -> Option<AdminKind> {
        Some(match w {
            "owner" => AdminKind::Owner,
            "service" => AdminKind::Service,
            "fido2" => AdminKind::Fido2,
            _ => return None,
        })
    }
}

/// An admin credential (`adm_<ulid>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminKeyRec {
    pub id: String,
    pub kind: AdminKind,
    pub name: String,
    pub public_key: Vec<u8>,
    pub created_at: Millis,
    pub revoked_at: Option<Millis>,
}

/// A credential found by id: a device or an admin key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Credential {
    Device(DeviceRec),
    Admin(AdminKeyRec),
}

impl Credential {
    pub fn id(&self) -> &str {
        match self {
            Credential::Device(d) => &d.id,
            Credential::Admin(a) => &a.id,
        }
    }

    pub fn revoked(&self) -> bool {
        match self {
            Credential::Device(d) => d.revoked_at.is_some(),
            Credential::Admin(a) => a.revoked_at.is_some(),
        }
    }
}

/// The role a token carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenRole {
    Agent,
    Admin,
}

impl TokenRole {
    pub fn word(self) -> &'static str {
        match self {
            TokenRole::Agent => "agent",
            TokenRole::Admin => "admin",
        }
    }
}

/// An access token's record (the token itself is never stored).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenRec {
    /// `tok_<ulid>`.
    pub id: String,
    pub hash: TokenHash,
    pub role: TokenRole,
    /// Agent tokens: the bound agent.
    pub agent_id: Option<String>,
    /// The device, the admin credential, or (for host tokens) the token's own id.
    pub credential_id: String,
    pub label: String,
    pub created_at: Millis,
    pub expires_at: Millis,
    pub revoked_at: Option<Millis>,
}

/// A token with its credential's state (`Registry::token`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessToken {
    pub rec: TokenRec,
    /// The credential the token was obtained with is revoked (never true for a host token).
    pub credential_revoked: bool,
}

/// The state of an enrollment request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnrollmentState {
    Pending,
    Approved,
    Denied,
    Expired,
}

impl EnrollmentState {
    pub fn word(self) -> &'static str {
        match self {
            EnrollmentState::Pending => "pending",
            EnrollmentState::Approved => "approved",
            EnrollmentState::Denied => "denied",
            EnrollmentState::Expired => "expired",
        }
    }

    pub fn from_word(w: &str) -> EnrollmentState {
        match w {
            "approved" => EnrollmentState::Approved,
            "denied" => EnrollmentState::Denied,
            "expired" => EnrollmentState::Expired,
            _ => EnrollmentState::Pending,
        }
    }
}

/// A device-code enrollment request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnrollmentRec {
    pub id: String,
    pub code_hash: CodeHash,
    /// The agent asked for, or `None` with `create`.
    pub agent_id: Option<String>,
    /// `(handle, display_name)` of an agent to create.
    pub create: Option<(String, String)>,
    /// A request for an additional admin key.
    pub admin_key: bool,
    pub public_key: Vec<u8>,
    pub protection: String,
    pub name: String,
    pub platform: String,
    /// Peer address or `unix`.
    pub source: String,
    pub nonce: Vec<u8>,
    pub state: EnrollmentState,
    pub created_at: Millis,
    pub expires_at: Millis,
    /// Once approved: the device or admin credential id, and the agent.
    pub credential_id: Option<String>,
    pub agent_result: Option<String>,
}

/// One `auth_log` row (access §6.7). Never a token, key or signature.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuthLogRow {
    /// Assigned by the registry; ignored on input.
    pub seq: i64,
    pub at: Millis,
    pub event: String,
    pub credential_id: Option<String>,
    pub agent_id: Option<String>,
    /// Admin events: the credential's kind (`owner`, `service`); the v1 column `presence`.
    pub kind: Option<String>,
    pub source: Option<String>,
    /// A JSON object.
    pub detail: String,
}

/// Every credential record, for a server's start (and for importing a snapshot).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CredentialSnapshot {
    pub devices: Vec<DeviceRec>,
    pub admin_keys: Vec<AdminKeyRec>,
    pub enrollments: Vec<EnrollmentRec>,
    pub tokens: Vec<TokenRec>,
}

impl CredentialSnapshot {
    pub fn is_empty(&self) -> bool {
        self.devices.is_empty() && self.admin_keys.is_empty() && self.enrollments.is_empty() && self.tokens.is_empty()
    }
}

/// A change to the credential tables or the audit log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialChange {
    PutDevice(DeviceRec),
    TouchDevice {
        id: String,
        at: Millis,
    },
    /// Revokes the device and every token obtained with it.
    RevokeDevice {
        id: String,
        at: Millis,
    },
    PutAdminKey(AdminKeyRec),
    /// Revokes the key and every token obtained with it.
    RevokeAdminKey {
        id: String,
        at: Millis,
    },
    PutEnrollment(EnrollmentRec),
    SetEnrollment {
        id: String,
        state: EnrollmentState,
        credential_id: Option<String>,
        agent_result: Option<String>,
    },
    DeleteEnrollmentsBefore {
        at: Millis,
    },
    PutToken(TokenRec),
    RevokeToken {
        id: String,
        at: Millis,
    },
    /// Revokes every device and token of an agent (`agent delete`, access §6.7).
    RevokeAgent {
        agent: String,
        at: Millis,
    },
    /// Drops tokens that expired before `at`.
    PruneTokens {
        before: Millis,
    },
    Log(AuthLogRow),
    /// Inserts what is absent, changes nothing that exists (the one-time snapshot import).
    Import(Box<CredentialSnapshot>),
}
