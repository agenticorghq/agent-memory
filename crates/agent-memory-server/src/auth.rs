//! Credentials (access §6, §9): devices, admin keys, enrollments, access tokens and the audit log.
//!
//! * Access tokens are `amt_` + base64url of 32 random bytes, stored only as a blake3 hash, bound
//!   to (credential, agent, role). A token is valid while the server's `Clock` reads before its
//!   `expires_at`; revocation is checked on every use; revoking a device revokes its tokens.
//! * Key proofs are ECDSA P-256 signatures, fixed 64-byte `r ‖ s`, over the canonical bytes of
//!   `agent_memory_proto::proof` with the connection's binding (the TLS exporter, or the Unix
//!   socket's challenge), within ±120 s of the server's clock.
//! * Enrollment (device code, RFC 8628 style): a user code of 8 characters, a nonce the device
//!   signs when it polls, ten minutes of life. Approval is the caller's decision (the automatic
//!   single-user path, or an admin).
//!
//! State is held in memory and written as one JSON snapshot (`server/auth.json`, `0600`, atomic)
//! after every change that must survive a restart. P1a moves it into `registry.db`.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use agent_memory_core::ports::Clock;
use agent_memory_core::Caller;
use agent_memory_proto::proof;
use agent_memory_proto::v1::{KeyProof, Role};
use serde_json::{json, Value};

use crate::util;

/// Agent token lifetime (access §6.4).
pub const AGENT_TOKEN_TTL_MS: i64 = 60 * 60 * 1000;
/// Admin token lifetime.
pub const ADMIN_TOKEN_TTL_MS: i64 = 5 * 60 * 1000;
/// `token issue` ceiling (interfaces §8.16).
pub const MAX_TOKEN_TTL_S: u32 = 86_400;
/// A device code lives ten minutes.
pub const ENROLL_TTL_MS: i64 = 600_000;
/// The poll interval the server asks for.
pub const ENROLL_INTERVAL_S: u32 = 2;
/// Pending enrollments per source address and per server (access §6.3).
const MAX_PENDING_PER_SOURCE: usize = 10;
const MAX_PENDING: usize = 100;

