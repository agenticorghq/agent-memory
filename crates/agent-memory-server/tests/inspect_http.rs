//! The inspector's door against a live server: who may call it, every endpoint's round trip, the
//! page's login and files, and that looking changes nothing.
#![forbid(unsafe_code)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use agent_memory_proto::v1::Role;
use agent_memory_server::auth::Identified;
use agent_memory_server::config_file::FileConfig;
use agent_memory_server::http::HttpConfig;
use agent_memory_server::init::{self, InitOptions};
use agent_memory_server::mcp_http::keys;
use agent_memory_server::{BackendChoice, ConnInfo, Credential, InspectHttpConfig, Layout, Payload, Running, ServeConfig, Settings};
use serde_json::{json, Value};

const A: &str = "agt_alpha";
const B: &str = "agt_beta";

/// Distils the captured turn into one fact, as the background curator does.
const CURATOR: &str = r#"#!/bin/sh
case "$(cat)" in
  *"port to 9443"*) echo '{"actions":[{"action":"add","kind":"fact","text":"The billing-api listens on port 9443.","about":["billing-api"]}]}' ;;
  *) echo '{"actions":[]}' ;;
esac
"#;

struct Fx {
    root: PathBuf,
    running: Option<Running>,
    addr: SocketAddr,
    admin: String,
    /// An `amk_` key of each bank.
    key: [String; 2],
}

impl Drop for Fx {
    fn drop(&mut self) {
        if let Some(r) = self.running.take() {
            r.shutdown();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct Resp {
    status: u16,
    head: String,
    body: String,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("{e}: {} {}", self.status, self.body))
    }
}

/// `(status, body)` of a call that must answer `status`.
fn expect(r: Resp, status: u16) -> Value {
    assert_eq!(r.status, status, "{}", r.body);
    r.json()
}

fn wait<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "no {what} within 15 s");
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn start(name: &str) -> Fx {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("am-inspect-{name}-{}-{nanos}", std::process::id()));
    let page = root.join("page/assets");
    std::fs::create_dir_all(&page).unwrap();
    std::fs::write(root.join("page/index.html"), "<!doctype html><title>page</title>").unwrap();
    std::fs::write(page.join("app-1a2b.js"), "export {}").unwrap();
    std::fs::write(root.join("secret.txt"), "outside the page").unwrap();
    std::os::unix::fs::symlink(root.join("secret.txt"), root.join("page/leak.txt")).unwrap();
    let script = root.join("curator.sh");
    std::fs::write(&script, CURATOR).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();

    let layout = Layout::new(root.join("data"));
    let settings = Settings {
        tls_listen: "127.0.0.1:0".into(),
        socket: None,
    };
    init::run(InitOptions::new(layout.clone(), settings)).unwrap();
    let config = format!(
        "[dogfood]\nlog = true\n[curator]\nmode = \"command\"\ncommand = [\"{}\"]\n",
        script.display()
    );
    let mut cfg = ServeConfig::new(layout.clone());
    cfg.file = FileConfig::from_text(&config, "test").unwrap();
    cfg.backend = BackendChoice::Sqlite;
    cfg.unix_socket = Some(None);
    cfg.tls_listen = Some(None);
    cfg.rate_limits = Some(None);
    cfg.inspect_http = Some(InspectHttpConfig {
        http: HttpConfig {
            tls: false,
            ..HttpConfig::new("127.0.0.1:0".parse().unwrap())
        },
        static_dir: Some(root.join("page")),
        public_url: None,
    });
    let running = agent_memory_server::start(cfg).unwrap();
    let who = Identified {
        credential_id: "adm_test".into(),
        agent: None,
        role: Role::Admin,
        protection: 0,
    };
    let admin = running.gateway.auth.issue_for(&who).unwrap().token;
    let now = running.gateway.engine.now();
    let key = [A, B].map(|id| {
        op_as(
            &running,
            agent_memory_core::Caller::admin("adm_test"),
            "AgentCreate",
            "",
            json!({"agent_id": id, "display_name": format!("Bank of {id}")}),
        );
        keys::create(&keys::store_path(&layout), id, "test", None, now).unwrap().0
    });
    Fx {
        addr: running.inspect_http_addr().unwrap(),
        root,
        running: Some(running),
        admin,
        key,
    }
}

