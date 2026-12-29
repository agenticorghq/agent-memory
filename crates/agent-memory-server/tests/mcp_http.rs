//! End-to-end integration tests for standalone Streamable HTTP / HTTPS MCP (`POST /mcp`,
//! `DELETE /mcp`, `OPTIONS /mcp`, `GET /healthz`, `GET /.well-known/oauth-protected-resource`).
#![forbid(unsafe_code)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_proto::v1::Role;
use agent_memory_server::auth::Identified;
use agent_memory_server::init::{self, InitOptions};
use agent_memory_server::{BackendChoice, Layout, McpHttpConfig, Running, ServeConfig, Settings};
use rustls::pki_types::{CertificateDer, ServerName};

fn temp_dir(name: &str) -> std::path::PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!(
        "am-mcp-http-{name}-{}-{seq}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn start_server(tls: bool) -> (Running, std::path::PathBuf, String, String, String) {
    let root = temp_dir(if tls { "https" } else { "http" });
    let layout = Layout::new(root.join("data"));
    let settings = Settings {
        tls_listen: "127.0.0.1:0".into(),
        socket: None,
    };
    init::run(InitOptions::new(layout.clone(), settings)).unwrap();

    let mut cfg = ServeConfig::new(layout);
    cfg.backend = BackendChoice::Memory;
    cfg.unix_socket = Some(None);
    cfg.tls_listen = Some(None);
    cfg.mcp_http = Some(McpHttpConfig {
        listen: "127.0.0.1:0".parse().unwrap(),
        tls,
        tls_cert: None,
        tls_key: None,
        allowed_origins: vec!["https://allowed.example".into()],
        public_url: Some("https://memory.example".into()),
        oauth_issuer: Some("https://auth.example".into()),
        max_connections: 32,
    });

    let running = agent_memory_server::start(cfg).unwrap();

    // Create two isolated agents + issue scoped agent tokens + an admin token.
    let admin = agent_memory_core::Caller::admin("adm_test");
    for aid in ["agt_alpha", "agt_beta"] {
        let env = serde_json::json!({
            "meta": {},
            "input": { "agent_id": aid, "display_name": aid }
        })
        .to_string();
        let rep = running.gateway.call(
            &agent_memory_server::ConnInfo::in_process(),
            &agent_memory_server::Credential::Trusted(admin.clone()),
            "AgentCreate",
            agent_memory_server::Payload::Json(&env),
        );
        assert!(rep.ok(), "AgentCreate {aid} failed: {:?}", rep.raw().error);
    }

    let tok_a = running
        .gateway
        .auth
        .issue_for(&Identified {
            credential_id: "dev_alpha".into(),
            agent: Some("agt_alpha".into()),
            role: Role::Agent,
            protection: 0,
        })
        .unwrap()
        .token;
    let tok_b = running
        .gateway
        .auth
        .issue_for(&Identified {
            credential_id: "dev_beta".into(),
            agent: Some("agt_beta".into()),
            role: Role::Agent,
            protection: 0,
        })
        .unwrap()
        .token;
    let tok_admin = running
        .gateway
        .auth
        .issue_for(&Identified {
            credential_id: "adm_test".into(),
            agent: None,
            role: Role::Admin,
            protection: 0,
        })
        .unwrap()
        .token;

    (running, root, tok_a, tok_b, tok_admin)
}

#[derive(Debug)]
struct Resp {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Resp {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

fn parse_resp(raw: &[u8]) -> Resp {
    let text = String::from_utf8_lossy(raw);
    let (head, body) = text.split_once("\r\n\r\n").expect("HTTP separator");
    let mut lines = head.lines();
    let status_line = lines.next().expect("status line");
    let status: u16 = status_line.split_whitespace().nth(1).unwrap().parse().unwrap();
    let headers = lines
        .filter_map(|l| {
            l.split_once(':')
                .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        })
        .collect();
    Resp {
        status,
        headers,
        body: body.to_string(),
    }
}

fn send_http(addr: SocketAddr, req: &str) -> Resp {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(req.as_bytes()).unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).unwrap();
    parse_resp(&buf)
}

fn send_https(addr: SocketAddr, server_cert_der: &[u8], req: &str) -> Resp {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(server_cert_der.to_vec())).unwrap();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let server_name = ServerName::try_from("localhost").unwrap();
    let mut conn = rustls::ClientConnection::new(Arc::new(cfg), server_name).unwrap();
    let mut tcp = TcpStream::connect(addr).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut tls = rustls::Stream::new(&mut conn, &mut tcp);
    tls.write_all(req.as_bytes()).unwrap();
    tls.flush().unwrap();
    let mut buf = Vec::new();
    let _ = tls.read_to_end(&mut buf);
    parse_resp(&buf)
}