/// Why a credential was refused. Every variant answers `unauthenticated`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    UnknownToken,
    Expired,
    Revoked,
    BadProof(&'static str),
    UnknownCredential,
    Limit(&'static str),
    NotFound,
}

impl AuthError {
    pub fn message(&self) -> String {
        match self {
            AuthError::UnknownToken => "the access token is not valid".into(),
            AuthError::Expired => "the access token has expired".into(),
            AuthError::Revoked => "the credential has been revoked".into(),
            AuthError::BadProof(why) => format!("the key proof was refused: {why}"),
            AuthError::UnknownCredential => "no such credential".into(),
            AuthError::Limit(why) => (*why).into(),
            AuthError::NotFound => "no such enrollment".into(),
        }
    }
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnrollState {
    Pending,
    Approved,
    Denied,
}

impl EnrollState {
    fn word(self) -> &'static str {
        match self {
            EnrollState::Pending => "pending",
            EnrollState::Approved => "approved",
            EnrollState::Denied => "denied",
        }
    }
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

#[derive(Default)]
struct State {
    devices: BTreeMap<String, Device>,
    admin_keys: BTreeMap<String, AdminKey>,
    enrollments: BTreeMap<String, Enrollment>,
    /// By token hash.
    tokens: HashMap<String, TokenRec>,
}

/// The credential service.
pub struct Auth {
    clock: Arc<dyn Clock>,
    server_id: String,
    snapshot: Option<PathBuf>,
    log: Option<PathBuf>,
    state: Mutex<State>,
}

fn token_hash(token: &str) -> String {
    blake3::hash(token.as_bytes()).to_hex().to_string()
}

fn code_hash(code: &str) -> String {
    blake3::hash(util::normalize_code(code).as_bytes()).to_hex().to_string()
}

impl Auth {
    /// In-memory only (tests, the bench).
    pub fn ephemeral(clock: Arc<dyn Clock>, server_id: impl Into<String>) -> Auth {
        Auth {
            clock,
            server_id: server_id.into(),
            snapshot: None,
            log: None,
            state: Mutex::new(State::default()),
        }
    }

    /// Persistent: the snapshot and the audit log under `dir` (which must be private).
    pub fn open(dir: &std::path::Path, clock: Arc<dyn Clock>, server_id: impl Into<String>) -> Result<Auth, String> {
        let snapshot = dir.join("auth.json");
        let mut state = State::default();
        if snapshot.exists() {
            let bytes = agent_memory_platform::fs::read_private(&snapshot, 64 << 20).map_err(|e| format!("auth.json: {e}"))?;
            state = parse_state(&String::from_utf8_lossy(&bytes))?;
        }
        Ok(Auth {
            clock,
            server_id: server_id.into(),
            snapshot: Some(snapshot),
            log: Some(dir.join("auth.log")),
            state: Mutex::new(state),
        })
    }

    pub fn server_id(&self) -> &str {
        &self.server_id
    }

    pub fn now(&self) -> i64 {
        self.clock.now_ms()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn persist(&self, s: &State) {
        let Some(path) = &self.snapshot else { return };
        let text = state_to_json(s);
        if let Err(e) = agent_memory_platform::fs::write_private_atomic(path, text.as_bytes(), true) {
            eprintln!("agent-memoryd: cannot write auth.json: {e}");
        }
    }

    /// One audit line: what happened, which credential, a short detail. Never a token, key or
    /// signature (access §6.7).
    pub fn audit(&self, event: &str, credential: &str, detail: &str) {
        let Some(path) = &self.log else { return };
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let line = json!({"at": agent_memory_proto::time::format_ms(self.now()), "event": event, "credential": credential, "detail": detail});
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path) {
            let _ = writeln!(f, "{line}");
        }
    }

    // ---- tokens -------------------------------------------------------------------------------

    fn mint(&self, s: &mut State, token_id: String, credential: &str, agent: Option<String>, role: Role, ttl_ms: i64, label: &str) -> Issued {
        let now = self.now();
        let token = format!("amt_{}", util::base64url(&util::random::<32>()));
        let rec = TokenRec {
            token_id: token_id.clone(),
            hash: token_hash(&token),
            credential_id: credential.to_string(),
            agent: agent.clone(),
            role,
            issued_at: now,
            expires_at: now + ttl_ms,
            revoked: false,
            label: label.to_string(),
        };
        let expires_at_ms = rec.expires_at;
        s.tokens.insert(rec.hash.clone(), rec);
        // Expired tokens older than a day are dropped, so the table does not grow without bound.
        s.tokens.retain(|_, t| t.expires_at + 86_400_000 > now);
        Issued {
            token,
            token_id,
            expires_at_ms,
            role,
            agent,
            credential_id: credential.to_string(),
        }
    }

    /// The token for a verified proof: agents 60 minutes, admins 5.
    pub fn issue_for(&self, who: &Identified) -> Issued {
        let ttl = if who.role == Role::Admin { ADMIN_TOKEN_TTL_MS } else { AGENT_TOKEN_TTL_MS };
        let mut s = self.lock();
        let token_id = util::new_id("tok", self.now());
        let issued = self.mint(&mut s, token_id, &who.credential_id, who.agent.clone(), who.role, ttl, "");
        self.persist(&s);
        drop(s);
        self.audit("token_issued", &who.credential_id, &issued.token_id);
        issued
    }

    /// `token issue`: a host's short-lived token for one agent; its credential is the token itself.
    pub fn issue_to_agent(&self, agent: &str, ttl_s: u32, label: &str, by: &str) -> Issued {
        let mut s = self.lock();
        let token_id = util::new_id("tok", self.now());
        let issued = self.mint(&mut s, token_id.clone(), &token_id, Some(agent.to_string()), Role::Agent, i64::from(ttl_s) * 1000, label);
        self.persist(&s);
        drop(s);
        self.audit("token_issued", by, &issued.token_id);
        issued
    }

    /// Checks a token on a use: known, not revoked, before its expiry, its credential still active.
    pub fn check_token(&self, token: &str) -> Result<Principal, AuthError> {
        let now = self.now();
        let s = self.lock();
        let rec = s.tokens.get(&token_hash(token)).ok_or(AuthError::UnknownToken)?;
        if rec.revoked {
            return Err(AuthError::Revoked);
        }
        if now >= rec.expires_at {
            return Err(AuthError::Expired);
        }
        let mut protection = 0;
        if let Some(dev) = s.devices.get(&rec.credential_id) {
            if dev.revoked {
                return Err(AuthError::Revoked);
            }
            protection = dev.protection;
        }
        if let Some(key) = s.admin_keys.get(&rec.credential_id) {
            if key.revoked {
                return Err(AuthError::Revoked);
            }
        }
        Ok(Principal {
            role: rec.role,
            agent: rec.agent.clone(),
            credential_id: rec.credential_id.clone(),
            token_id: rec.token_id.clone(),
            expires_at_ms: rec.expires_at,
            protection,
        })
    }

    pub fn revoke_token(&self, token_id: &str) -> Option<TokenRec> {
        let mut s = self.lock();
        let rec = s.tokens.values_mut().find(|t| t.token_id == token_id)?;
        rec.revoked = true;
        let out = rec.clone();
        self.persist(&s);
        drop(s);
        self.audit("token_revoked", &out.credential_id, token_id);
        Some(out)
    }

    pub fn tokens(&self, agent: Option<&str>) -> Vec<TokenRec> {
        let s = self.lock();
        let mut v: Vec<_> = s
            .tokens
            .values()
            .filter(|t| agent.is_none_or(|a| t.agent.as_deref() == Some(a)))
            .cloned()
            .collect();
        v.sort_by(|a, b| a.issued_at.cmp(&b.issued_at).then(a.token_id.cmp(&b.token_id)));
        v
    }

    // ---- key proofs ---------------------------------------------------------------------------

    /// Verifies a device or admin key proof against the connection's `binding`.
    pub fn verify_proof(&self, p: &KeyProof, binding: &[u8]) -> Result<Identified, AuthError> {
        let bad = AuthError::BadProof;
        if p.signature.len() != proof::SIGNATURE_LEN {
            return Err(bad("the signature is not 64 bytes"));
        }
        if binding.len() != proof::BINDING_LEN {
            return Err(bad("no channel binding"));
        }
        let at = p.at.as_ref().ok_or(bad("no time"))?;
        let at_ms = at.seconds.saturating_mul(1000).saturating_add(i64::from(at.nanos / 1_000_000));
        let now = self.now();
        if at_ms < 0 || (now - at_ms).abs() > proof::WINDOW_MS {
            return Err(bad("the time is outside the window"));
        }
        let agent_field = p.agent_id.clone().unwrap_or_default();
        let s = self.lock();
        let (public, role, agent, protection, revoked) = if p.credential_id.starts_with("dev_") {
            let d = s.devices.get(&p.credential_id).ok_or(AuthError::UnknownCredential)?;
            if agent_field != d.agent_id {
                return Err(bad("the agent is not the device's"));
            }
            (d.public_key.clone(), Role::Agent, Some(d.agent_id.clone()), d.protection, d.revoked)
        } else if p.credential_id.starts_with("adm_") {
            let k = s.admin_keys.get(&p.credential_id).ok_or(AuthError::UnknownCredential)?;
            if !agent_field.is_empty() {
                return Err(bad("an admin key has no agent"));
            }
            (k.public_key.clone(), Role::Admin, None, 0, k.revoked)
        } else {
            return Err(AuthError::UnknownCredential);
        };
        if revoked {
            return Err(AuthError::Revoked);
        }
        let message = proof::auth_bytes(&self.server_id, binding, &agent_field, &p.credential_id, at_ms as u64);
        ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, &public)
            .verify(&message, &p.signature)
            .map_err(|_| bad("the signature does not verify"))?;
        drop(s);
        let mut s = self.lock();
        if let Some(d) = s.devices.get_mut(&p.credential_id) {
            d.last_used_at = Some(now);
        }
        Ok(Identified {
            credential_id: p.credential_id.clone(),
            agent,
            role,
            protection,
        })
    }

    // ---- enrollment ---------------------------------------------------------------------------

    pub fn start_enrollment(&self, spec: NewEnrollment) -> Result<Started, AuthError> {
        let now = self.now();
        let mut s = self.lock();
        let pending: Vec<&Enrollment> = s
            .enrollments
            .values()
            .filter(|e| e.state == EnrollState::Pending && e.expires_at > now)
            .collect();
        if pending.len() >= MAX_PENDING {
            return Err(AuthError::Limit("too many pending enrollments on this server"));
        }
        if pending.iter().filter(|e| e.spec.source == spec.source).count() >= MAX_PENDING_PER_SOURCE {
            return Err(AuthError::Limit("too many pending enrollments from this address"));
        }
        let id = util::new_id("enr", now);
        let user_code = util::user_code();
        let nonce = util::random::<32>().to_vec();
        let rec = Enrollment {
            id: id.clone(),
            code_hash: code_hash(&user_code),
            spec,
            nonce: nonce.clone(),
            created_at: now,
            expires_at: now + ENROLL_TTL_MS,
            state: EnrollState::Pending,
            device_id: None,
            agent_result: None,
        };
        s.enrollments.insert(id.clone(), rec);
        s.enrollments.retain(|_, e| e.expires_at + 3_600_000 > now);
        self.persist(&s);
        drop(s);
        self.audit("enrollment_requested", "", &id);
        Ok(Started {
            id,
            user_code,
            nonce,
            expires_at: now + ENROLL_TTL_MS,
        })
    }

    /// The enrollment, if it exists (expiry is the caller's to read from `expires_at`).
    pub fn enrollment(&self, id: &str) -> Option<Enrollment> {
        self.lock().enrollments.get(id).cloned()
    }

    pub fn enrollment_by_code(&self, code: &str) -> Option<Enrollment> {
        let h = code_hash(code);
        self.lock().enrollments.values().find(|e| e.code_hash == h).cloned()
    }

    pub fn pending_enrollments(&self) -> Vec<Enrollment> {
        let now = self.now();
        self.lock()
            .enrollments
            .values()
            .filter(|e| e.state == EnrollState::Pending && e.expires_at > now)
            .cloned()
            .collect()
    }

    /// Approves a pending enrollment: registers the device for `agent_id` (or the admin key).
    pub fn approve_enrollment(&self, id: &str, agent_id: &str, by: &str, method: &str) -> Result<Enrollment, AuthError> {
        let now = self.now();
        let mut s = self.lock();
        let e = s.enrollments.get(id).cloned().ok_or(AuthError::NotFound)?;
        if e.state != EnrollState::Pending {
            return Err(AuthError::Limit("the enrollment is not pending"));
        }
        if e.expires_at <= now {
            return Err(AuthError::Limit("the enrollment has expired"));
        }
        let device_id = if e.spec.admin_key {
            let key = AdminKey {
                id: util::new_id("adm", now),
                kind: agent_memory_proto::v1::AdminKeyKind::Fido2 as i32,
                name: e.spec.device_name.clone(),
                public_key: e.spec.public_key.clone(),
                created_at: now,
                revoked: false,
            };
            let id = key.id.clone();
            s.admin_keys.insert(id.clone(), key);
            id
        } else {
            let dev = Device {
                id: util::new_id("dev", now),
                agent_id: agent_id.to_string(),
                name: e.spec.device_name.clone(),
                platform: e.spec.platform.clone(),
                protection: e.spec.protection,
                public_key: e.spec.public_key.clone(),
                enrolled_at: now,
                last_used_at: None,
                revoked: false,
                enrolled_by: format!("{by} ({method})"),
            };
            let id = dev.id.clone();
            s.devices.insert(id.clone(), dev);
            id
        };
        let rec = s.enrollments.get_mut(id).ok_or(AuthError::NotFound)?;
        rec.state = EnrollState::Approved;
        rec.device_id = Some(device_id.clone());
        rec.agent_result = Some(agent_id.to_string());
        let out = rec.clone();
        self.persist(&s);
        drop(s);
        self.audit(
            if method == "auto" { "enrollment_approved_auto" } else { "enrollment_approved" },
            by,
            &format!("{id} -> {device_id}"),
        );
        Ok(out)
    }

    pub fn deny_enrollment(&self, id: &str, by: &str) -> Result<(), AuthError> {
        let mut s = self.lock();
        let e = s.enrollments.get_mut(id).ok_or(AuthError::NotFound)?;
        if e.state != EnrollState::Pending {
            return Err(AuthError::Limit("the enrollment is not pending"));
        }
        e.state = EnrollState::Denied;
        self.persist(&s);
        drop(s);
        self.audit("enrollment_denied", by, id);
        Ok(())
    }

    // ---- devices and admin keys ---------------------------------------------------------------

    pub fn device(&self, id: &str) -> Option<Device> {
        self.lock().devices.get(id).cloned()
    }

    pub fn devices(&self, agent: Option<&str>) -> Vec<Device> {
        self.lock()
            .devices
            .values()
            .filter(|d| agent.is_none_or(|a| d.agent_id == a))
            .cloned()
            .collect()
    }

    /// Revokes a device and every token it obtained; returns the device and the token count.
    pub fn revoke_device(&self, id: &str, by: &str) -> Option<(Device, usize)> {
        let mut s = self.lock();
        let d = s.devices.get_mut(id)?;
        d.revoked = true;
        let dev = d.clone();
        let mut n = 0;
        for t in s.tokens.values_mut().filter(|t| t.credential_id == id && !t.revoked) {
            t.revoked = true;
            n += 1;
        }
        self.persist(&s);
        drop(s);
        self.audit("device_revoked", by, id);
        Some((dev, n))
    }

    /// Revokes every device and token of an agent (`agent delete`, access §6.7); the count.
    pub fn revoke_agent(&self, agent: &str, by: &str) -> usize {
        let mut s = self.lock();
        let mut n = 0;
        let ids: Vec<String> = s.devices.values().filter(|d| d.agent_id == agent && !d.revoked).map(|d| d.id.clone()).collect();
        for id in ids {
            if let Some(d) = s.devices.get_mut(&id) {
                d.revoked = true;
                n += 1;
            }
        }
        for t in s.tokens.values_mut().filter(|t| t.agent.as_deref() == Some(agent) && !t.revoked) {
            t.revoked = true;
            n += 1;
        }
        self.persist(&s);
        drop(s);
        self.audit("agent_credentials_revoked", by, agent);
        n
    }

    pub fn add_admin_key(&self, kind: i32, name: &str, public_key: Vec<u8>) -> AdminKey {
        let now = self.now();
        let key = AdminKey {
            id: util::new_id("adm", now),
            kind,
            name: name.to_string(),
            public_key,
            created_at: now,
            revoked: false,
        };
        let mut s = self.lock();
        s.admin_keys.insert(key.id.clone(), key.clone());
        self.persist(&s);
        drop(s);
        self.audit("admin_key_added", &key.id, name);
        key
    }

    /// Registers a pre-made admin key id (the one `init` wrote its key file under).
    pub fn add_admin_key_with_id(&self, id: &str, kind: i32, name: &str, public_key: Vec<u8>) {
        let key = AdminKey {
            id: id.to_string(),
            kind,
            name: name.to_string(),
            public_key,
            created_at: self.now(),
            revoked: false,
        };
        let mut s = self.lock();
        s.admin_keys.insert(key.id.clone(), key);
        self.persist(&s);
    }

    pub fn admin_keys(&self) -> Vec<AdminKey> {
        self.lock().admin_keys.values().cloned().collect()
    }

    pub fn revoke_admin_key(&self, id: &str) -> Option<AdminKey> {
        let mut s = self.lock();
        let k = s.admin_keys.get_mut(id)?;
        k.revoked = true;
        let out = k.clone();
        for t in s.tokens.values_mut().filter(|t| t.credential_id == id) {
            t.revoked = true;
        }
        self.persist(&s);
        Some(out)
    }
}

// ---- the JSON snapshot --------------------------------------------------------------------------

fn hex(b: &[u8]) -> String {
    proof::hex(b)
}

fn unhex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks(2)
        .filter_map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
        .collect()
}

