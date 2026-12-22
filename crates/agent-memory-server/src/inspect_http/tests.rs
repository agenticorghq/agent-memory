//! What time and revocation do to a browser session. The routes are tested against a live server
//! in `tests/inspect_http.rs`.

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::{Engine, EngineConfig};
use agent_memory_proto::v1::Role;
use serde_json::{json, Value};

use super::*;
use crate::auth::{Auth, Identified};
use crate::gateway::{ConnInfo, Credential, Payload};
use crate::ServerInfo;

const MIN: i64 = 60_000;

struct Page {
    door: Inspect,
    clock: Arc<VirtualClock>,
    cookie: String,
}

impl Page {
    fn new() -> Page {
        let clock = Arc::new(VirtualClock::new(1_772_355_600_000));
        let auth = Arc::new(Auth::ephemeral(clock.clone(), "srv_test"));
        let store = Arc::new(agent_memory_store_memory::MemoryBackend::new());
        let engine = Engine::open(EngineConfig::default(), store, clock.clone(), Arc::new(SeqIds::new(7)));
        let info = ServerInfo {
            server_id: "srv_test".into(),
            urls: vec![],
            pins: vec![],
            name: "t".into(),
        };
        let gateway = Arc::new(Gateway::new(Arc::new(engine), auth, info));
        gateway.ui().set_url("http://127.0.0.1:8444".into());
        let door = Inspect {
            gateway,
            keys: McpKeyStore::open(std::env::temp_dir().join("am-inspect-no-keys.json")),
            assets: None,
            tls: false,
        };
        let cookie = String::new();
        Page { door, clock, cookie }
    }

    fn send(&self, path: &str, header: (&str, &str), body: Option<Value>) -> Response {
        let mut headers = vec![("host".to_string(), "127.0.0.1:8444".to_string())];
        headers.push((header.0.into(), header.1.into()));
        headers.push(("content-type".into(), "application/json".into()));
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let req = Request {
            method: if body.is_some() { "POST" } else { "GET" }.into(),
            path: format!("/api/inspect/{path}"),
            query: query.into(),
            headers,
            body: body.map(|b| b.to_string().into_bytes()).unwrap_or_default(),
        };
        self.door.respond(&req, "test")
    }

    fn login(&mut self, header: (&str, &str), body: Value) -> u16 {
        let r = self.send("login", header, Some(body));
        if let Some((_, v)) = r.headers.iter().find(|(k, _)| *k == "Set-Cookie") {
            self.cookie = v.split(';').next().unwrap().to_string();
        }
        r.status
    }

    /// `(status, may write)` of the session.
    fn session(&self) -> (u16, bool) {
        let r = self.send("session", ("cookie", &self.cookie), None);
        let v: Value = serde_json::from_slice(&r.body).unwrap();
        (r.status, v["writes"] == true)
    }

    fn token(&self) -> crate::auth::Issued {
        let who = Identified {
            credential_id: "adm_test".into(),
            agent: None,
            role: Role::Admin,
            protection: 0,
        };
        self.door.gateway.auth.issue_for(&who).unwrap()
    }
}

#[test]
fn an_admin_session_writes_for_five_minutes_and_reads_until_idle_or_old() {
    let mut p = Page::new();
    let bearer = format!("Bearer {}", p.token().token);
    assert_eq!(p.login(("authorization", &bearer), json!({})), 200);
    assert_eq!(p.session(), (200, true));
    p.clock.advance(5 * MIN).unwrap();
    assert_eq!(p.session(), (200, false), "the page reads on after its token expires");
    let forget = json!({"action": "forget", "ref": "m-0123456789", "confirm": "m-0123456789"});
    let r = p.send("agents/agt_a/actions", ("cookie", &p.cookie), Some(forget));
    assert_eq!(r.status, 403);
    assert!(String::from_utf8_lossy(&r.body).contains("login_expired_for_writes"));

    p.clock.advance(30 * MIN).unwrap();
    assert_eq!(p.session().0, 401, "idle for half an hour");

    let bearer = format!("Bearer {}", p.token().token);
    p.login(("authorization", &bearer), json!({}));
    for _ in 0..23 {
        p.clock.advance(20 * MIN).unwrap();
        assert_eq!(p.session().0, 200);
    }
    p.clock.advance(20 * MIN).unwrap();
    assert_eq!(p.session().0, 401, "eight hours at most, however busy");
}

