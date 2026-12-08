//! Tests of the credential service.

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
    let who = auth
        .verify_proof(&dev.proof(&device, "agt_a", &binding, clock.now_ms()), &binding)
        .unwrap();
    assert_eq!((who.role, who.agent.as_deref()), (Role::Agent, Some("agt_a")));
    let issued = auth.issue_for(&who);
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
    auth.revoke_device(&device, "adm").unwrap();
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
    let started = auth.start_enrollment(spec("a")).unwrap();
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