fn op_as(running: &Running, caller: agent_memory_core::Caller, method: &str, agent: &str, input: Value) -> Value {
    let meta = json!({"agent": agent, "session": {"id": "ses_1", "kind": "thread", "title": "Port move"}});
    let request = json!({"meta": if agent.is_empty() { json!({}) } else { meta }, "input": input}).to_string();
    let r = running.gateway.call(
        &ConnInfo::in_process(),
        &Credential::Trusted(caller),
        method,
        Payload::Json(&request),
    );
    assert!(r.ok(), "{method}: {:?}", r.raw().error);
    r.to_amp_json().to_value()["data"].take()
}

impl Fx {
    fn running(&self) -> &Running {
        self.running.as_ref().unwrap()
    }

    /// An operation of the first bank's own agent.
    fn agent(&self, method: &str, input: Value) -> Value {
        op_as(self.running(), agent_memory_core::Caller::agent(A, "dev_a"), method, A, input)
    }

    fn remember(&self, text: &str, triple: [&str; 3], replaces: Option<&str>) -> String {
        let [subject, predicate, object] = triple;
        let mut input = json!({"text": text, "triple": {"subject": subject, "predicate": predicate, "object": object}});
        if let Some(r) = replaces {
            input["replaces"] = json!(r);
        }
        self.agent("Remember", input)["written"][0]["ref"].as_str().unwrap().to_string()
    }

    fn send(&self, method: &str, path: &str, headers: &str, body: &str) -> Resp {
        let mut s = TcpStream::connect(self.addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\n{headers}\r\n{body}",
            self.addr,
            body.len()
        );
        s.write_all(request.as_bytes()).unwrap();
        let mut raw = String::new();
        s.read_to_string(&mut raw).unwrap();
        let (head, body) = raw.split_once("\r\n\r\n").unwrap();
        Resp {
            status: head.split(' ').nth(1).unwrap().parse().unwrap(),
            head: head.to_string(),
            body: body.to_string(),
        }
    }

    fn get(&self, token: &str, path: &str) -> Resp {
        self.send(
            "GET",
            &format!("/api/inspect/{path}"),
            &format!("Authorization: Bearer {token}\r\n"),
            "",
        )
    }

    fn post(&self, token: &str, path: &str, body: Value) -> Resp {
        let headers = format!("Authorization: Bearer {token}\r\nContent-Type: application/json\r\n");
        self.send("POST", &format!("/api/inspect/{path}"), &headers, &body.to_string())
    }
}

fn refs(rows: &Value) -> Vec<&str> {
    rows.as_array().unwrap().iter().map(|m| m["ref"].as_str().unwrap()).collect()
}

#[test]
fn plaintext_beyond_loopback_never_starts() {
    let file = |listen: &str, more: &str| {
        let text = format!("[inspect_http]\nlisten = \"{listen}\"\n{more}");
        InspectHttpConfig::from_file(&FileConfig::from_text(&text, "test").unwrap())
    };
    assert!(file("off", "").unwrap().is_none());
    assert!(
        InspectHttpConfig::from_file(&FileConfig::default()).unwrap().is_none(),
        "off by default"
    );
    let e = file("0.0.0.0:8444", "tls = false\n").unwrap_err();
    assert!(e.contains("only permitted on loopback"), "{e}");
    assert!(
        file("0.0.0.0:8444", "tls_cert = \"/c.pem\"\n").is_err(),
        "a certificate needs its key"
    );
    assert!(file("127.0.0.1:8444", "tls = false\n").unwrap().is_some());
    assert!(
        file("0.0.0.0:8444", "").unwrap().unwrap().http.tls,
        "a network address presents TLS unless told otherwise"
    );
}