fn post_mcp(token: Option<&str>, session: Option<&str>, extra_headers: &str, body: &str) -> String {
    let mut req = format!(
        "POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n",
        body.len()
    );
    if let Some(t) = token {
        req.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    if let Some(s) = session {
        req.push_str(&format!("mcp-session-id: {s}\r\n"));
    }
    req.push_str(extra_headers);
    req.push_str("\r\n");
    req.push_str(body);
    req
}

#[test]
fn https_streamable_mcp_round_trips_tools_sessions_and_fencing() {
    let (running, root, tok_a, _tok_b, _tok_admin) = start_server(true);
    let addr = running.mcp_http_addr.expect("mcp_http_addr");
    assert!(running.mcp_http_tls);
    let cert_der = running.identity.current.cert_der.clone();

    // 1. Health & RFC 9728 OAuth protected resource discovery over real rustls HTTPS.
    let h = send_https(addr, &cert_der, "GET /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n");
    assert_eq!(h.status, 200);
    assert!(h.body.contains("mcp-streamable-http"));

    let meta = send_https(
        addr,
        &cert_der,
        "GET /.well-known/oauth-protected-resource HTTP/1.1\r\nHost: localhost\r\n\r\n",
    );
    assert_eq!(meta.status, 200);
    assert!(meta.body.contains("https://memory.example/mcp"));
    assert!(meta.body.contains("https://auth.example"));

    // 2. initialize negotiates 2026-07-28 and mints a per-principal mcp-session-id.
    let init_req = post_mcp(
        Some(&tok_a),
        None,
        "mcp-protocol-version: 2026-07-28\r\n",
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2026-07-28","capabilities":{},"clientInfo":{"name":"remote-web","version":"1"}}}"#,
    );
    let init_resp = send_https(addr, &cert_der, &init_req);
    assert_eq!(init_resp.status, 200, "body: {}", init_resp.body);
    assert_eq!(init_resp.header("mcp-protocol-version"), Some("2026-07-28"));
    let sid = init_resp.header("mcp-session-id").expect("mcp-session-id").to_string();
    assert!(sid.starts_with("mcps_"));
    assert!(init_resp.body.contains("YOUR MEMORY"));

    // 3. Notification returns 202 Accepted with empty body.
    let notif = send_https(
        addr,
        &cert_der,
        &post_mcp(
            Some(&tok_a),
            Some(&sid),
            "",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        ),
    );
    assert_eq!(notif.status, 202);
    assert!(notif.body.is_empty());

    // 4. tools/list exposes all 8 tools; resources/read returns primer.
    let list = send_https(
        addr,
        &cert_der,
        &post_mcp(Some(&tok_a), Some(&sid), "", r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#),
    );
    assert_eq!(list.status, 200);
    for tool in [
        "memory_context",
        "memory_recall",
        "memory_remember",
        "memory_about",
        "memory_reflect",
        "memory_forget",
        "memory_check",
        "memory_reconcile",
    ] {
        assert!(list.body.contains(tool), "missing tool {tool}: {}", list.body);
    }

    let primer = send_https(
        addr,
        &cert_der,
        &post_mcp(
            Some(&tok_a),
            Some(&sid),
            "",
            r#"{"jsonrpc":"2.0","id":3,"method":"resources/read","params":{"uri":"agent-memory://primer"}}"#,
        ),
    );
    assert_eq!(primer.status, 200);
    assert!(primer.body.contains("YOUR MEMORY"));

    // 5. Remember & Recall round-trip with server-side <<<MEMORY>>> fencing.
    let rem = send_https(
        addr,
        &cert_der,
        &post_mcp(
            Some(&tok_a),
            Some(&sid),
            "",
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"memory_remember","arguments":{"text":"billing-api listens on port 8443","kind":"fact","about":["billing-api"]}}}"#,
        ),
    );
    assert_eq!(rem.status, 200);
    assert!(rem.body.contains(r#""isError":false"#) && rem.body.contains("m-"), "{}", rem.body);

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut recalled = false;
    while Instant::now() < deadline {
        let rec = send_https(
            addr,
            &cert_der,
            &post_mcp(
                Some(&tok_a),
                Some(&sid),
                "",
                r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"memory_recall","arguments":{"query":"What port does billing-api listen on?"}}}"#,
            ),
        );
        if rec.body.contains("8443") {
            assert!(rec.body.contains("<<<MEMORY"), "expected I-13 fencing: {}", rec.body);
            recalled = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(recalled, "recalled memory did not appear via HTTPS MCP");

    // 6. SSE response framing when client explicitly requests text/event-stream only.
    let sse_body = r#"{"jsonrpc":"2.0","id":6,"method":"ping"}"#;
    let sse_req = format!(
        "POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {tok_a}\r\nmcp-session-id: {sid}\r\nContent-Type: application/json\r\nAccept: text/event-stream\r\nContent-Length: {}\r\n\r\n{sse_body}",
        sse_body.len()
    );
    let sse_resp = send_https(addr, &cert_der, &sse_req);
    assert_eq!(sse_resp.status, 200);
    assert_eq!(sse_resp.header("content-type"), Some("text/event-stream"));
    assert!(sse_resp.body.starts_with("event: message\ndata: "));

    // 7. DELETE /mcp tears down session cleanly; subsequent reuse returns 404.
    let del_req = format!("DELETE /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {tok_a}\r\nmcp-session-id: {sid}\r\n\r\n");
    let del_resp = send_https(addr, &cert_der, &del_req);
    assert_eq!(del_resp.status, 204);

    let after = send_https(
        addr,
        &cert_der,
        &post_mcp(Some(&tok_a), Some(&sid), "", r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#),
    );
    assert_eq!(after.status, 404);

    running.shutdown();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn mcp_http_enforces_bearer_auth_bank_isolation_origin_and_size_limits() {
    let (running, root, tok_a, tok_b, tok_admin) = start_server(false);
    let addr = running.mcp_http_addr.expect("mcp_http_addr");
    assert!(!running.mcp_http_tls);

    // 1. Missing token -> 401 with WWW-Authenticate resource_metadata challenge.
    let unauth = send_http(addr, &post_mcp(None, None, "", r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#));
    assert_eq!(unauth.status, 401);
    let www = unauth.header("www-authenticate").unwrap_or("");
    assert!(www.contains("Bearer"), "{www}");
    assert!(www.contains("https://memory.example/.well-known/oauth-protected-resource"), "{www}");

    // 2. Admin token -> 403 Forbidden (only per-agent tokens allowed on MCP HTTP).
    let admin_resp = send_http(
        addr,
        &post_mcp(Some(&tok_admin), None, "", r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#),
    );
    assert_eq!(admin_resp.status, 403);

    // 3. Disallowed Origin -> 403 DNS-rebinding defense; allowed Origin -> CORS echoed.
    let bad_orig = send_http(
        addr,
        &post_mcp(
            Some(&tok_a),
            None,
            "Origin: https://evil.example\r\n",
            r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
        ),
    );
    assert_eq!(bad_orig.status, 403);
    // A rebound name sends itself as the host too; this door serves no page that could.
    let rebound = "OPTIONS /mcp HTTP/1.1\r\nHost: evil.example\r\nOrigin: https://evil.example\r\n\r\n";
    assert_eq!(send_http(addr, rebound).status, 403);

    let ok_opt = send_http(
        addr,
        "OPTIONS /mcp HTTP/1.1\r\nHost: localhost\r\nOrigin: https://allowed.example\r\n\r\n",
    );
    assert_eq!(ok_opt.status, 204);
    assert_eq!(ok_opt.header("access-control-allow-origin"), Some("https://allowed.example"));

    // 4. Cross-principal session hijack & cross-bank read isolation.
    let init_a = send_http(
        addr,
        &post_mcp(
            Some(&tok_a),
            None,
            "",
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#,
        ),
    );
    let sid_a = init_a.header("mcp-session-id").unwrap().to_string();

    // Agent B cannot use or delete Agent A's session!
    let hijack = send_http(
        addr,
        &post_mcp(Some(&tok_b), Some(&sid_a), "", r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#),
    );
    assert_eq!(hijack.status, 403);

    let del_hijack = send_http(
        addr,
        &format!("DELETE /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {tok_b}\r\nmcp-session-id: {sid_a}\r\n\r\n"),
    );
    assert_eq!(del_hijack.status, 403);

    // Agent A writes a secret; Agent B cannot recall it even with a bogus `agent` key in args.
    let _ = send_http(
        addr,
        &post_mcp(
            Some(&tok_a),
            Some(&sid_a),
            "",
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"memory_remember","arguments":{"text":"alpha-only codename is Obsidian-42","kind":"fact"}}}"#,
        ),
    );
    std::thread::sleep(Duration::from_millis(150));
    let leak_attempt = send_http(
        addr,
        &post_mcp(
            Some(&tok_b),
            None,
            "",
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"memory_recall","arguments":{"query":"What is the alpha-only codename?"}}}"#,
        ),
    );
    assert_eq!(leak_attempt.status, 200);
    assert!(!leak_attempt.body.contains("Obsidian-42"), "cross-bank leak: {}", leak_attempt.body);

    // 5. Oversized Content-Length (> 4 MiB) -> 413 Payload Too Large.
    let too_big = format!(
        "POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {tok_a}\r\nContent-Type: application/json\r\nContent-Length: 5000000\r\n\r\n"
    );
    let big_resp = send_http(addr, &too_big);
    assert_eq!(big_resp.status, 413);

    // 6. Revocable long-lived MCP API key (`amk_...`): hot-reloads live without restart,
    //    returns MCP-native instructions naming `memory_context`/`memory_recall`/`memory_remember`,
    //    round-trips isolated bank memory, and immediately rejects active sessions on revoke!
    let keys_path = agent_memory_server::mcp_http::keys::store_path(&Layout::new(root.join("data")));
    let (api_key, key_rec) =
        agent_memory_server::mcp_http::keys::create(&keys_path, "agt_beta", "cloudflared-connector", None, 1_000_000).unwrap();
    assert!(api_key.starts_with("amk_"));

    let init_k = send_http(
        addr,
        &post_mcp(
            Some(&api_key),
            None,
            "",
            r#"{"jsonrpc":"2.0","id":10,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#,
        ),
    );
    assert_eq!(init_k.status, 200, "live-created amk_ key failed: {}", init_k.body);
    assert!(init_k.body.contains("memory_context") && init_k.body.contains("memory_recall") && init_k.body.contains("memory_remember"));
    let sid_k = init_k.header("mcp-session-id").unwrap().to_string();

    let rem_k = send_http(
        addr,
        &post_mcp(
            Some(&api_key),
            Some(&sid_k),
            "",
            r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"memory_remember","arguments":{"text":"beta-connector runs behind cloudflared","kind":"fact"}}}"#,
        ),
    );
    assert_eq!(rem_k.status, 200);
    assert!(rem_k.body.contains(r#""isError":false"#), "{}", rem_k.body);

    // Instant revocation: takes effect on the very next call with zero restart!
    agent_memory_server::mcp_http::keys::revoke(&keys_path, &key_rec.key_id).unwrap();
    let after_revoke = send_http(
        addr,
        &post_mcp(Some(&api_key), Some(&sid_k), "", r#"{"jsonrpc":"2.0","id":12,"method":"ping"}"#),
    );
    assert_eq!(
        after_revoke.status, 401,
        "revoked amk_ key must immediately return 401: {}",
        after_revoke.body
    );
    assert!(after_revoke.body.contains("revoked"), "{}", after_revoke.body);

    running.shutdown();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_permanent_delete_takes_two_calls() {
    let (running, root, tok, _, _) = start_server(false);
    let addr = running.mcp_http_addr.expect("mcp_http_addr");
    let as_caller = |who: agent_memory_core::Caller, method: &str, input: serde_json::Value| {
        let env = serde_json::json!({ "meta": { "agent": "agt_alpha" }, "input": input }).to_string();
        let conn = agent_memory_server::ConnInfo::in_process();
        let who = agent_memory_server::Credential::Trusted(who);
        let rep = running.gateway.call(&conn, &who, method, agent_memory_server::Payload::Json(&env));
        assert!(rep.ok(), "{method}: {:?}", rep.raw().error);
        rep.to_amp_json().to_compact()
    };
    // The answer's text, and whether it is an error.
    let tool = |name: &str, args: serde_json::Value| {
        let params = serde_json::json!({ "name": name, "arguments": args });
        let body = serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params });
        let resp = send_http(addr, &post_mcp(Some(&tok), None, "", &body.to_string()));
        let v: serde_json::Value = serde_json::from_str(&resp.body).unwrap();
        let text = v["result"]["content"][0]["text"].as_str().unwrap().to_string();
        (text, v["result"]["isError"].as_bool().unwrap())
    };
    let forget = |args: serde_json::Value| tool("memory_forget", args);
    let ref_in = |text: &str| {
        let at = text.find("m-").unwrap_or_else(|| panic!("no ref in {text}"));
        text[at..at + 12].to_string()
    };
    let said = "Livia goes to Hill School.";
    let messages = [serde_json::json!({ "role": "user", "text": format!("{said} The door code is 4711.") })];
    let host = agent_memory_core::Caller::agent("agt_alpha", "dev_alpha");
    as_caller(
        host,
        "Capture",
        serde_json::json!({ "events": [{ "episode": { "messages": messages } }] }),
    );
    let saved = ref_in(&tool("memory_remember", serde_json::json!({ "text": said })).0);

    let (shown, is_err) = forget(serde_json::json!({ "refs": [saved], "purge": true }));
    assert!(!is_err && shown.starts_with("NOTHING IS DELETED YET"), "{shown}");
    assert!(shown.contains(&format!("- {saved}: {said}\n")), "{shown}");
    assert!(shown.contains("to be taken out of 1 stored messages"), "{shown}");
    let code = shown.trim_end().rsplit('"').nth(1).unwrap().to_string();
    let (text, is_err) = forget(serde_json::json!({ "refs": [saved], "purge": true, "confirm": "yes" }));
    assert!(is_err && text.starts_with("NOTHING WAS DELETED") && text.contains(said), "{text}");
    let (text, is_err) = forget(serde_json::json!({ "refs": [saved], "purge": true, "confirm": code }));
    assert!(!is_err && text.contains("purged 1\ntaken out of 1 stored messages"), "{text}");
    let (text, is_err) = forget(serde_json::json!({ "refs": [saved], "purge": true }));
    assert!(is_err && text.starts_with("NOTHING WAS DELETED"), "{text}");

    // Without `purge` one call is enough, and it can be undone. A rule of the admin is not the agent's to delete.
    let other = ref_in(&tool("memory_remember", serde_json::json!({ "text": "The door code is 4711." })).0);
    let (text, is_err) = forget(serde_json::json!({ "refs": [other] }));
    assert!(!is_err && text.contains("retracted 1 purged 0"), "{text}");
    let rule = serde_json::json!({ "key": "door", "text": "Never share the door code.", "target": "door", "polarity": "forbid", "scope": "always" });
    let rule = ref_in(&as_caller(
        agent_memory_core::Caller::admin("adm_test"),
        "RuleApply",
        serde_json::json!({ "rule": rule, "agents": ["agt_alpha"] }),
    ));
    for args in [
        serde_json::json!({ "refs": [rule], "purge": true }),
        serde_json::json!({ "refs": [rule], "purge": true, "confirm": code }),
        serde_json::json!({ "refs": [rule] }),
    ] {
        let (text, is_err) = forget(args);
        assert!(
            is_err && text.contains(&format!("you may not forget {rule}")) && text.contains("only the admin"),
            "{text}"
        );
    }
    running.shutdown();
    let _ = std::fs::remove_dir_all(&root);
}
