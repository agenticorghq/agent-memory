//! Tests of the credential service.

use super::*;
use agent_memory_core::ports::VirtualClock;
use agent_memory_core::storage::Backend;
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
        .start_enrollment(
            NewEnrollment {
                agent_id: Some("agt_a".into()),
                create: None,
                admin_key: false,
                device_name: "laptop".into(),
                platform: "linux".into(),
                protection: 5,
                public_key: dev.point(),
                source: "unix".into(),
            },
            0,
        )
        .unwrap();
    let e = auth.approve_enrollment(&started.id, "agt_a", "adm_x", "auto").unwrap();
    (auth, clock, dev, e.device_id.unwrap())
}

#[test]
fn tokens_expire_on_the_clock_and_revoke_on_the_next_use() {
    let (auth, clock, dev, device) = enrolled();
    let binding = [3u8; 32];
    let who = auth
        .verify_proof(&dev.proof(&device, "agt_a", &binding, clock.now_ms()), &binding)
        .unwrap();
    assert_eq!((who.role, who.agent.as_deref()), (Role::Agent, Some("agt_a")));
    let issued = auth.issue_for(&who).unwrap();
    assert!(issued.token.starts_with("amt_") && issued.token.len() == 47);
    let p = auth.check_token(&issued.token).unwrap();
    assert_eq!(p.credential_id, device, "the idempotency caller is the device, not the token");
    clock.advance(AGENT_TOKEN_TTL_MS - 1).unwrap();
    auth.check_token(&issued.token).unwrap();
    clock.advance(1).unwrap();
    assert_eq!(
        auth.check_token(&issued.token).unwrap_err(),
        AuthError::Expired,
        "valid while now < expires_at"
    );
    assert_eq!(auth.check_token("amt_nope").unwrap_err(), AuthError::UnknownToken);
    // A revoked device revokes its tokens.
    let again = auth.issue_for(&who).unwrap();
    auth.check_token(&again.token).unwrap();
    let (_, n) = auth.revoke_device(&device, "adm").unwrap().unwrap();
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
    assert!(matches!(
        auth.verify_proof(&dev.proof(&device, "agt_a", &b, now), &[8u8; 32]),
        Err(AuthError::BadProof(_))
    ));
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
    let enroll_sig = dev
        .pair
        .sign(&dev.rng, &proof::enroll_bytes(&device, &b))
        .unwrap()
        .as_ref()
        .to_vec();
    let mut p = dev.proof(&device, "agt_a", &b, now);
    p.signature = enroll_sig;
    assert!(auth.verify_proof(&p, &b).is_err());
    // A revoked device cannot renew.
    auth.revoke_device(&device, "adm").unwrap().unwrap();
    assert_eq!(
        auth.verify_proof(&dev.proof(&device, "agt_a", &b, now), &b).unwrap_err(),
        AuthError::Revoked
    );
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
    let started = auth.start_enrollment(spec("a"), 0).unwrap();
    assert_eq!(auth.enrollment_by_code(&started.user_code).unwrap().id, started.id);
    assert_eq!(
        auth.enrollment_by_code(&started.user_code.to_lowercase().replace('-', ""))
            .unwrap()
            .id,
        started.id
    );
    clock.advance(ENROLL_TTL_MS).unwrap();
    assert!(auth.approve_enrollment(&started.id, "agt", "adm", "admin").is_err(), "expired");
    for _ in 0..10 {
        auth.start_enrollment(spec("b"), 0).unwrap();
    }
    assert!(auth.start_enrollment(spec("b"), 0).is_err(), "ten pending per source address");
    auth.start_enrollment(spec("c"), 0).unwrap();
    let e = auth.pending_enrollments().remove(0);
    auth.deny_enrollment(&e.id, "adm").unwrap();
    assert!(auth.approve_enrollment(&e.id, "agt", "adm", "admin").is_err(), "denied");
}

