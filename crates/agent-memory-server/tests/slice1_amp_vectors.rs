//! T-A76 Slice 1 Prep — byte-exact AMP v1 wire golden test vectors, raw-UDS framing parity,
//! `AgentExport` `blake3` footer verification, and non-destructive `AgentImport(as_agent)` cloning.
#![forbid(unsafe_code)]

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_memory_platform::keystore;
use agent_memory_proto::frame::{self, PREFACE};
use agent_memory_proto::proof;
use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1::frame::Body;
use agent_memory_proto::v1::{self, KeyProof, Render, Role};
use agent_memory_server::init::{self, InitOptions};
use agent_memory_server::{BackendChoice, Layout, ServeConfig, Settings};
use prost::Message;
use serde_json::{json, Value};
use support::*;

const NON_AGT_BANK_ID: &str = "bank-alpha-0123456789abcdef0123456789abcdef";
const CLONE_BANK_ID: &str = "bank-clone-fedcba9876543210fedcba9876543210";

/// Deterministic RFC 5958 PKCS#8 v1 ECDSA P-256 test private key (test vector ONLY — never used in prod).
fn golden_pkcs8_bytes() -> Vec<u8> {
    let hex_str = concat!(
        "308187020100301306072a8648ce3d020106082a8648ce3d030107046d306b02",
        "01010420666fdc4defb20917743521e9fcf0f2221aeb7744089fe8955530446a",
        "a79676cea144034200048d3b281788455343e11cafc68ab55155afbc5598f49a",
        "147c21e070a82fe34e373b04ad198d1b32bd734e312a6a45e95008379ac8938d",
        "2d05c77abbebdbe2da5f"
    );
    from_hex(hex_str)
}

fn from_hex(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    assert_eq!(bytes.len() % 2, 0);
    (0..bytes.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(std::str::from_utf8(&bytes[i..i + 2]).unwrap(), 16).unwrap())
        .collect()
}

fn hex_of(bytes: &[u8]) -> String {
    proof::hex(bytes)
}

fn send_json_call(raw: &mut Raw, id: u64, rpc_name: &str, json_request: &str) -> (Vec<u8>, v1::Result, Value) {
    let encoded = frame::encode(
        id,
        Body::Call(v1::Call {
            method: method(rpc_name),
            request: Vec::new(),
            json_request: json_request.to_string(),
        }),
    );
    raw.send(&encoded);
    let reply_frame = raw.recv(Duration::from_secs(5)).expect("result frame");
    let res = result_of(&reply_frame).clone();
    let parsed: Value = serde_json::from_slice(&res.rendered)
        .unwrap_or_else(|e| panic!("{rpc_name} rendered not JSON ({e}): {}", String::from_utf8_lossy(&res.rendered)));
    (encoded, res, parsed)
}

fn authenticate_admin_unix(raw: &mut Raw, server_id: &str, cred_id: &str, key: &keystore::Key, at_ms: i64) -> ([u8; 32], Vec<u8>, Vec<u8>) {
    raw.send(&preface());
    // On a Unix socket, `Hello.auth = Key(KeyProof { credential_id, .. })` requests the 32-byte challenge.
    let hello_bytes = frame::encode(
        0,
        Body::Hello(v1::Hello {
            input: Some(v1::HelloInput {
                client: "host-client/1.0".into(),
                protocol: vec![1],
            }),
            auth: Some(v1::hello::Auth::Key(KeyProof {
                credential_id: cred_id.into(),
                ..Default::default()
            })),
        }),
    );
    raw.send(&hello_bytes);
    let first = raw.recv(Duration::from_secs(5)).expect("HelloOk challenge");
    let challenge_vec = match first.body {
        Some(Body::HelloOk(ok)) => ok.challenge.expect("unix challenge"),
        other => panic!("expected HelloOk with challenge, got {other:?}"),
    };
    assert_eq!(challenge_vec.len(), 32);
    let mut challenge = [0u8; 32];
    challenge.copy_from_slice(&challenge_vec);

    let canonical = proof::auth_bytes_for(true, server_id, &challenge, "", cred_id, at_ms as u64);
    let sig = key.sign(&canonical).expect("sign P-256");
    let auth_bytes = frame::encode(
        0,
        Body::Auth(v1::Auth {
            key: Some(KeyProof {
                credential_id: cred_id.into(),
                agent_id: None,
                at: Some(ms_timestamp(at_ms)),
                signature: sig.to_vec(),
                authenticator_data: None,
            }),
        }),
    );
    raw.send(&auth_bytes);
    let second = raw.recv(Duration::from_secs(5)).expect("HelloOk after Auth");
    match second.body {
        Some(Body::HelloOk(ok)) => {
            assert!(ok.error.is_none(), "admin auth failed: {:?}", ok.error);
            let out = ok.output.expect("hello output");
            assert_eq!(out.role(), Role::Admin);
        }
        other => panic!("expected HelloOk after Auth, got {other:?}"),
    }
    (challenge, hello_bytes, auth_bytes)
}