#[test]
fn each_credential_sees_its_own_bank_and_nothing_else() {
    let f = start("auth");
    for bad in [
        "",
        "Authorization: Bearer amk_wrong\r\n",
        "Authorization: Basic x\r\n",
        "Cookie: am_session=x\r\n",
    ] {
        for path in ["overview", "session", "agents/agt_alpha/memories", "agents/agt_alpha/graph"] {
            let r = f.send("GET", &format!("/api/inspect/{path}"), bad, "");
            assert_eq!(r.status, 401, "{path} with {bad:?}: {}", r.body);
        }
    }
    let [key, _] = &f.key;
    for other in [B, "agt_nobody"] {
        for path in ["memories", "graph", "memories/m-0123456789/trace", "entities/n-0123456789"] {
            let r = f.get(key, &format!("agents/{other}/{path}"));
            assert_eq!(expect(r, 403)["message"], "this credential is bound to another memory bank");
        }
        expect(f.post(key, &format!("agents/{other}/recall"), json!({"query": "port"})), 403);
        expect(
            f.post(
                key,
                &format!("agents/{other}/actions"),
                json!({"action": "pin", "ref": "m-0123456789"}),
            ),
            403,
        );
        expect(f.get(key, &format!("overview?agent={other}")), 403);
    }
    let banks = |r: Resp| -> Vec<String> {
        let v = expect(r, 200);
        v["banks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["agent_id"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(banks(f.get(key, "overview")), [A], "no fleet listing for an agent's key");
    assert_eq!(banks(f.get(&f.admin, "overview")), [A, B]);
    expect(f.get(&f.admin, "agents/agt_nobody/memories"), 404);

    // Another site's page is refused before its credential is looked at; a local one is not.
    let auth = format!("Authorization: Bearer {key}\r\n");
    let from = |origin: &str| f.send("GET", "/api/inspect/session", &format!("{auth}Origin: {origin}\r\n"), "");
    assert_eq!(from("http://127.0.0.1.evil.example").status, 403);
    let dev = from("http://localhost:5173");
    assert!(dev.status == 200 && dev.head.contains("Access-Control-Allow-Origin: http://localhost:5173"));

    let layout = Layout::new(f.root.join("data"));
    let path = keys::store_path(&layout);
    let id = keys::list(&path, Some(A)).unwrap()[0].key_id.clone();
    keys::revoke(&path, &id).unwrap();
    expect(f.get(key, "session"), 401);
}

#[test]
fn a_bank_is_inspected_end_to_end() {
    let f = start("e2e");
    let [key, _] = &f.key;
    let old = f.remember("Checkout runs on Heroku.", ["Checkout", "RUNS_ON", "Heroku"], None);
    let new = f.remember("Checkout runs on Kubernetes.", ["Checkout", "RUNS_ON", "Kubernetes"], Some(&old));
    f.agent(
        "Capture",
        json!({"events": [{"episode": {"messages": [
            {"role": "user", "text": "Please move the billing-api port to 9443."},
            {"role": "assistant", "text": "Done, billing-api now listens on 9443."}]}}]}),
    );

    // Memories: filters, history and the thread each was learned in.
    let list = |query: &str| expect(f.get(key, &format!("agents/{A}/memories?{query}")), 200);
    let learned = wait("distilled fact", || {
        let v = list("q=9443&kind=fact");
        (v["total"] == 1).then(|| v["memories"][0].clone())
    });
    let past = list("status=superseded");
    assert_eq!(refs(&past["memories"]), [&old]);
    assert_eq!(past["memories"][0]["superseded_by"][0]["ref"], json!(new));
    let current = list("q=Checkout");
    assert_eq!(refs(&current["memories"]), [&new]);
    let m = &current["memories"][0];
    assert_eq!(
        (&m["kind"], &m["status"], &m["trust"]),
        (&json!("fact"), &json!("active"), &json!("agent"))
    );
    assert_eq!(
        (&m["session"]["kind"], &m["session"]["title"]),
        (&json!("thread"), &json!("Port move"))
    );
    assert!(m["valid_from"].is_string() && m["recorded_at"].is_string() && m["valid_to"].is_null());
    let page = list("status=all&limit=1");
    let next = page["next_cursor"].as_str().unwrap();
    assert_ne!(
        refs(&page["memories"]),
        refs(&list(&format!("status=all&limit=1&cursor={next}"))["memories"])
    );
    for bad in ["status=odd", "kind=odd", "as_of=yesterday", "limit=0", "limit=9999", "cursor=9"] {
        expect(f.get(key, &format!("agents/{A}/memories?{bad}")), 400);
    }

    // Graph and dossier.
    let graph = wait("linked graph", || {
        let g = expect(f.get(key, &format!("agents/{A}/graph")), 200);
        g["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["type"] == "relates_to")
            .then_some(g)
    });
    let node = |name: &str| {
        let nodes = graph["nodes"].as_array().unwrap();
        nodes
            .iter()
            .find(|n| n["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {graph}"))
            .clone()
    };
    let checkout = node("Checkout");
    assert_eq!(checkout["memory_count"], 1);
    let edge = graph["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["type"] == "relates_to")
        .unwrap();
    assert_eq!((&edge["from"], &edge["to"]), (&checkout["ref"], &node("Kubernetes")["ref"]));
    assert_eq!((&edge["label"], &edge["memory"]), (&json!("RUNS_ON"), &json!(new)));
    let dossier = expect(
        f.get(key, &format!("agents/{A}/entities/{}", checkout["ref"].as_str().unwrap())),
        200,
    );
    assert_eq!(dossier["entity"]["name"], "Checkout");

    // Trace: the turns a fact was learned from, and a belief's versions.
    let trace = expect(
        f.get(key, &format!("agents/{A}/memories/{}/trace", learned["ref"].as_str().unwrap())),
        200,
    );
    let turn = &trace["episodes"][0]["messages"][0];
    assert_eq!(
        (&turn["role"], turn["text"].as_str().unwrap().contains("9443")),
        (&json!("user"), true)
    );
    assert_eq!(trace["sessions"][0]["title"], "Port move");
    let trace = expect(f.get(key, &format!("agents/{A}/memories/{new}/trace")), 200);
    assert_eq!(refs(&trace["chain"]), [&old, &new]);
    assert_eq!(trace["memory"]["supersedes"][0]["ref"], json!(old));
    expect(f.get(key, &format!("agents/{A}/memories/m-0123456789/trace")), 404);

    // Recall, now and as of a time before either was known to be true.
    let recall = |body: Value| f.post(key, &format!("agents/{A}/recall"), body);
    let r = expect(recall(json!({"query": "What does Checkout run on?", "k": 5})), 200);
    assert!(refs(&r["memories"]).contains(&new.as_str()) && !refs(&r["memories"]).contains(&old.as_str()));
    assert!(
        r["elapsed_ms"].as_f64().unwrap() > 0.0 && r["answer_status"].is_string() != (r["warnings"] == json!(["answer_unchecked"])),
        "{r}"
    );
    assert!(r["memories"][0]["score"].is_number() && r["degraded"].is_array());
    let r = expect(
        recall(json!({"query": "What does Checkout run on?", "as_of": "2020-01-01T00:00:00Z"})),
        200,
    );
    assert_eq!((&r["memories"], &r["abstain_reason"]), (&json!([]), &Value::Null));
    expect(recall(json!({"query": 7})), 400);
    let r = expect(
        f.post(&f.admin, &format!("agents/{A}/recall"), json!({"query": "zebra quartz"})),
        200,
    );
    assert_eq!(r["answer_status"], "abstain");
    assert!(r["abstain_reason"].is_string(), "the operator is told why: {r}");

    // An admin's reads are logged once each, by ref and without a word of the memory or question.
    for path in [
        "entities/Checkout",
        &format!("memories/{new}/trace"),
        "memories?q=Checkout",
        "memories?q=Heroku",
    ] {
        expect(f.get(&f.admin, &format!("agents/{A}/{path}")), 200);
    }
    expect(f.get(&f.admin, &format!("agents/{A}/memories/m-0123456789/trace")), 404);
    let log = f.running().gateway.auth.registry().auth_log(0, 1000).unwrap();
    let reads: Vec<_> = log.iter().filter(|r| r.event == "ui_read").collect();
    assert!(reads
        .iter()
        .all(|r| r.agent_id.as_deref() == Some(A) && r.credential_id.as_deref() == Some("adm_test")));
    let entity = format!("entity {}", checkout["ref"].as_str().unwrap());
    let read: Vec<Value> = reads.iter().map(|r| serde_json::from_str(&r.detail).unwrap()).collect();
    let read: Vec<&str> = read.iter().map(|d| d["detail"].as_str().unwrap()).collect();
    assert_eq!(read, ["recall", &entity, &format!("memory {new}"), "memories"]);

    // Actions, and the audit row of each.
    let act = |body: Value| f.post(key, &format!("agents/{A}/actions"), body);
    expect(act(json!({"action": "pin", "ref": new})), 200);
    assert_eq!(list("q=Kubernetes")["memories"][0]["pinned"], true);
    expect(act(json!({"action": "unpin", "ref": new})), 200);
    assert_eq!(list("q=Kubernetes")["memories"][0]["pinned"], false);
    expect(act(json!({"action": "reflect", "ref": new, "verdict": "irrelevant"})), 200);
    assert_eq!(list("q=Kubernetes")["memories"][0]["feedback"][0]["verdict"], "irrelevant");
    expect(act(json!({"action": "reflect", "ref": new, "verdict": "wrong"})), 400);
    expect(act(json!({"action": "erase", "ref": new})), 400);
    assert_eq!(expect(act(json!({"action": "forget", "ref": new})), 400)["field"], "confirm");
    expect(act(json!({"action": "forget", "ref": new, "confirm": new})), 200);
    assert_eq!(list("q=Kubernetes")["total"], 0);
    let log = f.running().gateway.auth.registry().auth_log(0, 1000).unwrap();
    let done: Vec<&str> = log
        .iter()
        .filter(|r| r.event == "ui_action")
        .map(|r| r.detail.trim_start_matches("{\"detail\":\"").split(' ').next().unwrap())
        .collect();
    assert_eq!(done, ["pin", "unpin", "reflect", "forget"]);

    // The overview counts what is there, and none of the reading above counts as use.
    let v = expect(f.get(&f.admin, "overview?since=24h"), 200);
    let bank = &v["banks"][0];
    assert_eq!(bank["display_name"], "Bank of agt_alpha");
    let n = |k: &str| bank["counts"][k].as_u64().unwrap();
    assert_eq!((n("superseded"), n("retired"), n("episodes"), n("conflicts")), (1, 1, 1, 0));
    assert_eq!((&v["usage"]["recalls"], &v["usage"]["remembers"]), (&json!(0), &json!(2)));
    let verbs = v["status"]["metrics"]["verbs"].as_array().unwrap();
    assert!(verbs.iter().all(|x| x["verb"] != "Recall" && x["verb"] != "Get"), "{verbs:?}");
    assert!(v["models"]["verifier"].is_string() && v["status"]["metrics"]["curator"]["process_rss_bytes"].is_number());
    f.agent("Recall", json!({"query": "billing-api port"}));
    let v = expect(f.get(key, "overview?since=1h"), 200);
    assert_eq!(v["usage"]["recalls"], 1, "the agent's own recall counts");
    expect(f.get(key, "overview?since=soon"), 400);
}

#[test]
fn the_page_is_served_and_logs_in_without_keeping_a_credential() {
    let f = start("page");
    let file = |path: &str| f.send("GET", path, "", "");
    for page in ["/", "/index.html", "/memories", "/graph/agt_alpha"] {
        let r = file(page);
        assert!(r.status == 200 && r.body.contains("<title>page"), "{page}: {}", r.body);
        assert!(r.head.contains("frame-ancestors 'none'"), "{}", r.head);
    }
    assert!(file("/assets/app-1a2b.js").head.contains("text/javascript"));
    for outside in [
        "/../secret.txt",
        "/%2e%2e/secret.txt",
        "/assets/..%2f..%2fsecret.txt",
        "/leak.txt",
        "/none.js",
        "/%zz",
    ] {
        let r = file(outside);
        assert!(r.status == 404 && !r.body.contains("outside the page"), "{outside}: {}", r.body);
    }
    assert_eq!(file("/api/other").status, 404);

    // `ui login` prints an address whose one-time code opens a session.
    let out = op_as(f.running(), agent_memory_core::Caller::admin("adm_test"), "UiLogin", "", json!({}));
    let url = out["url"].as_str().unwrap();
    let (base, code) = url.split_once("/#login=").unwrap();
    assert_eq!(base, format!("http://{}", f.addr));
    let json_type = "Content-Type: application/json\r\n";
    let login = |headers: &str, body: Value| f.send("POST", "/api/inspect/login", &format!("{json_type}{headers}"), &body.to_string());
    let from = |origin: &str| format!("Origin: {origin}\r\n");
    assert_eq!(
        login(&from("http://localhost:5173"), json!({"code": code})).status,
        403,
        "another page cannot use the code"
    );
    let r = login(&from(base), json!({"code": code}));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!((&r.json()["role"], &r.json()["writes"]), (&json!("admin"), &json!(true)));
    let cookie = r.head.lines().find_map(|l| l.strip_prefix("Set-Cookie: ")).unwrap().to_string();
    assert!(cookie.contains("; HttpOnly; SameSite=Strict"), "{cookie}");
    let cookie = format!("Cookie: {}\r\n", cookie.split(';').next().unwrap());
    assert_eq!(login(&from(base), json!({"code": code})).status, 401, "a code works once");

    // The cookie answers this page alone, and ends with the logout.
    let session = |more: &str| f.send("GET", "/api/inspect/session", &format!("{cookie}{more}"), "").status;
    assert_eq!(session(""), 200);
    assert_eq!(session(&from("http://localhost:5173")), 401);
    assert_eq!(session("Sec-Fetch-Site: same-site\r\n"), 401);
    let logout = f.send("POST", "/api/inspect/logout", &format!("{cookie}{json_type}{}", from(base)), "{}");
    assert_eq!(logout.status, 204);
    assert_eq!(session(""), 401);

    // An agent's own key logs in to its own bank.
    let r = login(&format!("Authorization: Bearer {}\r\n", f.key[1]), json!({}));
    assert_eq!(r.json()["agent_id"], json!(B));
}