fn data_root(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("am-auth-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    agent_memory_platform::fs::ensure_private_dir(&dir).unwrap();
    dir
}

fn sqlite(dir: &std::path::Path) -> Arc<dyn Backend> {
    let cfg = agent_memory_store_sqlite::SqliteConfig::new(dir);
    Arc::new(agent_memory_store_sqlite::SqliteBackend::open(cfg).unwrap())
}

#[test]
fn credentials_survive_a_restart_and_tokens_never_reach_the_audit() {
    let dir = data_root("restart");
    let clock = Arc::new(VirtualClock::new(1_772_355_600_000));
    let auth = Auth::open(sqlite(&dir), None, clock.clone(), SERVER).unwrap();
    let issued = auth.issue_to_agent("agt_a", 300, "sandbox", "adm_x").unwrap();
    let revoked = auth.issue_to_agent("agt_a", 300, "old", "adm_x").unwrap();
    auth.revoke_token(&revoked.token_id, "adm_x").unwrap().unwrap();
    let key = auth
        .add_admin_key(AdminKeyKind::Service as i32, "host", Dev::new().point(), "adm_x")
        .unwrap();
    auth.revoke_admin_key(&key.id, "adm_x").unwrap().unwrap();
    drop(auth);
    let auth = Auth::open(sqlite(&dir), None, clock, SERVER).unwrap();
    assert_eq!(auth.check_token(&issued.token).unwrap().agent.as_deref(), Some("agt_a"));
    assert_eq!(auth.check_token(&revoked.token).unwrap_err(), AuthError::Revoked);
    assert!(auth.admin_key(&key.id).unwrap().revoked, "a revoked key stays revoked");
    let rows = auth.registry().auth_log(0, 100).unwrap();
    let events: Vec<&str> = rows.iter().map(|r| r.event.as_str()).collect();
    assert_eq!(
        events,
        [
            "token_issued",
            "token_issued",
            "token_revoked",
            "admin_key_added",
            "admin_key_revoked"
        ]
    );
    let text = format!("{rows:?}");
    assert!(!text.contains("amt_"), "tokens are never logged: {text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_p0_snapshot_is_imported_once_and_an_owner_named_service_key_becomes_the_owner() {
    let dir = data_root("import");
    let dev = Dev::new();
    let hex = |b: &[u8]| agent_memory_proto::proof::hex(b);
    let snapshot = format!(
        r#"{{"version":1,
        "devices":[{{"id":"dev_old","agent_id":"agt_a","name":"laptop","platform":"linux","protection":5,"public_key":"{}",
                    "enrolled_at":10,"last_used_at":null,"revoked":false,"enrolled_by":"auto (auto)"}}],
        "admin_keys":[{{"id":"adm_old","kind":3,"name":"owner","public_key":"{}","created_at":11,"revoked":false}},
                      {{"id":"adm_svc","kind":3,"name":"host","public_key":"{}","created_at":12,"revoked":false}}],
        "enrollments":[],
        "tokens":[{{"token_id":"tok_old","hash":"{}","credential_id":"dev_old","agent":"agt_a","role":1,"issued_at":20,
                   "expires_at":4102444800000,"revoked":false,"label":""}}]}}"#,
        hex(&dev.point()),
        hex(&dev.point()),
        hex(&dev.point()),
        blake3::hash(b"amt_legacy").to_hex()
    );
    agent_memory_platform::fs::write_private_atomic(&dir.join("auth.json"), snapshot.as_bytes(), true).unwrap();
    // The backend creates the agent the device belongs to (devices reference stores).
    let backend = sqlite(&dir);
    backend
        .create(&agent_memory_core::storage::NewStore {
            store_id: "st-a".into(),
            agent: "agt_a".into(),
            display_name: "a".into(),
            settings: vec![],
            created_at: 1,
        })
        .unwrap();
    let clock = Arc::new(VirtualClock::new(1_772_355_600_000));
    let auth = Auth::open(backend.clone(), Some(&dir), clock.clone(), SERVER).unwrap();
    assert!(!dir.join("auth.json").exists(), "renamed after the import");
    assert!(dir.join("auth.json.imported").exists());
    assert!(auth.device("dev_old").is_some());
    assert_eq!(
        auth.admin_key("adm_old").unwrap().kind_word(),
        "owner",
        "named owner: the owner key"
    );
    assert_eq!(auth.admin_key("adm_svc").unwrap().kind_word(), "service");
    assert_eq!(auth.check_token("amt_legacy").unwrap().agent.as_deref(), Some("agt_a"));
    // Importing again (the file came back after a crash before the rename) changes nothing.
    auth.revoke_token("tok_old", "adm_x").unwrap().unwrap();
    std::fs::copy(dir.join("auth.json.imported"), dir.join("auth.json")).unwrap();
    let again = Auth::open(backend, Some(&dir), clock, SERVER).unwrap();
    assert_eq!(
        again.check_token("amt_legacy").unwrap_err(),
        AuthError::Revoked,
        "the revocation stays"
    );
    assert_eq!(again.admin_keys().len(), 2);
    assert_eq!(again.devices(None).len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn admin_proofs_give_five_minute_tokens_and_a_revoked_key_gives_none() {
    let clock = Arc::new(VirtualClock::new(1_772_355_600_000));
    let auth = Auth::ephemeral(clock.clone(), SERVER);
    let (owner, svc) = (Dev::new(), Dev::new());
    let o = auth.add_admin_key(AdminKeyKind::Owner as i32, "owner", owner.point(), "").unwrap();
    let k = auth
        .add_admin_key(AdminKeyKind::Service as i32, "host", svc.point(), &o.id)
        .unwrap();
    let b = [5u8; 32];
    for (dev, id, kind) in [(&owner, &o.id, "owner"), (&svc, &k.id, "service")] {
        let who = auth.verify_proof(&dev.proof(id, "", &b, clock.now_ms()), &b).unwrap();
        assert_eq!(who.role, Role::Admin);
        let t = auth.issue_for(&who).unwrap();
        assert_eq!(t.expires_at_ms - clock.now_ms(), ADMIN_TOKEN_TTL_MS);
        assert_eq!(auth.admin_kind_of(id), Some(kind));
        let p = auth.check_token(&t.token).unwrap();
        assert_eq!((p.role, p.credential_id.as_str()), (Role::Admin, id.as_str()));
    }
    // An admin proof naming an agent, or a device key standing in for an admin key, is refused.
    assert!(auth.verify_proof(&owner.proof(&o.id, "agt_a", &b, clock.now_ms()), &b).is_err());
    assert!(
        auth.verify_proof(&svc.proof(&o.id, "", &b, clock.now_ms()), &b).is_err(),
        "another key's signature"
    );
    // Revoking the service key ends its tokens on the next call and gives it no new one.
    let who = auth.verify_proof(&svc.proof(&k.id, "", &b, clock.now_ms()), &b).unwrap();
    let t = auth.issue_for(&who).unwrap();
    auth.revoke_admin_key(&k.id, &o.id).unwrap().unwrap();
    assert_eq!(auth.check_token(&t.token).unwrap_err(), AuthError::Revoked);
    assert_eq!(
        auth.verify_proof(&svc.proof(&k.id, "", &b, clock.now_ms()), &b).unwrap_err(),
        AuthError::Revoked
    );
    // The audit names the key's kind on admin events.
    let rows = auth.registry().auth_log(0, 100).unwrap();
    let revoked = rows.iter().find(|r| r.event == "admin_key_revoked").unwrap();
    assert_eq!(
        (revoked.credential_id.as_deref(), revoked.kind.as_deref()),
        (Some(o.id.as_str()), Some("owner"))
    );
}
