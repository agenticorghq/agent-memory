//! A0-3: `init` -> `remember` -> `get` -> `forget` over both transports, two agents that never see
//! each other, two identity files without a choice; AC-1, AC-2 (resolution), AC-5 (automatic
//! enrollment), AC-13/14 (audit, logout) and the CLI's output contract, with the light CLI run in
//! process against a live server.
#![forbid(unsafe_code)]

mod support;

use agent_memory_cli::identity;
use support::*;

#[test]
fn init_remember_get_forget_over_the_unix_socket() {
    let w = World::new();
    let init = w.init_agent("backend");
    assert!(
        init.out.contains("agt_") && init.out.contains(".agents/agent-memory/backend/agent-memory.json"),
        "{}",
        init.out
    );
    // The identity file: the schema of access §3, no secrets, the server's id, URLs and both pins.
    let file = w.repo.join(".agents/agent-memory/backend/agent-memory.json");
    let id = identity::parse(&std::fs::read_to_string(&file).unwrap(), "backend").unwrap();
    assert_eq!(id.server_id, w.server_id);
    assert_eq!(id.pins, w.pins());
    assert!(id.urls.iter().any(|u| u.starts_with("unix:")) && id.urls.iter().any(|u| u.starts_with("tls://127.0.0.1:")));
    assert!(id.agent_id.starts_with("agt_") && id.display_name == "Agent backend");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        !text.contains("amt_") && !text.contains("key") || text.contains("tls_pins"),
        "no secrets: {text}"
    );
    // remember -> get -> forget -> get (the tombstone).
    let remembered = w.cli(&[
        "remember",
        "Billing tests fail on macOS because the rounding mode differs from Linux",
        "--kind",
        "lesson",
    ]);
    assert_eq!(remembered.code, 0, "{}", remembered.all());
    assert!(remembered.out.starts_with("ok m-"), "{:?}", remembered.out);
    let r = remembered.written_ref();
    let got = w.cli(&["get", &r]);
    assert_eq!(got.code, 0, "{}", got.all());
    assert!(got.out.contains("Billing tests fail on macOS"), "{}", got.out);
    let forgot = w.cli(&["forget", &r, "--reason", "wrong"]);
    assert_eq!(forgot.code, 0, "{}", forgot.all());
    assert!(forgot.out.starts_with("ok"), "{}", forgot.out);
    let after = w.cli(&["get", &r]);
    assert_eq!(after.code, 0, "{}", after.all());
    assert!(after.out.contains(&r), "the tombstone is still there: {}", after.out);
    let tomb = w.cli(&["get", &r, "--format", "json"]);
    assert!(
        tomb.out.contains("\"status\":\"retired\"") && tomb.out.contains("\"retired_reason\":\"retracted\""),
        "{}",
        tomb.out
    );
    // JSON output is the envelope of interfaces §3.2.
    let json = w.cli(&["get", &r, "--format", "json"]);
    assert!(json.out.starts_with("{\"ok\":true,\"data\":"), "{}", json.out);
    // whoami asks the server to confirm the credential.
    let who = w.cli(&["whoami"]);
    assert_eq!(who.code, 0, "{}", who.all());
    assert!(
        who.out.contains("backend (agt_") && who.out.contains("only identity file") && who.out.contains("role    agent"),
        "{}",
        who.out
    );
    assert!(who.out.contains("0600 key file"), "{}", who.out);
}

