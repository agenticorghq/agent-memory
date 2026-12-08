//! Enrollments, devices and admin keys of the credential service (P1a A1, A6).

use super::*;

impl Auth {
    // ---- enrollment ---------------------------------------------------------------------------

    pub fn start_enrollment(&self, spec: NewEnrollment, conn_id: u64) -> Result<Started, AuthError> {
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
        let source = spec.source.clone();
        let rec = Enrollment {
            id: id.clone(),
            code_hash: code_hash(&user_code),
            spec,
            nonce: nonce.clone(),
            created_at: now,
            expires_at: now + self.enroll_ttl_ms(),
            state: EnrollState::Pending,
            device_id: None,
            agent_result: None,
        };
        let changes = vec![
            CredentialChange::PutEnrollment(enrollment_rec(&rec)),
            CredentialChange::DeleteEnrollmentsBefore { at: now - ENROLL_KEEP_MS },
            self.log_row(
                &s,
                "enroll_requested",
                &AuditRow {
                    source: Some(&source),
                    detail: &id,
                    ..Default::default()
                },
            ),
        ];
        self.commit(changes)?;
        s.enrollments.insert(id.clone(), rec);
        s.enrollments.retain(|_, e| e.expires_at + ENROLL_KEEP_MS > now);
        let live: Vec<String> = s.enrollments.keys().cloned().collect();
        s.started_on.retain(|k, _| live.contains(k));
        if conn_id != 0 {
            s.started_on.insert(id.clone(), conn_id);
        }
        Ok(Started {
            id,
            user_code,
            nonce,
            expires_at: now + self.enroll_ttl_ms(),
        })
    }

    /// The enrollment, if it exists (expiry is the caller's to read from `expires_at`).
    pub fn enrollment(&self, id: &str) -> Option<Enrollment> {
        self.lock().enrollments.get(id).cloned()
    }