fn state_to_json(s: &State) -> String {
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

fn parse_state(text: &str) -> Result<State, String> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use agent_memory_core::ports::VirtualClock;
    use agent_memory_proto::time::ms_timestamp;
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};

    const SERVER: &str = "srv_test";

    struct Dev {
        pair: EcdsaKeyPair,
        rng: ring::rand::SystemRandom,
    }

    impl Dev {
        fn new() -> Dev {
            let rng = ring::rand::SystemRandom::new();
            let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
            Dev {
                pair: EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap(),
                rng,
            }
        }
        fn point(&self) -> Vec<u8> {
            self.pair.public_key().as_ref().to_vec()
        }
        fn proof(&self, cred: &str, agent: &str, binding: &[u8], at_ms: i64) -> KeyProof {
            let bytes = proof::auth_bytes(SERVER, binding, agent, cred, at_ms as u64);
            KeyProof {
                credential_id: cred.into(),
                agent_id: (!agent.is_empty()).then(|| agent.to_string()),
                at: Some(ms_timestamp(at_ms)),
                signature: self.pair.sign(&self.rng, &bytes).unwrap().as_ref().to_vec(),
                authenticator_data: None,
            }
        }
    }

    fn enrolled() -> (Auth, Arc<VirtualClock>, Dev, String) {
        let clock = Arc::new(VirtualClock::new(1_772_355_600_000));
        let auth = Auth::ephemeral(clock.clone(), SERVER);
        let dev = Dev::new();
        let started = auth
            .start_enrollment(NewEnrollment {
                agent_id: Some("agt_a".into()),
                create: None,
                admin_key: false,
                device_name: "laptop".into(),
                platform: "linux".into(),
                protection: 5,
                public_key: dev.point(),
                source: "unix".into(),
            })
            .unwrap();
        let e = auth.approve_enrollment(&started.id, "agt_a", "adm_x", "auto").unwrap();
        (auth, clock, dev, e.device_id.unwrap())
    }

    #[test]
    fn tokens_expire_on_the_clock_and_revoke_on_the_next_use() {
        let (auth, clock, dev, device) = enrolled();
        let binding = [3u8; 32];
        let who = auth.verify_proof(&dev.proof(&device, "agt_a", &binding, clock.now_ms()), &binding).unwrap();
        assert_eq!((who.role, who.agent.as_deref()), (Role::Agent, Some("agt_a")));
        let issued = auth.issue_for(&who);
        assert!(issued.token.starts_with("amt_") && issued.token.len() == 47);
        let p = auth.check_token(&issued.token).unwrap();
        assert_eq!(p.credential_id, device, "the idempotency caller is the device, not the token");
        clock.advance(AGENT_TOKEN_TTL_MS - 1).unwrap();
        auth.check_token(&issued.token).unwrap();
        clock.advance(1).unwrap();
        assert_eq!(auth.check_token(&issued.token).unwrap_err(), AuthError::Expired, "valid while now < expires_at");
        assert_eq!(auth.check_token("amt_nope").unwrap_err(), AuthError::UnknownToken);
        // A revoked device revokes its tokens.
        let again = auth.issue_for(&who);
        auth.check_token(&again.token).unwrap();
        let (_, n) = auth.revoke_device(&device, "adm").unwrap();
        assert_eq!(n, 2);
        assert_eq!(auth.check_token(&again.token).unwrap_err(), AuthError::Revoked);
    }

    #[test]
    fn proofs_are_bound_timed_and_exact() {
        let (auth, clock, dev, device) = enrolled();
        let b = [9u8; 32];
        let now = clock.now_ms();
        auth.verify_proof(&dev.proof(&device, "agt_a", &b, now), &b).unwrap();
        // Another connection (another binding) refuses the same proof.
        assert!(matches!(auth.verify_proof(&dev.proof(&device, "agt_a", &b, now), &[8u8; 32]), Err(AuthError::BadProof(_))));
        // Time: ±120 s.
        auth.verify_proof(&dev.proof(&device, "agt_a", &b, now - 120_000), &b).unwrap();
        assert!(auth.verify_proof(&dev.proof(&device, "agt_a", &b, now - 120_001), &b).is_err());
        assert!(auth.verify_proof(&dev.proof(&device, "agt_a", &b, now + 120_001), &b).is_err());
        // Another agent, another key, a DER-length signature, a short signature.
        assert!(auth.verify_proof(&dev.proof(&device, "agt_b", &b, now), &b).is_err());
        assert!(auth.verify_proof(&Dev::new().proof(&device, "agt_a", &b, now), &b).is_err());
        let mut p = dev.proof(&device, "agt_a", &b, now);
        p.signature.push(0);
        assert!(auth.verify_proof(&p, &b).is_err());
        p.signature.truncate(63);
        assert!(auth.verify_proof(&p, &b).is_err());
        // An enrollment signature is never an auth proof (a different label).
        let enroll_sig = dev.pair.sign(&dev.rng, &proof::enroll_bytes(&device, &b)).unwrap().as_ref().to_vec();
        let mut p = dev.proof(&device, "agt_a", &b, now);
        p.signature = enroll_sig;
        assert!(auth.verify_proof(&p, &b).is_err());
        // A revoked device cannot renew.
        auth.revoke_device(&device, "adm").unwrap();
        assert_eq!(auth.verify_proof(&dev.proof(&device, "agt_a", &b, now), &b).unwrap_err(), AuthError::Revoked);
        assert_eq!(
            auth.verify_proof(&dev.proof("dev_unknown", "agt_a", &b, now), &b).unwrap_err(),
            AuthError::UnknownCredential
        );
    }

    #[test]
    fn enrollment_codes_expire_and_pending_limits_hold() {
        let clock = Arc::new(VirtualClock::new(1_772_355_600_000));
        let auth = Auth::ephemeral(clock.clone(), SERVER);
        let spec = |source: &str| NewEnrollment {
            agent_id: None,
            create: Some(("h".into(), "H".into())),
            admin_key: false,
            device_name: "d".into(),
            platform: "linux".into(),
            protection: 5,
            public_key: Dev::new().point(),
            source: source.into(),
        };
        let started = auth.start_enrollment(spec("a")).unwrap();
        assert_eq!(auth.enrollment_by_code(&started.user_code).unwrap().id, started.id);
        assert_eq!(auth.enrollment_by_code(&started.user_code.to_lowercase().replace('-', "")).unwrap().id, started.id);
        clock.advance(ENROLL_TTL_MS).unwrap();
        assert!(auth.approve_enrollment(&started.id, "agt", "adm", "admin").is_err(), "expired");
        for _ in 0..10 {
            auth.start_enrollment(spec("b")).unwrap();
        }
        assert!(auth.start_enrollment(spec("b")).is_err(), "ten pending per source address");
        auth.start_enrollment(spec("c")).unwrap();
        let e = auth.pending_enrollments().remove(0);
        auth.deny_enrollment(&e.id, "adm").unwrap();
        assert!(auth.approve_enrollment(&e.id, "agt", "adm", "admin").is_err(), "denied");
    }

    #[test]
    fn the_snapshot_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("am-auth-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        agent_memory_platform::fs::ensure_private_dir(&dir).unwrap();
        let clock = Arc::new(VirtualClock::new(1_772_355_600_000));
        let auth = Auth::open(&dir, clock.clone(), SERVER).unwrap();
        let issued = auth.issue_to_agent("agt_a", 300, "sandbox", "adm_x");
        let revoked = auth.issue_to_agent("agt_a", 300, "old", "adm_x");
        auth.revoke_token(&revoked.token_id).unwrap();
        drop(auth);
        let auth = Auth::open(&dir, clock, SERVER).unwrap();
        assert_eq!(auth.check_token(&issued.token).unwrap().agent.as_deref(), Some("agt_a"));
        assert_eq!(auth.check_token(&revoked.token).unwrap_err(), AuthError::Revoked);
        let log = std::fs::read_to_string(dir.join("auth.log")).unwrap();
        assert!(!log.contains("amt_"), "tokens are never logged");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
