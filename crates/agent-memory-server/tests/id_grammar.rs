//! AM-ADR-79 on the server: agent ids are `[A-Za-z0-9_-]`, 1 to 128 bytes at every entry point
//! that takes one, answering `invalid_input` and naming `agent_id` (round 20, F1).
#![forbid(unsafe_code)]

mod support;

use agent_memory_core::Caller;
use agent_memory_proto::v1::{
    AgentAttachInput, AgentCreateInput, AgentDetachInput, AgentExportInput, EnrollStartInput, ErrorCode, KeyProtection,
};
use agent_memory_server::gateway::{ConnInfo, Credential, Payload};
use agent_memory_server::BackendChoice;
use prost::Message;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use support::*;

fn world() -> World {
    World::start(Opts {
        backend: BackendChoice::Sqlite,
        ..Opts::default()
    })
}

/// The bad ids: a space, a slash, a dot, a colon, a non-ASCII letter, a control character, an
/// empty id and one byte too long.
fn bad_ids() -> Vec<String> {
    vec![
        "an agent".into(),
        "a/b".into(),
        "a.b".into(),
        "agentic-org:member".into(),
        "caf\u{e9}".into(),
        "tab\there".into(),
        String::new(),
        "x".repeat(129),
    ]
}

/// The error of one call as `(code, field)`, or `None` when it succeeded.
fn answer<M: Message>(w: &World, name: &str, input: &M) -> Option<(i32, String)> {
    let req = request(Default::default(), input);
    let (conn, cred, m) = (ConnInfo::in_process(), Credential::Trusted(Caller::admin("adm_test")), method(name));
    let reply = if name == "AgentExport" {
        w.running()
            .gateway
            .call_stream(&conn, &cred, &m, Payload::Binary(&req), &mut |_| true)
    } else {
        w.running().gateway.call(&conn, &cred, &m, Payload::Binary(&req))
    };
    reply.raw().error.map(|e| (e.code, e.field.unwrap_or_default()))
}

fn invalid(r: Option<(i32, String)>, what: &str) {
    let (code, field) = r.unwrap_or_else(|| panic!("{what}: accepted"));
    assert_eq!(code, ErrorCode::InvalidInput as i32, "{what}");
    assert_eq!(field, "agent_id", "{what}");
}

#[test]
fn every_entry_point_refuses_an_id_outside_the_grammar() {
    let w = world();
    for id in bad_ids() {
        let what = format!("{id:?}");
        invalid(
            answer(
                &w,
                "AgentCreate",
                &AgentCreateInput {
                    agent_id: Some(id.clone()),
                    display_name: "Bad".into(),
                    ..Default::default()
                },
            ),
            &format!("create {what}"),
        );
        invalid(
            answer(
                &w,
                "AgentExport",
                &AgentExportInput {
                    agent_id: id.clone(),
                    ..Default::default()
                },
            ),
            &format!("export {what}"),
        );
        invalid(
            answer(&w, "AgentDetach", &AgentDetachInput { agent_id: id.clone() }),
            &format!("detach {what}"),
        );
        invalid(
            answer(
                &w,
                "AgentAttach",
                &AgentAttachInput {
                    path: "/nonexistent".into(),
                    agent_id: Some(id.clone()),
                },
            ),
            &format!("attach {what}"),
        );
        // Enrollment: the key is valid, the id is not.
        let rng = ring::rand::SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap();
        let input = EnrollStartInput {
            target: Some(agent_memory_proto::v1::enroll_start_input::Target::AgentId(id.clone())),
            device_name: "d".into(),
            platform: "linux".into(),
            public_key: agent_memory_proto::proof::spki_from_point(pair.public_key().as_ref()).unwrap(),
            protection: KeyProtection::File as i32,
            fido2_credential: None,
        };
        let req = request(Default::default(), &input);
        let reply = w.running().gateway.call(
            &ConnInfo::in_process(),
            &Credential::Anonymous,
            &method("EnrollStart"),
            Payload::Binary(&req),
        );
        invalid(
            reply.raw().error.map(|e| (e.code, e.field.unwrap_or_default())),
            &format!("enroll {what}"),
        );
    }
    // Nothing was created.
    assert!(w.running().gateway.auth.pending_enrollments().is_empty());
}

#[test]
fn ids_inside_the_grammar_and_generated_ids_are_accepted() {
    let w = world();
    for id in ["agt_01hzx", "Agent-1", "a", "UPPER_lower-9", &"y".repeat(128)] {
        let r = answer(
            &w,
            "AgentCreate",
            &AgentCreateInput {
                agent_id: Some(id.to_string()),
                display_name: "Good".into(),
                ..Default::default()
            },
        );
        assert!(r.is_none(), "{id}: {r:?}");
    }
    // A generated id (`agt_<ulid>`) and the enrollment `create` path, which generates one.
    assert!(answer(
        &w,
        "AgentCreate",
        &AgentCreateInput {
            display_name: "Generated".into(),
            ..Default::default()
        }
    )
    .is_none());
    let out = w.init_agent("coder");
    assert_eq!(out.code, 0, "{}", out.all());
    let id = agent_memory_cli::identity::find_all(&w.repo).remove(0).1.unwrap().agent_id;
    assert!(
        id.starts_with("agt_") && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
        "{id}"
    );
}

#[test]
fn import_refuses_a_bad_target_from_the_flag_and_from_the_header() {
    let w = world();
    w.init_agent("coder");
    let id = agent_memory_cli::identity::find_all(&w.repo).remove(0).1.unwrap().agent_id;
    assert_eq!(w.cli(&["remember", "a memory to export"]).code, 0);
    let path = w.root.join("e.export");
    let out = w.cli(&["agent", "export", &id, "--out", path.to_str().unwrap()]);
    assert_eq!(out.code, 0, "{}", out.all());
    // `--as-agent` outside the grammar.
    for bad in ["an agent", "a/b", "x.y"] {
        let out = w.cli(&["agent", "import", "--path", path.to_str().unwrap(), "--as-agent", bad]);
        assert_eq!(out.code, 1, "{bad}: {}", out.all());
        assert!(
            out.err.contains("invalid_input") && out.err.contains("agent_id"),
            "{bad}: {}",
            out.err
        );
    }
    // A header naming a bad agent, with the footer's hash made right again.
    let text = std::fs::read_to_string(&path).unwrap();
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    assert!(lines[0].contains(&id), "{}", lines[0]);
    lines[0] = lines[0].replace(&id, "an agent");
    let last = lines.len() - 1;
    let mut hasher = blake3::Hasher::new();
    for l in &lines[..last] {
        hasher.update(l.as_bytes());
        hasher.update(b"\n");
    }
    let mut footer: serde_json::Value = serde_json::from_str(&lines[last]).unwrap();
    footer["blake3"] = hasher.finalize().to_hex().to_string().into();
    lines[last] = serde_json::to_string(&footer).unwrap();
    let headed = w.root.join("h.export");
    std::fs::write(&headed, lines.join("\n") + "\n").unwrap();
    let out = w.cli(&["agent", "import", "--path", headed.to_str().unwrap()]);
    assert_eq!(out.code, 1, "{}", out.all());
    assert!(out.err.contains("invalid_input") && out.err.contains("agent_id"), "{}", out.err);
    // With a good `--as-agent` the same stream imports.
    let out = w.cli(&["agent", "import", "--path", headed.to_str().unwrap(), "--as-agent", "restored"]);
    assert_eq!(out.code, 0, "{}", out.all());
}