    /// Whether the enrollment was started on this connection (the owner's self-approval).
    pub fn started_on(&self, id: &str, conn_id: u64) -> bool {
        conn_id != 0 && self.lock().started_on.get(id) == Some(&conn_id)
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
    /// `by` is the approving admin credential; `method` is `admin` or `auto` (the owner key
    /// approving its own request, access §6.3).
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
        let mut changes = Vec::new();
        let mut new_device = None;
        let mut new_key = None;
        let device_id = if e.spec.admin_key {
            let key = AdminKey {
                id: util::new_id("adm", now),
                kind: AdminKeyKind::Owner as i32,
                name: e.spec.device_name.clone(),
                public_key: e.spec.public_key.clone(),
                created_at: now,
                revoked: false,
            };
            changes.push(CredentialChange::PutAdminKey(admin_rec(&key)));
            let id = key.id.clone();
            new_key = Some(key);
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
                // The approving admin credential (automatic approvals: the owner key's id).
                enrolled_by: by.to_string(),
            };
            changes.push(CredentialChange::PutDevice(device_rec(&dev)));
            let id = dev.id.clone();
            new_device = Some(dev);
            id
        };
        changes.push(CredentialChange::SetEnrollment {
            id: id.to_string(),
            state: EnrollmentState::Approved,
            credential_id: Some(device_id.clone()),
            agent_result: Some(agent_id.to_string()),
        });
        let event = if method == "auto" { "enroll_auto" } else { "enroll_approved" };
        changes.push(self.log_row(
            &s,
            event,
            &AuditRow {
                credential: by,
                agent: Some(agent_id),
                source: Some(&e.spec.source),
                detail: &format!("{id} -> {device_id}"),
            },
        ));
        self.commit(changes)?;
        if let Some(d) = new_device {
            s.devices.insert(d.id.clone(), d);
        }
        if let Some(k) = new_key {
            s.admin_keys.insert(k.id.clone(), k);
        }
        let rec = s.enrollments.get_mut(id).ok_or(AuthError::NotFound)?;
        rec.state = EnrollState::Approved;
        rec.device_id = Some(device_id);
        rec.agent_result = Some(agent_id.to_string());
        Ok(rec.clone())
    }

    pub fn deny_enrollment(&self, id: &str, by: &str) -> Result<(), AuthError> {
        let mut s = self.lock();
        let e = s.enrollments.get(id).ok_or(AuthError::NotFound)?;
        if e.state != EnrollState::Pending {
            return Err(AuthError::Limit("the enrollment is not pending"));
        }
        let changes = vec![
            CredentialChange::SetEnrollment {
                id: id.to_string(),
                state: EnrollmentState::Denied,
                credential_id: None,
                agent_result: None,
            },
            self.log_row(
                &s,
                "enroll_denied",
                &AuditRow {
                    credential: by,
                    detail: id,
                    ..Default::default()
                },
            ),
        ];
        self.commit(changes)?;
        if let Some(e) = s.enrollments.get_mut(id) {
            e.state = EnrollState::Denied;
        }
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
    pub fn revoke_device(&self, id: &str, by: &str) -> Result<Option<(Device, usize)>, AuthError> {
        let mut s = self.lock();
        let Some(d) = s.devices.get(id) else { return Ok(None) };
        let agent = d.agent_id.clone();
        let now = self.now();
        let changes = vec![
            CredentialChange::RevokeDevice {
                id: id.to_string(),
                at: now,
            },
            self.log_row(
                &s,
                "device_revoked",
                &AuditRow {
                    credential: by,
                    agent: Some(&agent),
                    detail: id,
                    ..Default::default()
                },
            ),
        ];
        self.commit(changes)?;
        let dev = match s.devices.get_mut(id) {
            Some(d) => {
                d.revoked = true;
                d.clone()
            }
            None => return Ok(None),
        };
        let mut n = 0;
        for t in s.tokens.values_mut().filter(|t| t.credential_id == id && !t.revoked) {
            t.revoked = true;
            n += 1;
        }
        Ok(Some((dev, n)))
    }

    /// Revokes every device and token of an agent (`agent delete`, access §6.7); the count.
    pub fn revoke_agent(&self, agent: &str, by: &str) -> Result<usize, AuthError> {
        let mut s = self.lock();
        let now = self.now();
        let changes = vec![
            CredentialChange::RevokeAgent {
                agent: agent.to_string(),
                at: now,
            },
            self.log_row(
                &s,
                "agent_credentials_revoked",
                &AuditRow {
                    credential: by,
                    agent: Some(agent),
                    ..Default::default()
                },
            ),
        ];
        self.commit(changes)?;
        let mut n = 0;
        let ids: Vec<String> = s
            .devices
            .values()
            .filter(|d| d.agent_id == agent && !d.revoked)
            .map(|d| d.id.clone())
            .collect();
        for id in &ids {
            if let Some(d) = s.devices.get_mut(id) {
                d.revoked = true;
                n += 1;
            }
        }
        for t in s
            .tokens
            .values_mut()
            .filter(|t| !t.revoked && (t.agent.as_deref() == Some(agent) || ids.contains(&t.credential_id)))
        {
            t.revoked = true;
            n += 1;
        }
        Ok(n)
    }

    /// Adds an admin key (`admin key add`); `by` is the acting credential (empty offline).
    pub fn add_admin_key(&self, kind: i32, name: &str, public_key: Vec<u8>, by: &str) -> Result<AdminKey, AuthError> {
        let now = self.now();
        let id = util::new_id("adm", now);
        self.add_admin_key_with_id(&id, kind, name, public_key, by)
    }

    /// Registers an admin key whose id was made first (the one a key file is named after).
    pub fn add_admin_key_with_id(&self, id: &str, kind: i32, name: &str, public_key: Vec<u8>, by: &str) -> Result<AdminKey, AuthError> {
        let key = AdminKey {
            id: id.to_string(),
            kind,
            name: name.to_string(),
            public_key,
            created_at: self.now(),
            revoked: false,
        };
        let mut s = self.lock();
        let changes = vec![
            CredentialChange::PutAdminKey(admin_rec(&key)),
            self.log_row(
                &s,
                "admin_key_added",
                &AuditRow {
                    credential: by,
                    detail: &format!("{} {} {}", key.id, key.kind_word(), name),
                    ..Default::default()
                },
            ),
        ];
        self.commit(changes)?;
        s.admin_keys.insert(key.id.clone(), key.clone());
        Ok(key)
    }

    pub fn admin_keys(&self) -> Vec<AdminKey> {
        self.lock().admin_keys.values().cloned().collect()
    }

    pub fn admin_key(&self, id: &str) -> Option<AdminKey> {
        self.lock().admin_keys.get(id).cloned()
    }

    /// The kind of an admin credential (`owner`, `service`), for audit lines.
    pub fn admin_kind_of(&self, credential: &str) -> Option<&'static str> {
        self.lock().kind_of(credential)
    }

    /// Revokes an admin key and every token obtained with it (effective on the next call).
    pub fn revoke_admin_key(&self, id: &str, by: &str) -> Result<Option<AdminKey>, AuthError> {
        let mut s = self.lock();
        if !s.admin_keys.contains_key(id) {
            return Ok(None);
        }
        let now = self.now();
        let changes = vec![
            CredentialChange::RevokeAdminKey {
                id: id.to_string(),
                at: now,
            },
            self.log_row(
                &s,
                "admin_key_revoked",
                &AuditRow {
                    credential: by,
                    detail: id,
                    ..Default::default()
                },
            ),
        ];
        self.commit(changes)?;
        let out = match s.admin_keys.get_mut(id) {
            Some(k) => {
                k.revoked = true;
                k.clone()
            }
            None => return Ok(None),
        };
        for t in s.tokens.values_mut().filter(|t| t.credential_id == id) {
            t.revoked = true;
        }
        Ok(Some(out))
    }
}
