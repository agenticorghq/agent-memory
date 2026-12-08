//! Credentials (access §6, §9): devices, admin keys, enrollments, access tokens and the audit log.
//!
//! * Access tokens are `amt_` + base64url of 32 random bytes, stored only as a blake3 hash, bound
//!   to (credential, agent, role). A token is valid while the server's `Clock` reads before its
//!   `expires_at`; revocation is checked on every use; revoking a device revokes its tokens.
//! * Key proofs are ECDSA P-256 signatures, fixed 64-byte `r ‖ s`, over the canonical bytes of
//!   `agent_memory_proto::proof` with the connection's binding (the TLS exporter, or the Unix
//!   socket's challenge), within ±120 s of the server's clock.
//! * Enrollment (device code, RFC 8628 style): a user code of 8 characters, a nonce the device
//!   signs when it polls, ten minutes of life. Approval is an admin credential's decision, the
//!   owner key's own self-approval included (round 18: nothing is approved by the peer uid).
//! * Admin is whoever holds an admin key (owner or service); every admin action is written to
//!   `auth_log` with the credential id and kind.
//!
//! The records live in `registry.db` behind the `Registry` port (P1a A1): every change and its
//! `auth_log` rows are one registry transaction, committed before the in-memory copy changes; the
//! copy serves the per-call checks. A P0 `server/auth.json` snapshot is imported once at start.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use agent_memory_core::credentials as rec;
use agent_memory_core::credentials::{AdminKind, CredentialChange, EnrollmentState};
use agent_memory_core::ports::Clock;
use agent_memory_core::storage::{Backend, RegistryChange};
use agent_memory_core::Caller;
use agent_memory_proto::proof;
use agent_memory_proto::v1::{AdminKeyKind, KeyProof, Role};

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
/// Wrong approval codes before approvals lock, and for how long.
const MAX_WRONG_CODES: usize = 5;
const LOCKOUT_MS: i64 = 5 * 60 * 1000;
/// A device's `last_used_at` reaches the registry at most this often (the memory copy is exact).
const TOUCH_EVERY_MS: i64 = 10 * 60 * 1000;
/// Enrollment rows stay this long after they expire, then go.
const ENROLL_KEEP_MS: i64 = 3_600_000;
/// Tokens stay this long after they expire, then go.
const TOKEN_KEEP_MS: i64 = 86_400_000;

/// Why a credential was refused (every variant but `Store` answers `unauthenticated`), or why a
/// change could not be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    UnknownToken,
    Expired,
    Revoked,
    BadProof(&'static str),
    UnknownCredential,
    Limit(&'static str),
    NotFound,
    /// The registry refused or failed to write the change.
    Store(String),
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
            AuthError::Store(why) => format!("the credential registry failed: {why}"),
        }
    }
}

impl From<agent_memory_core::storage::StoreError> for AuthError {
    fn from(e: agent_memory_core::storage::StoreError) -> Self {
        AuthError::Store(e.message)
    }
}

#[derive(Default)]
struct State {
    devices: BTreeMap<String, Device>,
    admin_keys: BTreeMap<String, AdminKey>,
    enrollments: BTreeMap<String, Enrollment>,
    /// By token hash.
    tokens: HashMap<String, TokenRec>,
    /// When each device's `last_used_at` last reached the registry.
    touched: HashMap<String, i64>,
    /// The connection each pending enrollment was started on (memory only).
    started_on: HashMap<String, u64>,
    /// Wrong approval codes in the last five minutes, and the lockout they caused.
    wrong_codes: Vec<i64>,
    locked_until: i64,
}

/// The credential service.
pub struct Auth {
    clock: Arc<dyn Clock>,
    server_id: String,
    backend: Arc<dyn Backend>,
    state: Mutex<State>,
    /// Lifetimes in ms (`[auth]` of the configuration file): agent token, admin token, device code.
    ttls: [std::sync::atomic::AtomicI64; 3],
}

