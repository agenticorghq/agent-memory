//! P1a-A1: the memory registry's credential tables. The same rules as the SQLite registry's SQL:
//! unique ids, token hashes and code hashes; revoking a device, an admin key or an agent revokes
//! the tokens obtained with it; a batch applies whole or not at all.

use std::collections::BTreeMap;

use agent_memory_core::credentials::*;
use agent_memory_core::storage::{StoreError, StoreErrorKind};

#[derive(Debug, Default, Clone)]
pub struct Creds {
    devices: BTreeMap<String, DeviceRec>,
    admin_keys: BTreeMap<String, AdminKeyRec>,
    enrollments: BTreeMap<String, EnrollmentRec>,
    tokens: BTreeMap<String, TokenRec>,
    log: Vec<AuthLogRow>,
}

fn not_found(what: &str) -> StoreError {
    StoreError::new(StoreErrorKind::NotFound, format!("no such {what}"))
}

fn conflict(what: &str) -> StoreError {
    StoreError::new(StoreErrorKind::Conflict, what.to_string())
}

impl Creds {
    pub fn token(&self, hash: &str) -> Option<AccessToken> {
        let rec = self.tokens.values().find(|t| t.hash == hash)?.clone();
        let credential_revoked = self.credential(&rec.credential_id).is_some_and(|c| c.revoked());
        Some(AccessToken { rec, credential_revoked })
    }

    pub fn credential(&self, id: &str) -> Option<Credential> {
        self.devices
            .get(id)
            .cloned()
            .map(Credential::Device)
            .or_else(|| self.admin_keys.get(id).cloned().map(Credential::Admin))
    }

    pub fn enrollment(&self, code_hash: &str) -> Option<EnrollmentRec> {
        self.enrollments.values().find(|e| e.code_hash == code_hash).cloned()
    }

    pub fn snapshot(&self) -> CredentialSnapshot {
        CredentialSnapshot {
            devices: self.devices.values().cloned().collect(),
            admin_keys: self.admin_keys.values().cloned().collect(),
            enrollments: self.enrollments.values().cloned().collect(),
            tokens: self.tokens.values().cloned().collect(),
        }
    }

    pub fn auth_log(&self, after: i64, limit: u32) -> Vec<AuthLogRow> {
        self.log.iter().filter(|r| r.seq > after).take(limit as usize).cloned().collect()
    }

    fn put_token(&mut self, t: TokenRec) -> Result<(), StoreError> {
        if self.tokens.values().any(|o| o.hash == t.hash && o.id != t.id) {
            return Err(conflict("token hash exists"));
        }
        self.tokens.insert(t.id.clone(), t);
        Ok(())
    }

    fn put_enrollment(&mut self, e: EnrollmentRec) -> Result<(), StoreError> {
        if self.enrollments.values().any(|o| o.code_hash == e.code_hash && o.id != e.id) {
            return Err(conflict("code hash exists"));
        }
        self.enrollments.insert(e.id.clone(), e);
        Ok(())
    }

    fn revoke_tokens_of(&mut self, credential: &str, at: i64) {
        for t in self
            .tokens
            .values_mut()
            .filter(|t| t.credential_id == credential && t.revoked_at.is_none())
        {
            t.revoked_at = Some(at);
        }
    }

    fn apply_one(&mut self, change: CredentialChange) -> Result<(), StoreError> {
        match change {
            CredentialChange::PutDevice(d) => {
                self.devices.insert(d.id.clone(), d);
            }
            CredentialChange::TouchDevice { id, at } => {
                let d = self.devices.get_mut(&id).ok_or_else(|| not_found("device"))?;
                d.last_used_at = Some(d.last_used_at.map_or(at, |l| l.max(at)));
            }
            CredentialChange::RevokeDevice { id, at } => {
                let d = self.devices.get_mut(&id).ok_or_else(|| not_found("device"))?;
                d.revoked_at.get_or_insert(at);
                self.revoke_tokens_of(&id, at);
            }
            CredentialChange::PutAdminKey(k) => {
                self.admin_keys.insert(k.id.clone(), k);
            }
            CredentialChange::RevokeAdminKey { id, at } => {
                let k = self.admin_keys.get_mut(&id).ok_or_else(|| not_found("admin key"))?;
                k.revoked_at.get_or_insert(at);
                self.revoke_tokens_of(&id, at);
            }
            CredentialChange::PutEnrollment(e) => self.put_enrollment(e)?,
            CredentialChange::SetEnrollment {
                id,
                state,
                credential_id,
                agent_result,
            } => {
                let e = self.enrollments.get_mut(&id).ok_or_else(|| not_found("enrollment"))?;
                e.state = state;
                if credential_id.is_some() {
                    e.credential_id = credential_id;
                }
                if agent_result.is_some() {
                    e.agent_result = agent_result;
                }
            }
            CredentialChange::DeleteEnrollmentsBefore { at } => self.enrollments.retain(|_, e| e.expires_at >= at),
            CredentialChange::PutToken(t) => self.put_token(t)?,
            CredentialChange::RevokeToken { id, at } => {
                let t = self.tokens.get_mut(&id).ok_or_else(|| not_found("token"))?;
                t.revoked_at.get_or_insert(at);
            }
            CredentialChange::RevokeAgent { agent, at } => {
                let ids: Vec<String> = self
                    .devices
                    .values()
                    .filter(|d| d.agent_id == agent)
                    .map(|d| d.id.clone())
                    .collect();
                for id in ids {
                    if let Some(d) = self.devices.get_mut(&id) {
                        d.revoked_at.get_or_insert(at);
                    }
                    self.revoke_tokens_of(&id, at);
                }
                for t in self
                    .tokens
                    .values_mut()
                    .filter(|t| t.agent_id.as_deref() == Some(agent.as_str()) && t.revoked_at.is_none())
                {
                    t.revoked_at = Some(at);
                }
            }
            CredentialChange::PruneTokens { before } => self.tokens.retain(|_, t| t.expires_at >= before),
            CredentialChange::Log(mut row) => {
                row.seq = self.log.last().map_or(1, |r| r.seq + 1);
                self.log.push(row);
            }
            CredentialChange::Import(snap) => {
                for d in snap.devices {
                    self.devices.entry(d.id.clone()).or_insert(d);
                }
                for k in snap.admin_keys {
                    self.admin_keys.entry(k.id.clone()).or_insert(k);
                }
                for e in snap.enrollments {
                    if !self.enrollments.contains_key(&e.id) {
                        self.put_enrollment(e)?;
                    }
                }
                for t in snap.tokens {
                    if !self.tokens.contains_key(&t.id) {
                        self.put_token(t)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Applies the changes whole or not at all.
    pub fn apply(&mut self, changes: Vec<CredentialChange>) -> Result<(), StoreError> {
        let mut next = self.clone();
        for c in changes {
            next.apply_one(c)?;
        }
        *self = next;
        Ok(())
    }
}