#[test]
fn a_revoked_credential_ends_its_session_and_a_code_dies_in_a_minute() {
    let mut p = Page::new();
    let issued = p.token();
    p.login(("authorization", &format!("Bearer {}", issued.token)), json!({}));
    assert_eq!(p.session().0, 200);
    p.door.gateway.auth.revoke_token(&issued.token_id, "test").unwrap();
    assert_eq!(p.session().0, 401);

    let code = |p: &Page| {
        let admin = Credential::Trusted(agent_memory_core::Caller::admin("adm_test"));
        let r = p.door.gateway.call(&ConnInfo::in_process(), &admin, "UiLogin", Payload::Json("{}"));
        let url = r.to_amp_json().to_value()["data"]["url"].as_str().unwrap().to_string();
        url.split_once("#login=").unwrap().1.to_string()
    };
    let (late, fresh) = (code(&p), ("origin", "http://127.0.0.1:8444"));
    p.clock.advance(MIN).unwrap();
    assert_eq!(p.login(fresh, json!({"code": late})), 401);
    let now = code(&p);
    assert_eq!(p.login(fresh, json!({"code": now})), 200);
    assert_eq!(p.session(), (200, true));
}

#[test]
fn listing_the_banks_is_logged_and_refreshing_the_numbers_is_not() {
    let mut p = Page::new();
    p.login(("authorization", &format!("Bearer {}", p.token().token)), json!({}));
    let rows = |p: &Page| {
        let log = p.door.gateway.auth.registry().auth_log(0, 1000).unwrap();
        let listed = log.iter().filter(|r| r.event == "admin_op" && r.detail.contains("agent list"));
        listed.map(|r| r.credential_id.clone().unwrap()).collect::<Vec<_>>()
    };
    let overview = |p: &Page, query: &str| assert_eq!(p.send(&format!("overview?{query}"), ("cookie", &p.cookie), None).status, 200);
    overview(&p, "since=1h");
    assert_eq!(rows(&p), ["adm_test"]);
    overview(&p, "since=1h&banks=0");
    assert_eq!(rows(&p).len(), 1, "a refresh reads no list");

    p.clock.advance(5 * MIN).unwrap();
    overview(&p, "since=1h&banks=0");
    assert_eq!(rows(&p).len(), 1);
    overview(&p, "since=1h");
    assert_eq!(rows(&p), ["adm_test", "adm_test"], "logged after the admin token expires too");
}

#[test]
fn a_read_is_logged_once_for_each_login_and_half_hour() {
    let mut p = Page::new();
    let admin = Credential::Trusted(agent_memory_core::Caller::admin("adm_test"));
    let create = json!({"input": {"agent_id": "agt_a", "display_name": "A"}}).to_string();
    let r = p
        .door
        .gateway
        .call(&ConnInfo::in_process(), &admin, "AgentCreate", Payload::Json(&create));
    assert!(r.ok());
    let login = |p: &mut Page| p.login(("authorization", &format!("Bearer {}", p.token().token)), json!({}));
    let read = |p: &Page, part: &str| {
        assert_eq!(p.send(&format!("agents/agt_a/{part}"), ("cookie", &p.cookie), None).status, 200);
        let log = p.door.gateway.auth.registry().auth_log(0, 1000).unwrap();
        log.iter().filter(|r| r.event == "ui_read").count()
    };
    login(&mut p);
    assert_eq!((read(&p, "memories"), read(&p, "memories?status=all")), (1, 1));
    assert_eq!((read(&p, "graph"), read(&p, "graph")), (2, 2));
    p.clock.advance(29 * MIN).unwrap();
    assert_eq!(read(&p, "memories"), 2, "the same read, past the admin token's life");
    p.clock.advance(MIN).unwrap();
    assert_eq!(read(&p, "memories"), 3);
    login(&mut p);
    assert_eq!(read(&p, "memories"), 4, "another login is another reader");
}