fn default_ttls() -> [std::sync::atomic::AtomicI64; 3] {
    [AGENT_TOKEN_TTL_MS, ADMIN_TOKEN_TTL_MS, ENROLL_TTL_MS].map(std::sync::atomic::AtomicI64::new)
}

fn token_hash(token: &str) -> String {
    blake3::hash(token.as_bytes()).to_hex().to_string()
}

fn code_hash(code: &str) -> String {
    blake3::hash(util::normalize_code(code).as_bytes()).to_hex().to_string()
}

impl Auth {
    /// Sets the lifetimes (`auth.agent_token_minutes`, `admin_token_minutes`, `enrollment_minutes`).
    pub fn set_ttls_minutes(&self, agent: Option<i64>, admin: Option<i64>, enrollment: Option<i64>) {
        use std::sync::atomic::Ordering::Relaxed;
        for (slot, m) in self.ttls.iter().zip([agent, admin, enrollment]) {
            if let Some(m) = m {
                slot.store(m * 60_000, Relaxed);
            }
        }
    }

    /// The device code's lifetime in ms.
    pub fn enroll_ttl_ms(&self) -> i64 {
        self.ttls[2].load(std::sync::atomic::Ordering::Relaxed)
    }

    /// In memory only (tests, the bench): a throwaway registry.
    pub fn ephemeral(clock: Arc<dyn Clock>, server_id: impl Into<String>) -> Auth {
        let backend: Arc<dyn Backend> = Arc::new(agent_memory_store_memory::MemoryBackend::new());
        Auth {
            clock,
            server_id: server_id.into(),
            backend,
            state: Mutex::new(State::default()),
            ttls: default_ttls(),
        }
    }

    /// Over a backend's registry. A P0 snapshot `auth.json` in `legacy_dir` is imported once (in
    /// one transaction; the file is renamed after).
    pub fn open(
        backend: Arc<dyn Backend>,
        legacy_dir: Option<&Path>,
        clock: Arc<dyn Clock>,
        server_id: impl Into<String>,
    ) -> Result<Auth, String> {
        let auth = Auth {
            clock,
            server_id: server_id.into(),
            backend,
            state: Mutex::new(State::default()),
            ttls: default_ttls(),
        };
        if let Some(dir) = legacy_dir {
            auth.import_snapshot(dir)?;
        }
        let snap = auth
            .backend
            .registry()
            .credential_snapshot()
            .map_err(|e| format!("registry: {e}"))?;
        *auth.lock() = State::from_snapshot(snap);
        Ok(auth)
    }

    /// The one-time import of P0's `server/auth.json` (idempotent: rows already in the registry
    /// stay as they are; the file is renamed to `auth.json.imported` once everything is in).
    fn import_snapshot(&self, dir: &Path) -> Result<(), String> {
        let path = dir.join("auth.json");
        if !path.exists() {
            return Ok(());
        }
        let bytes = agent_memory_platform::fs::read_private(&path, 64 << 20).map_err(|e| format!("auth.json: {e}"))?;
        let mut snap = snapshot::parse_state(&String::from_utf8_lossy(&bytes))?.into_snapshot();
        // A key P0 named `owner` and stored as `service` is the owner key.
        for k in &mut snap.admin_keys {
            if k.kind == AdminKind::Service && k.name == "owner" {
                k.kind = AdminKind::Owner;
            }
        }
        let n = snap.devices.len() + snap.admin_keys.len() + snap.tokens.len();
        let log = rec::AuthLogRow {
            at: self.now(),
            event: "snapshot_imported".into(),
            detail: format!("{{\"records\":{n}}}"),
            ..Default::default()
        };
        self.backend
            .registry()
            .apply(RegistryChange::Credentials(vec![
                CredentialChange::Import(Box::new(snap)),
                CredentialChange::Log(log),
            ]))
            .map_err(|e| format!("importing auth.json: {e}"))?;
        std::fs::rename(&path, dir.join("auth.json.imported")).map_err(|e| format!("auth.json: {e}"))
    }