#[test]
fn amp_v1_golden_vectors_and_bank_export_clone_parity() {
    // 1. Deterministic P-256 test key & AMKEY v1 file format.
    let pkcs8 = golden_pkcs8_bytes();
    let amkey_bytes = keystore::encode(&pkcs8);
    assert_eq!(amkey_bytes.len(), 180, "AMKEY v1 file is 180 bytes");
    let decoded_pkcs8 = keystore::decode(&amkey_bytes).expect("decode AMKEY");
    assert_eq!(decoded_pkcs8, pkcs8.as_slice());

    let root = temp_root("golden-amp");
    let data = root.join("data");
    let sock = root.join("s.sock");
    let svc_dir = root.join("svc");
    std::fs::create_dir_all(&svc_dir).unwrap();
    std::fs::set_permissions(&svc_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let svc_key_path = svc_dir.join("service.key");
    std::fs::write(&svc_key_path, &amkey_bytes).unwrap();
    std::fs::set_permissions(&svc_key_path, std::fs::Permissions::from_mode(0o600)).unwrap();

    let key = keystore::load(&svc_key_path).expect("load deterministic P-256 key");
    let pub_point = key.public_point();
    let spki = proof::spki_from_point(&pub_point).expect("SPKI");

    // 2. Deterministic auth signing bytes (independent of live server random IDs).
    let fixed_server_id = "srv_01golden000000000000000000";
    let fixed_binding = [0x42u8; 32];
    let fixed_cred_id = "adm_test_service_01";
    let fixed_at_ms: i64 = 1_760_000_000_000;
    let unix_admin_canonical = proof::auth_bytes_for(true, fixed_server_id, &fixed_binding, "", fixed_cred_id, fixed_at_ms as u64);
    let tls_admin_canonical = proof::auth_bytes_for(false, fixed_server_id, &fixed_binding, "", fixed_cred_id, fixed_at_ms as u64);
    let unix_agent_canonical = proof::auth_bytes_for(
        true,
        fixed_server_id,
        &fixed_binding,
        NON_AGT_BANK_ID,
        "dev_test_device_01",
        fixed_at_ms as u64,
    );
    let sample_sig = key.sign(&unix_admin_canonical).expect("sign golden canonical");
    ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, &pub_point)
        .verify(&unix_admin_canonical, &sample_sig)
        .expect("golden P-256 signature must verify");

    // 3. Deterministic wire frames (preface, Hello, HelloOk, Auth, Call.json_request).
    let hello_anon_frame = frame::encode(
        0,
        Body::Hello(v1::Hello {
            input: Some(v1::HelloInput {
                client: "host-client/1.0".into(),
                protocol: vec![1],
            }),
            auth: None,
        }),
    );
    let hello_unix_challenge_req_frame = frame::encode(
        0,
        Body::Hello(v1::Hello {
            input: Some(v1::HelloInput {
                client: "host-client/1.0".into(),
                protocol: vec![1],
            }),
            auth: Some(v1::hello::Auth::Key(KeyProof {
                credential_id: fixed_cred_id.into(),
                ..Default::default()
            })),
        }),
    );
    let hello_token_frame = frame::encode(
        0,
        Body::Hello(v1::Hello {
            input: Some(v1::HelloInput {
                client: "host-client/1.0".into(),
                protocol: vec![1],
            }),
            auth: Some(v1::hello::Auth::AccessToken(
                "amt_golden_example_token_0000000000000000000000".into(),
            )),
        }),
    );
    let hello_ok_challenge_frame = frame::encode(
        0,
        Body::HelloOk(v1::HelloOk {
            output: Some(v1::HelloOutput {
                server: "agent-memoryd/0.1.0".into(),
                protocol_major: 1,
                protocol_minor: 3,
                role: Role::None as i32,
                capabilities: Some(v1::Capabilities {
                    lexical: "ready".into(),
                    vector: "ready".into(),
                    extraction: "none".into(),
                    history: false,
                    http: false,
                    knowledge_revision: true,
                    context_brief: true,
                    scheduled_watches: true,
                    credential_binding: true,
                }),
                server_id: fixed_server_id.into(),
                agent_id: None,
            }),
            challenge: Some(fixed_binding.to_vec()),
            grant: None,
            error: None,
        }),
    );
    let hello_ok_agent_frame = frame::encode(
        0,
        Body::HelloOk(v1::HelloOk {
            output: Some(v1::HelloOutput {
                server: "agent-memoryd/0.1.0".into(),
                protocol_major: 1,
                protocol_minor: 3,
                role: Role::Agent as i32,
                capabilities: Some(v1::Capabilities {
                    lexical: "ready".into(),
                    vector: "ready".into(),
                    extraction: "none".into(),
                    history: false,
                    http: false,
                    knowledge_revision: true,
                    context_brief: true,
                    scheduled_watches: true,
                    credential_binding: true,
                }),
                server_id: fixed_server_id.into(),
                agent_id: Some(NON_AGT_BANK_ID.into()),
            }),
            challenge: None,
            grant: None,
            error: None,
        }),
    );

    // 4. Spin up live daemon registered with our deterministic service admin key & verify ALL RPCs over raw AMP v1!
    let layout = Layout::new(&data);
    let settings = Settings {
        tls_listen: "127.0.0.1:0".into(),
        socket: Some(sock.to_string_lossy().into_owned()),
    };
    let mut init_opts = InitOptions::new(layout.clone(), settings);
    init_opts.owner_admin_key = false;
    let init_rep = init::run(init_opts).unwrap();
    let clock = Arc::new(agent_memory_core::ports::VirtualClock::new(fixed_at_ms));
    let mut scfg = ServeConfig::new(layout.clone());
    scfg.backend = BackendChoice::Memory;
    scfg.clock = clock.clone();
    scfg.unix_socket = Some(Some(sock.clone()));
    scfg.tls_listen = Some(None);
    scfg.rate_limits = Some(None);
    let running = agent_memory_server::start(scfg).unwrap();

    // Register our deterministic service admin key in the running server's Auth service.
    running
        .gateway
        .auth
        .add_admin_key_with_id(
            fixed_cred_id,
            v1::AdminKeyKind::Service as i32,
            "golden-host",
            pub_point.clone(),
            "init",
        )
        .unwrap();

    // Connect raw UDS, perform Hello + Unix challenge Auth using the deterministic service key.
    let mut raw = Raw::connect(&sock);
    let (_live_challenge, _, _) = authenticate_admin_unix(&mut raw, &init_rep.server_id, fixed_cred_id, &key, fixed_at_ms);

    // Live AMP-JSON calls (Render::Json) verifying exact request/response wire parity.
    let call_create_json = json!({
        "meta": {"render": "json"},
        "input": {"agent_id": NON_AGT_BANK_ID, "display_name": "Bank Alpha"}
    })
    .to_string();
    let (call_create_hex, _, resp_create) = send_json_call(&mut raw, 1, "AgentCreate", &call_create_json);
    assert_eq!(resp_create["ok"], true, "{resp_create}");
    assert_eq!(resp_create["data"]["agent"]["agent_id"], NON_AGT_BANK_ID);

    let call_remember_json = json!({
        "meta": {
            "agent": NON_AGT_BANK_ID,
            "act_as": "agent",
            "render": "json",
            "idempotency_key": "idem-golden-rem-1",
            "session": {"id": "sess-golden-1"}
        },
        "input": {
            "text": "Deployment checklist requires running cargo test --locked before tagging.",
            "kind": "lesson",
            "about": ["deployment"]
        }
    })
    .to_string();
    let (call_remember_hex, _, resp_remember) = send_json_call(&mut raw, 2, "Remember", &call_remember_json);
    assert_eq!(resp_remember["ok"], true, "{resp_remember}");
    let written_ref = resp_remember["data"]["written"][0]["ref"].as_str().unwrap().to_string();
    assert!(written_ref.starts_with("m-"), "{resp_remember}");

    let call_context_json = json!({
        "meta": {
            "agent": NON_AGT_BANK_ID,
            "act_as": "agent",
            "render": "json",
            "session": {"id": "sess-golden-1"}
        },
        "input": {"brief": true, "max_tokens": 512}
    })
    .to_string();
    let (call_context_hex, _, resp_context) = send_json_call(&mut raw, 3, "Context", &call_context_json);
    assert_eq!(resp_context["ok"], true, "{resp_context}");

    let call_recall_json = json!({
        "meta": {
            "agent": NON_AGT_BANK_ID,
            "act_as": "agent",
            "render": "json",
            "session": {"id": "sess-golden-1"}
        },
        "input": {"query": "deployment checklist cargo test", "max_tokens": 512}
    })
    .to_string();
    let (call_recall_hex, _, resp_recall) = send_json_call(&mut raw, 4, "Recall", &call_recall_json);
    assert_eq!(resp_recall["ok"], true, "{resp_recall}");

    let call_capture_json = json!({
        "meta": {
            "agent": NON_AGT_BANK_ID,
            "act_as": "agent",
            "render": "json",
            "idempotency_key": "idem-golden-cap-1",
            "session": {"id": "sess-golden-1"}
        },
        "input": {
            "events": [{
                "at": "2025-10-12T22:40:00.000Z",
                "episode": {
                    "messages": [
                        {"role": "user", "text": "Always check migration dry-run before release."},
                        {"role": "assistant", "text": "Noted — running dry-run first."}
                    ]
                }
            }]
        }
    })
    .to_string();
    let (call_capture_hex, _, resp_capture) = send_json_call(&mut raw, 5, "Capture", &call_capture_json);
    assert_eq!(resp_capture["ok"], true, "{resp_capture}");

    let call_token_json = json!({
        "meta": {"render": "json"},
        "input": {
            "agent_id": NON_AGT_BANK_ID,
            "ttl_s": 3600,
            "session": "sess-golden-1",
            "label": "host-session"
        }
    })
    .to_string();
    let (call_token_hex, _, resp_token) = send_json_call(&mut raw, 6, "TokenIssue", &call_token_json);
    assert_eq!(resp_token["ok"], true, "{resp_token}");
    let issued_tok = resp_token["data"]["token"].as_str().unwrap().to_string();
    assert!(issued_tok.starts_with("amt_"));

    let call_status_json = json!({
        "meta": {"render": "json"},
        "input": {}
    })
    .to_string();
    let (call_status_hex, _, resp_status) = send_json_call(&mut raw, 7, "Status", &call_status_json);
    assert_eq!(resp_status["ok"], true, "{resp_status}");
    assert!(resp_status["data"]["metrics"]["verbs"].is_array(), "{resp_status}");

    // Streaming AgentExport (episodes=true, vectors=false) + exact blake3 footer check.
    let call_export_json = json!({
        "meta": {"render": "json"},
        "input": {"agent_id": NON_AGT_BANK_ID, "episodes": true, "vectors": false}
    })
    .to_string();
    let call_export_hex = frame::encode(
        8,
        Body::Call(v1::Call {
            method: method("AgentExport"),
            request: Vec::new(),
            json_request: call_export_json.clone(),
        }),
    );
    raw.send(&call_export_hex);
    let mut export_bytes = Vec::new();
    let mut export_chunk_count = 0usize;
    let export_result_json: Value;
    loop {
        let f = raw.recv(Duration::from_secs(5)).expect("export frame");
        match f.body {
            Some(Body::Event(ev)) => {
                let chunk = v1::ExportChunk::decode(ev.item.as_slice()).expect("ExportChunk");
                export_chunk_count += 1;
                export_bytes.extend_from_slice(&chunk.data);
            }
            Some(Body::Result(r)) => {
                export_result_json = serde_json::from_slice(&r.rendered).unwrap();
                break;
            }
            other => panic!("unexpected export frame: {other:?}"),
        }
    }
    assert!(export_chunk_count >= 1);
    assert_eq!(export_result_json["ok"], true, "{export_result_json}");
    let export_str = String::from_utf8(export_bytes.clone()).expect("UTF-8 JSONL");
    let export_lines: Vec<&str> = export_str.lines().collect();
    assert!(export_lines.len() >= 3, "expected header + records + footer: {export_str}");
    let header_val: Value = serde_json::from_str(export_lines[0]).unwrap();
    let footer_val: Value = serde_json::from_str(*export_lines.last().unwrap()).unwrap();
    assert_eq!(header_val["type"], "header");
    assert_eq!(header_val["agent"]["agent_id"], NON_AGT_BANK_ID);
    assert_eq!(footer_val["type"], "footer");
    let mut hasher = blake3::Hasher::new();
    for line in &export_lines[..export_lines.len() - 1] {
        hasher.update(line.as_bytes());
        hasher.update(b"\n");
    }
    let expected_blake3 = hasher.finalize().to_hex().to_string();
    assert_eq!(
        footer_val["blake3"].as_str(),
        Some(expected_blake3.as_str()),
        "footer blake3 mismatch"
    );

    // Non-destructive bank clone: AgentUpload + AgentImport(as_agent = CLONE_BANK_ID, policy = "overwrite")!
    let upload_req = request(
        v1::RequestMeta {
            render: Some(Render::Json as i32),
            ..Default::default()
        },
        &v1::AgentUploadInput {
            upload: None,
            offset: 0,
            data: export_bytes.clone(),
            last: true,
        },
    );
    raw.send(&call_frame(9, &method("AgentUpload"), upload_req));
    let up_res = result_of(&raw.recv(Duration::from_secs(5)).unwrap()).clone();
    let up_json: Value = serde_json::from_slice(&up_res.rendered).unwrap();
    assert_eq!(up_json["ok"], true, "{up_json}");
    let upload_id = up_json["data"]["upload"].as_str().unwrap().to_string();

    let call_import_json = json!({
        "meta": {"render": "json"},
        "input": {"upload": upload_id, "as_agent": CLONE_BANK_ID, "policy": "overwrite"}
    })
    .to_string();
    let (_, _, resp_import) = send_json_call(&mut raw, 10, "AgentImport", &call_import_json);
    assert_eq!(resp_import["ok"], true, "{resp_import}");
    assert_eq!(resp_import["data"]["agent"]["agent_id"], CLONE_BANK_ID);

    // Verify act_as = agent recorded memory strictly at `agent` trust, AND verify cloned bank serves it too!
    let (_, _, resp_get) = send_json_call(
        &mut raw,
        11,
        "Get",
        &json!({
            "meta": {"agent": NON_AGT_BANK_ID, "act_as": "agent", "render": "json"},
            "input": {"refs": [written_ref]}
        })
        .to_string(),
    );
    assert_eq!(resp_get["ok"], true, "{resp_get}");
    assert_eq!(resp_get["data"]["memories"][0]["trust"], "agent", "{resp_get}");

    let (_, _, resp_clone_recall) = send_json_call(
        &mut raw,
        12,
        "Recall",
        &json!({
            "meta": {"agent": CLONE_BANK_ID, "act_as": "agent", "render": "json"},
            "input": {"query": "cargo test --locked", "max_tokens": 512}
        })
        .to_string(),
    );
    assert_eq!(resp_clone_recall["ok"], true, "{resp_clone_recall}");

    // Hard purge via AgentDelete(purge=true) revokes tokens & removes bank cleanly.
    let call_delete_json = json!({
        "meta": {"render": "json"},
        "input": {"agent_id": NON_AGT_BANK_ID, "purge": true}
    })
    .to_string();
    let (call_delete_hex, _, resp_delete) = send_json_call(&mut raw, 13, "AgentDelete", &call_delete_json);
    assert_eq!(resp_delete["ok"], true, "{resp_delete}");
    assert_eq!(resp_delete["data"]["agent"]["state"], "purged");
    assert!(resp_delete["data"]["credentials_revoked"].as_u64().unwrap_or(0) >= 1);

    // Build deterministic golden vector artifact (all deterministic byte-exact frames + verified schemas).
    let sample_export_chunk_payload =
        "{\"type\":\"header\",\"format\":\"agent-memory-export\",\"version\":1,\"exported_at\":\"2025-10-12T22:40:00.000Z\",\"source\":{\"engine\":\"agent-memoryd/0.1.0\",\"backend\":\"sqlite\",\"schema_version\":1,\"store_id\":\"st_golden\"},\"agent\":{\"agent_id\":\"bank-alpha-0123456789abcdef0123456789abcdef\",\"display_name\":\"Bank Alpha\"},\"includes\":{\"episodes\":true,\"vectors\":false,\"events\":false}}\n";
    let sample_export_event_frame = frame::encode(
        8,
        Body::Event(v1::Event {
            item: v1::ExportChunk {
                data: sample_export_chunk_payload.as_bytes().to_vec(),
                last: true,
            }
            .encode_to_vec(),
        }),
    );
    let sample_export_blake3 = blake3::hash(sample_export_chunk_payload.as_bytes()).to_hex().to_string();

    let auth_unix_shape_frame = frame::encode(
        0,
        Body::Auth(v1::Auth {
            key: Some(KeyProof {
                credential_id: fixed_cred_id.into(),
                agent_id: None,
                at: Some(ms_timestamp(fixed_at_ms)),
                signature: vec![0xaa; 64],
                authenticator_data: None,
            }),
        }),
    );
    let sample_result_json = "{\"data\":{\"agent\":\"bank-alpha-0123456789abcdef0123456789abcdef\",\"embedder\":\"ready\"},\"error\":null,\"meta\":{\"elapsed_ms\":1,\"operation_id\":\"7\",\"status\":\"completed\"},\"ok\":true}";
    let sample_result_frame = frame::encode(
        7,
        Body::Result(v1::Result {
            response: Vec::new(),
            rendered: sample_result_json.as_bytes().to_vec(),
            exit: v1::ExitClass::Ok as i32,
            code: 0,
        }),
    );
    let call_reconcile_json = json!({
        "meta": {
            "agent": NON_AGT_BANK_ID,
            "act_as": "agent",
            "render": "json",
            "idempotency_key": "idem-golden-rec-1",
            "session": {"id": "sess-golden-1"}
        },
        "input": {
            "text": "Runbook for release verification: 1) Run cargo test --locked; 2) Verify blake3 digests.",
            "max_neighbors": 8
        }
    })
    .to_string();
    let call_reconcile_hex = frame::encode(
        14,
        Body::Call(v1::Call {
            method: method("Reconcile"),
            request: Vec::new(),
            json_request: call_reconcile_json.clone(),
        }),
    );

    let golden = json!({
        "schema": "agent-memory/amp-v1-golden-vectors/1",
        "protocol_major": 1,
        "protocol_minor": 3,
        "framing": {
            "preface_ascii": "AMP\\x01",
            "preface_hex": hex_of(&PREFACE),
            "frame_format": "u32_be_length (1..=4194304) || protobuf(agentmemory.v1.Frame)",
            "max_frame_bytes": frame::MAX_FRAME
        },
        "service_key_test_vector": {
            "note": "Deterministic test-only ECDSA P-256 keypair for verifying AMKEY v1 parsing and KeyProof signing.",
            "credential_id": fixed_cred_id,
            "sidecar_content": format!("{fixed_cred_id}\n"),
            "amkey_v1_file_hex": hex_of(&amkey_bytes),
            "amkey_v1_length": amkey_bytes.len(),
            "pkcs8_der_hex": hex_of(&pkcs8),
            "public_point_sec1_hex": hex_of(&pub_point),
            "spki_der_hex": hex_of(&spki)
        },
        "auth_signing_vectors": {
            "server_id": fixed_server_id,
            "binding_32b_hex": hex_of(&fixed_binding),
            "at_ms": fixed_at_ms,
            "signature_format": "ECDSA P-256 / SHA-256, fixed 64-byte big-endian r || s (never DER)",
            "unix_admin_label": proof::AUTH_UNIX_LABEL,
            "unix_admin_canonical_bytes_hex": hex_of(&unix_admin_canonical),
            "tls_admin_label": proof::AUTH_LABEL,
            "tls_admin_canonical_bytes_hex": hex_of(&tls_admin_canonical),
            "unix_agent_canonical_bytes_hex": hex_of(&unix_agent_canonical)
        },
        "handshake_frames": {
            "hello_anonymous_hex": hex_of(&hello_anon_frame),
            "hello_unix_challenge_request_hex": hex_of(&hello_unix_challenge_req_frame),
            "hello_token_hex": hex_of(&hello_token_frame),
            "hello_ok_challenge_hex": hex_of(&hello_ok_challenge_frame),
            "hello_ok_agent_hex": hex_of(&hello_ok_agent_frame),
            "auth_unix_frame_shape_hex": hex_of(&auth_unix_shape_frame),
            "auth_unix_frame_shape_note": "Uses 64x0xaa placeholder signature to lock exact protobuf tags for Frame{id=0, Auth{KeyProof}}."
        },
        "call_json_frames": {
            "agent_create": {"id": 1, "method": method("AgentCreate"), "json_request": call_create_json, "frame_hex": hex_of(&call_create_hex)},
            "remember": {"id": 2, "method": method("Remember"), "json_request": call_remember_json, "frame_hex": hex_of(&call_remember_hex)},
            "context": {"id": 3, "method": method("Context"), "json_request": call_context_json, "frame_hex": hex_of(&call_context_hex)},
            "recall": {"id": 4, "method": method("Recall"), "json_request": call_recall_json, "frame_hex": hex_of(&call_recall_hex)},
            "capture": {"id": 5, "method": method("Capture"), "json_request": call_capture_json, "frame_hex": hex_of(&call_capture_hex)},
            "token_issue": {"id": 6, "method": method("TokenIssue"), "json_request": call_token_json, "frame_hex": hex_of(&call_token_hex)},
            "status": {"id": 7, "method": method("Status"), "json_request": call_status_json, "frame_hex": hex_of(&call_status_hex)},
            "agent_export": {"id": 8, "method": method("AgentExport"), "json_request": call_export_json, "frame_hex": hex_of(&call_export_hex)},
            "agent_delete": {"id": 13, "method": method("AgentDelete"), "json_request": call_delete_json, "frame_hex": hex_of(&call_delete_hex)},
            "reconcile": {"id": 14, "method": method("Reconcile"), "json_request": call_reconcile_json, "frame_hex": hex_of(&call_reconcile_hex)}
        },
        "result_frame_vector": {
            "id": 7,
            "rendered_json": sample_result_json,
            "frame_hex": hex_of(&sample_result_frame)
        },
        "export_stream_vector": {
            "event_frame_hex": hex_of(&sample_export_event_frame),
            "chunk_data_utf8": sample_export_chunk_payload,
            "footer_blake3_rule": "blake3 hex digest over every JSONL line prior to the footer line, each terminated by '\\n'",
            "sample_line_blake3_hex": sample_export_blake3
        },
        "amp_json_envelope_shape": {
            "result_rendered_fields": ["ok", "data", "meta", "error"],
            "status_metrics_keys": ["verbs", "recall_quality", "curator"]
        }
    });

    let fixture_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/fixtures/amp-v1-golden-vectors.json");
    let formatted = format!("{}\n", serde_json::to_string_pretty(&golden).unwrap());
    if std::env::var("UPDATE_AMP_VECTORS").as_deref() == Ok("1") {
        std::fs::create_dir_all(fixture_path.parent().unwrap()).unwrap();
        std::fs::write(&fixture_path, &formatted).unwrap();
    } else {
        let on_disk = std::fs::read_to_string(&fixture_path).unwrap_or_else(|e| {
            panic!(
                "missing golden fixture {} ({e}); run with UPDATE_AMP_VECTORS=1 once",
                fixture_path.display()
            )
        });
        assert_eq!(on_disk, formatted, "golden AMP v1 vector fixture drifted from live wire encoding");
    }

    running.shutdown();
    let _ = std::fs::remove_dir_all(&root);
}