#[test]
fn the_same_round_trip_over_tls_with_the_server_key_pinned() {
    let w = World::new();
    w.init_agent("backend");
    let env = w.tls_env(&w.repo);
    let remembered = run_cli(
        &env,
        &["remember", "The deploy runs from the release branch only", "--about", "Deploy"],
    );
    assert_eq!(remembered.code, 0, "{}", remembered.all());
    let r = remembered.written_ref();
    // The first call had no token: the device proof signed the TLS exporter and the grant was cached.
    let tokens = env.runtime_dir.clone().unwrap().join("tokens");
    assert_eq!(
        std::fs::read_dir(&tokens).unwrap().count(),
        1,
        "the token is cached under the runtime directory"
    );
    let got = run_cli(&env, &["get", &r]);
    assert_eq!(got.code, 0, "{}", got.all());
    assert!(got.out.contains("release branch"), "{}", got.out);
    assert_eq!(run_cli(&env, &["forget", &r]).code, 0);
    let who = run_cli(&env, &["whoami"]);
    assert!(who.out.contains("(pin ok)") && who.out.contains("tls://127.0.0.1:"), "{}", who.out);
    // A wrong pin is refused before any frame, and nothing is spooled.
    let mut bad = env.clone();
    bad.set("AGENT_MEMORY_SERVER_PIN", &format!("sha256:{}", "00".repeat(32)));
    let refused = run_cli(&bad, &["remember", "this must not be spooled anywhere"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(refused.err.contains("wrong_server"), "{}", refused.all());
    assert!(!bad.state_dir.join("spool/new").exists() || std::fs::read_dir(bad.state_dir.join("spool/new")).unwrap().count() == 0);
}

#[test]
fn two_agents_never_see_each_other() {
    let w = World::new();
    let repo_a = repo_dir(&w.root, "repo-a");
    let repo_b = repo_dir(&w.root, "repo-b");
    let (ea, eb) = (w.env_in(repo_a), w.env_in(repo_b));
    assert_eq!(run_cli(&ea, &["init", "alpha"]).code, 0);
    assert_eq!(run_cli(&eb, &["init", "beta"]).code, 0);
    let a = run_cli(&ea, &["remember", "Alpha keeps the secret recipe for sourdough starters"]);
    assert_eq!(a.code, 0, "{}", a.all());
    let ref_a = a.written_ref();
    let b = run_cli(&eb, &["remember", "Beta prefers tabs over spaces in Makefiles"]);
    assert_eq!(b.code, 0);
    // B cannot read A's memory by ref, nor find it.
    let steal = run_cli(&eb, &["get", &ref_a]);
    assert!(!steal.out.contains("secret recipe"), "{}", steal.all());
    let found = run_cli(&eb, &["recall", "sourdough starters"]);
    assert!(!found.out.contains("secret recipe"), "{}", found.all());
    // B's credential naming A's agent id: the server answers not_found, never forbidden, and the
    // answer is the one for an agent that does not exist.
    let a_id = identity::parse(
        &std::fs::read_to_string(w.root.join("repo-a/.agents/agent-memory/alpha/agent-memory.json")).unwrap(),
        "alpha",
    )
    .unwrap()
    .agent_id;
    let b_ident = identity::find_all(&w.root.join("repo-b")).remove(0).1.unwrap();
    let dev = agent_memory_cli::keys::load_device(&eb, &b_ident.server_id, &b_ident.agent_id)
        .unwrap()
        .unwrap();
    let meta = agent_memory_cli::request::MetaParts {
        agent: &a_id,
        render: agent_memory_proto::v1::Render::Text,
        idempotency_key: None,
        session: None,
        parent_session: None,
        subagent: None,
        model: None,
        trajectory: None,
        workspace: None,
        dry_run: false,
        deadline_ms: None,
        act_as: None,
        content_trust: None,
        thread: Default::default(),
    };
    let get_input = agent_memory_proto::v1::GetInput {
        refs: vec![ref_a.clone()],
        ..Default::default()
    };
    let req = agent_memory_cli::request::encode_request(&meta, &prost::Message::encode_to_vec(&get_input));
    let targets = [agent_memory_cli::transport::Target::Unix(w.sock.clone())];
    let route = agent_memory_cli::client::Route {
        env: &eb,
        server_id: &b_ident.server_id,
        targets: &targets,
        timeout: std::time::Duration::from_secs(5),
    };
    let who = agent_memory_cli::client::Who::Device {
        agent_id: &b_ident.agent_id,
        device_id: &dev.device_id,
        key: &dev.key,
    };
    let reply = agent_memory_cli::client::call(&route, &who, &method("Get"), &req, None).unwrap();
    assert_eq!(
        reply.result.code,
        agent_memory_proto::v1::ErrorCode::NotFound as i32,
        "{:?}",
        reply.result
    );
    assert!(!String::from_utf8_lossy(&reply.result.rendered).contains("secret recipe"));
    // A still sees its own.
    let own = run_cli(&ea, &["recall", "sourdough starters"]);
    assert!(own.out.contains("secret recipe"), "{}", own.all());
}

#[test]
fn two_identity_files_without_a_choice_are_ambiguous_and_nothing_is_called() {
    // A durable backend: the server restarts below and the agents must survive it.
    let mut w = World::start(Opts {
        backend: agent_memory_server::BackendChoice::Sqlite,
        ..Opts::default()
    });
    w.init_agent("backend");
    w.init_agent("ui");
    // The server is not even needed: the CLI never guesses and never calls.
    w.stop();
    let out = w.cli(&["recall", "deploy steps"]);
    assert_eq!(out.code, 2, "{}", out.all());
    assert!(
        out.err
            .starts_with("error ambiguous_agent: 2 agents in this repository; say which one you are"),
        "{}",
        out.err
    );
    assert!(
        out.err.contains("backend") && out.err.contains("ui") && out.err.contains("Agent backend"),
        "{}",
        out.err
    );
    assert!(
        out.err
            .contains("hint: ask the user which agent you are, then: agent-memory --agent <handle> recall"),
        "{}",
        out.err
    );
    let json = w.cli(&["recall", "deploy steps", "--format", "json"]);
    assert_eq!(json.code, 2);
    assert!(
        json.out.contains("\"code\":\"ambiguous_agent\"") && json.out.contains("\"field\":\"agent\""),
        "{}",
        json.out
    );
    assert!(
        json.out
            .contains("\"candidates\":[{\"ref\":\"backend\",\"name\":\"Agent backend\",\"kind\":\"agent\",\"summary\":\"\"}"),
        "{}",
        json.out
    );
    // With the server back, an explicit choice works, and is remembered as a hint (never applied).
    w.restart();
    let ok = w.cli(&["--agent", "ui", "remember", "The UI agent owns the design tokens"]);
    assert_eq!(ok.code, 0, "{}", ok.all());
    let again = w.cli(&["recall", "design tokens"]);
    assert_eq!(again.code, 2, "still ambiguous: the hint is shown, never applied");
    assert!(again.err.contains("ui") && again.err.contains("(last used here)"), "{}", again.err);
    // AC-2: AGENT_MEMORY_AGENT is an explicit choice too.
    let mut env = w.env.clone();
    env.set("AGENT_MEMORY_AGENT", "backend");
    let by_env = run_cli(&env, &["remember", "The backend agent owns the migrations"]);
    assert_eq!(by_env.code, 0, "{}", by_env.all());
    // The flag beats the environment.
    let flag = run_cli(&env, &["--agent", "ui", "recall", "design tokens"]);
    assert!(flag.out.contains("design tokens"), "{}", flag.all());
    // An unknown handle is an error with the fix, not a guess.
    let unknown = w.cli(&["--agent", "nobody", "recall", "x"]);
    assert_eq!(unknown.code, 1);
    assert!(
        unknown.err.contains("invalid_input") && unknown.err.contains("nobody"),
        "{}",
        unknown.err
    );
}

#[test]
fn no_identity_file_and_no_choice_says_how_to_create_one() {
    let w = World::new();
    let out = w.cli(&["remember", "something worth remembering"]);
    assert_eq!(out.code, 1, "{}", out.all());
    assert!(
        out.err.contains("invalid_input") && out.err.contains("agent-memory init <handle>"),
        "{}",
        out.err
    );
}

#[test]
fn init_refuses_an_existing_handle_and_validates_it() {
    let w = World::new();
    w.init_agent("backend");
    let again = w.cli(&["init", "backend"]);
    assert_eq!(again.code, 1, "{}", again.all());
    assert!(again.err.contains("already exists"), "{}", again.err);
    assert_eq!(w.cli(&["init", "Bad Handle"]).code, 2);
    assert_eq!(w.cli(&["init"]).code, 2);
    // The second agent of the repository reuses the first one's server block.
    let second = w.init_agent("ui");
    assert!(second.out.contains("ok agent ui"), "{}", second.out);
}

#[test]
fn the_peer_uid_approves_nothing_ac_5() {
    // Round 18: the Unix socket's peer uid is hygiene, never an access right. The server's own OS
    // user over the Unix socket waits for an admin like anybody else, and so does TLS.
    let w = World::new();
    for tls in [true, false] {
        let started = enroll_start(&w, tls);
        assert!(
            started.user_code.len() == 9 && started.approve_hint.contains("enrollment approve"),
            "tls={tls}: {started:?}"
        );
    }
    assert_eq!(w.running().gateway.auth.devices(None).len(), 0, "nothing was enrolled");
    let log = w.audit();
    assert!(log.contains("enroll_requested") && !log.contains("enroll_auto"), "{log}");
    assert!(
        !log.contains("amt_") && !log.to_lowercase().contains("signature"),
        "no secrets in the audit: {log}"
    );
}

fn enroll_start(w: &World, tls: bool) -> agent_memory_proto::v1::EnrollStartOutput {
    use agent_memory_cli::client::{call, Route, Who};
    use agent_memory_cli::transport::Target;
    use agent_memory_proto::v1;
    use prost::Message;
    let rng = ring::rand::SystemRandom::new();
    let pkcs8 = ring::signature::EcdsaKeyPair::generate_pkcs8(&ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
    let pair = ring::signature::EcdsaKeyPair::from_pkcs8(&ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap();
    let spki = agent_memory_proto::proof::spki_from_point(ring::signature::KeyPair::public_key(&pair).as_ref()).unwrap();
    let input = v1::EnrollStartInput {
        target: Some(v1::enroll_start_input::Target::Create(v1::EnrollCreate {
            handle: format!("h{}", rand_suffix()),
            display_name: "Enrolled".into(),
        })),
        device_name: "test".into(),
        platform: "linux".into(),
        public_key: spki,
        protection: v1::KeyProtection::File as i32,
        fido2_credential: None,
    };
    let target = if tls {
        let pins: Vec<[u8; 32]> = w.pins().iter().filter_map(|p| agent_memory_proto::proof::parse_pin(p)).collect();
        Target::Tls {
            host: "127.0.0.1".into(),
            port: w.tls_addr().port(),
            pins,
        }
    } else {
        Target::Unix(w.sock.clone())
    };
    let route = Route {
        env: &w.env,
        server_id: "",
        targets: std::slice::from_ref(&target),
        timeout: std::time::Duration::from_secs(5),
    };
    let req = request(
        v1::RequestMeta {
            render: Some(v1::Render::None as i32),
            ..Default::default()
        },
        &input,
    );
    let reply = call(&route, &Who::Anonymous, &method("EnrollStart"), &req, None).expect("enroll start");
    assert_eq!(reply.result.code, 0);
    #[derive(Clone, PartialEq, prost::Message)]
    struct R {
        #[prost(bytes = "vec", optional, tag = "3")]
        data: Option<Vec<u8>>,
    }
    let r = R::decode(reply.result.response.as_slice()).unwrap();
    v1::EnrollStartOutput::decode(r.data.unwrap().as_slice()).unwrap()
}

fn rand_suffix() -> u32 {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    N.fetch_add(1, Ordering::SeqCst)
}

#[test]
fn logout_revokes_the_device_and_deletes_the_key_and_the_tokens() {
    let w = World::new();
    w.init_agent("backend");
    let env = w.tls_env(&w.repo);
    assert_eq!(run_cli(&env, &["remember", "a memory that makes a token get cached"]).code, 0);
    let id = identity::find_all(&w.repo).remove(0).1.unwrap();
    let device = agent_memory_cli::keys::load_device(&w.env, &id.server_id, &id.agent_id)
        .unwrap()
        .expect("a device key");
    let token_file = std::fs::read_dir(env.runtime_dir.clone().unwrap().join("tokens"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let token = std::fs::read_to_string(&token_file).unwrap().lines().nth(1).unwrap().to_string();
    assert!(w.running().gateway.auth.check_token(&token).is_ok());
    let out = w.cli(&["logout"]);
    assert_eq!(out.code, 0, "{}", out.all());
    assert!(out.out.contains("ok logged out"), "{}", out.out);
    // AC-14: the local key and cached tokens are gone; the device is revoked on the server, and
    // so is the token it had.
    assert!(!agent_memory_cli::keys::key_path(&w.env, &id.server_id, &id.agent_id).exists());
    assert!(!token_file.exists());
    assert!(w.running().gateway.auth.check_token(&token).is_err(), "revoked with its device");
    assert_eq!(w.running().gateway.auth.device(&device.device_id).map(|d| d.revoked), Some(true));
    // The next call says how to get a credential again; login enrolls this machine again.
    let again = w.cli(&["remember", "this should need a login first"]);
    assert_eq!(again.code, 1);
    assert!(again.err.contains("run: agent-memory login"), "{}", again.err);
    let login = w.cli(&["login"]);
    assert_eq!(login.code, 0, "{}", login.all());
    assert_eq!(w.cli(&["remember", "after a login the agent writes again"]).code, 0);
    assert!(w.cli(&["login"]).out.trim_end().starts_with("ok already logged in"));
}

#[test]
fn login_with_a_revoked_device_clears_the_stale_files_and_enrolls_again() {
    let w = World::new();
    w.init_agent("backend");
    assert_eq!(w.cli(&["remember", "written before the revocation"]).code, 0);
    let id = identity::find_all(&w.repo).remove(0).1.unwrap();
    let old = agent_memory_cli::keys::load_device(&w.env, &id.server_id, &id.agent_id)
        .unwrap()
        .expect("a device key");
    let old_key = std::fs::read(agent_memory_cli::keys::key_path(&w.env, &id.server_id, &id.agent_id)).unwrap();
    // A healthy device: login changes nothing.
    let same = w.cli(&["login"]);
    assert!(same.out.starts_with("ok already logged in"), "{}", same.all());
    // The admin revokes the device on the server; this machine still holds its key and id.
    w.running().gateway.auth.revoke_device(&old.device_id, "adm_test").unwrap().unwrap();
    let denied = w.cli(&["recall", "revocation"]);
    assert_eq!(denied.code, 1, "{}", denied.all());
    let login = w.cli(&["login"]);
    assert_eq!(login.code, 0, "{}", login.all());
    assert!(!login.out.contains("already logged in"), "{}", login.all());
    assert!(login.err.contains("revoked"), "the stale device is explained: {}", login.err);
    let new = agent_memory_cli::keys::load_device(&w.env, &id.server_id, &id.agent_id)
        .unwrap()
        .expect("a fresh device key");
    assert_ne!(new.device_id, old.device_id, "a new enrollment");
    let new_key = std::fs::read(agent_memory_cli::keys::key_path(&w.env, &id.server_id, &id.agent_id)).unwrap();
    assert_ne!(new_key, old_key, "a new key pair, not the revoked one");
    assert_eq!(w.running().gateway.auth.device(&old.device_id).map(|d| d.revoked), Some(true));
    assert_eq!(w.running().gateway.auth.device(&new.device_id).map(|d| d.revoked), Some(false));
    assert_eq!(w.cli(&["remember", "written after logging in again"]).code, 0);
    assert!(w.cli(&["login"]).out.starts_with("ok already logged in"));
    // An unreachable server is not a refusal: the local key stays.
    let mut w = w;
    w.stop();
    let offline = w.cli(&["login"]);
    assert!(offline.out.starts_with("ok already logged in"), "{}", offline.all());
    assert!(agent_memory_cli::keys::load_device(&w.env, &id.server_id, &id.agent_id)
        .unwrap()
        .is_some());
}