    /// Milliseconds left of an approval lockout (five wrong codes lock approvals for five minutes).
    pub fn approvals_locked(&self) -> Option<u64> {
        let left = self.lock().locked_until - self.now();
        (left > 0).then_some(left as u64)
    }

    /// Records an approval with a wrong code; the fifth within five minutes starts the lockout.
    pub fn note_wrong_code(&self, by: &str) {
        let now = self.now();
        let mut s = self.lock();
        s.wrong_codes.retain(|t| now - t < LOCKOUT_MS);
        s.wrong_codes.push(now);
        let lock = s.wrong_codes.len() >= MAX_WRONG_CODES;
        if lock {
            s.locked_until = now + LOCKOUT_MS;
            s.wrong_codes.clear();
        }
        let change = self.log_row(
            &s,
            if lock { "enroll_locked" } else { "enroll_wrong_code" },
            &AuditRow {
                credential: by,
                ..Default::default()
            },
        );
        drop(s);
        let _ = self.commit(vec![change]);
    }

    pub fn server_id(&self) -> &str {
        &self.server_id
    }

    pub fn now(&self) -> i64 {
        self.clock.now_ms()
    }

    /// The registry the credentials live in (tests read `auth_log` through it).
    pub fn registry(&self) -> &dyn agent_memory_core::storage::Registry {
        self.backend.registry()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn commit(&self, changes: Vec<CredentialChange>) -> Result<(), AuthError> {
        Ok(self.backend.registry().apply(RegistryChange::Credentials(changes))?)
    }

    fn log_row(&self, s: &State, event: &str, row: &AuditRow<'_>) -> CredentialChange {
        CredentialChange::Log(rec::AuthLogRow {
            seq: 0,
            at: self.now(),
            event: event.into(),
            credential_id: (!row.credential.is_empty()).then(|| row.credential.to_string()),
            agent_id: row.agent.map(str::to_string),
            kind: s.kind_of(row.credential).map(str::to_string),
            source: row.source.map(str::to_string),
            detail: if row.detail.is_empty() {
                "{}".into()
            } else {
                json_detail(row.detail)
            },
        })
    }

    /// One audit line: what happened, which credential, a short detail. Never a token, key or
    /// signature (access §6.7). Admin events carry the credential's kind (`owner`, `service`).
    pub fn audit(&self, event: &str, credential: &str, detail: &str) {
        self.audit_row(
            event,
            &AuditRow {
                credential,
                detail,
                ..Default::default()
            },
        );
    }

    pub fn audit_row(&self, event: &str, row: &AuditRow<'_>) {
        let s = self.lock();
        let change = self.log_row(&s, event, row);
        drop(s);
        if let Err(e) = self.commit(vec![change]) {
            eprintln!("agent-memoryd: cannot write the audit log: {}", e.message());
        }
    }

    // ---- tokens -------------------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn mint(
        &self,
        s: &mut State,
        token_id: String,
        credential: &str,
        agent: Option<String>,
        role: Role,
        ttl_ms: i64,
        label: &str,
        event: &str,
        by: &str,
    ) -> Result<Issued, AuthError> {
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
        // Expired tokens older than a day are dropped, so the table does not grow without bound.
        let changes = vec![
            CredentialChange::PutToken(token_rec(&rec)),
            CredentialChange::PruneTokens {
                before: now - TOKEN_KEEP_MS,
            },
            self.log_row(
                s,
                event,
                &AuditRow {
                    credential: by,
                    agent: agent.as_deref(),
                    detail: &token_id,
                    ..Default::default()
                },
            ),
        ];
        self.commit(changes)?;
        s.tokens.insert(rec.hash.clone(), rec);
        s.tokens.retain(|_, t| t.expires_at + TOKEN_KEEP_MS > now);
        Ok(Issued {
            token,
            token_id,
            expires_at_ms,
            role,
            agent,
            credential_id: credential.to_string(),
        })
    }

    /// The token for a verified proof: agents 60 minutes, admins 5.
    pub fn issue_for(&self, who: &Identified) -> Result<Issued, AuthError> {
        let ttl = self.ttls[usize::from(who.role == Role::Admin)].load(std::sync::atomic::Ordering::Relaxed);
        let mut s = self.lock();
        let token_id = util::new_id("tok", self.now());
        self.mint(
            &mut s,
            token_id,
            &who.credential_id,
            who.agent.clone(),
            who.role,
            ttl,
            "",
            "token_renewed",
            &who.credential_id,
        )
    }

    /// `token issue`: a host's short-lived token for one agent; its credential is the token itself.
    pub fn issue_to_agent(&self, agent: &str, ttl_s: u32, label: &str, by: &str) -> Result<Issued, AuthError> {
        let mut s = self.lock();
        let token_id = util::new_id("tok", self.now());
        self.mint(
            &mut s,
            token_id.clone(),
            &token_id,
            Some(agent.to_string()),
            Role::Agent,
            i64::from(ttl_s) * 1000,
            label,
            "token_issued",
            by,
        )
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

    /// Revokes a token (the next call with it is refused); `by` is the acting credential.
    pub fn revoke_token(&self, token_id: &str, by: &str) -> Result<Option<TokenRec>, AuthError> {
        let mut s = self.lock();
        let Some(hash) = s.tokens.values().find(|t| t.token_id == token_id).map(|t| t.hash.clone()) else {
            return Ok(None);
        };
        let now = self.now();
        let agent = s.tokens.get(&hash).and_then(|t| t.agent.clone());
        let changes = vec![
            CredentialChange::RevokeToken {
                id: token_id.to_string(),
                at: now,
            },
            self.log_row(
                &s,
                "token_revoked",
                &AuditRow {
                    credential: by,
                    agent: agent.as_deref(),
                    detail: token_id,
                    ..Default::default()
                },
            ),
        ];
        self.commit(changes)?;
        let rec = s.tokens.get_mut(&hash).ok_or(AuthError::UnknownToken)?;
        rec.revoked = true;
        Ok(Some(rec.clone()))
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
    /// A proof over a TLS exporter value.
    pub fn verify_proof(&self, p: &KeyProof, binding: &[u8]) -> Result<Identified, AuthError> {
        self.verify_proof_on(p, binding, false)
    }

    /// `unix`: the binding is the Unix socket's challenge (its own label), else the TLS exporter.
    pub fn verify_proof_on(&self, p: &KeyProof, binding: &[u8], unix: bool) -> Result<Identified, AuthError> {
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
        let message = proof::auth_bytes_for(unix, &self.server_id, binding, &agent_field, &p.credential_id, at_ms as u64);
        ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, &public)
            .verify(&message, &p.signature)
            .map_err(|_| bad("the signature does not verify"))?;
        drop(s);
        let mut s = self.lock();
        let mut persist = false;
        if let Some(d) = s.devices.get_mut(&p.credential_id) {
            d.last_used_at = Some(now);
            persist = true;
        }
        if persist && s.touched.get(&p.credential_id).is_none_or(|t| now - t >= TOUCH_EVERY_MS) {
            // A missed touch is only a stale `last_used_at`, never a refused call.
            if self
                .commit(vec![CredentialChange::TouchDevice {
                    id: p.credential_id.clone(),
                    at: now,
                }])
                .is_ok()
            {
                s.touched.insert(p.credential_id.clone(), now);
            }
        }
        Ok(Identified {
            credential_id: p.credential_id.clone(),
            agent,
            role,
            protection,
        })
    }
}

/// A detail string as the JSON object `auth_log.detail` holds.
fn json_detail(detail: &str) -> String {
    format!("{{\"detail\":{}}}", serde_json::Value::String(detail.to_string()))
}

mod convert;
mod records;
mod types;
pub use types::*;
mod snapshot;
use convert::*;

#[cfg(test)]
mod tests;
