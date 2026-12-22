//! Who is calling the inspector (access §6.9). A program sends `Authorization: Bearer`. The page
//! never keeps a credential: it trades a pasted one, or the one-time code of `ui login`, for an
//! `HttpOnly` cookie, and the server holds the rest. The credential behind a session is checked
//! again on every request, so revoking it ends the session.
//!
//! An admin token lives five minutes. A session started with one goes on reading for its whole
//! life while the admin key stands, but it writes only as long as the token would have.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use agent_memory_core::{ApiError, Caller};
use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1::{Role, UiLoginOutput};

use crate::auth::{AuthError, Identified};
use crate::gateway::{Credential, Gateway, Who};
use crate::http::{Request, Response};
use crate::mcp_http::keys::{McpKeyStore, MCP_KEY_PREFIX};
use crate::ops::{done, store_err, Done};
use crate::util;

const CODE_TTL_MS: i64 = 60_000;
const IDLE_MS: i64 = 30 * 60_000;
const LIFE_MS: i64 = 8 * 3_600_000;
const MAX_SESSIONS: usize = 256;
/// The same read again within this time is one read: the page reloads, filters and turns pages.
const SAME_READ_MS: i64 = 30 * 60_000;

type Hash = [u8; 32];

/// What a request may do.
pub struct Access {
    pub cred: Credential,
    /// The one bank it is bound to; `None` for an admin.
    pub agent: Option<String>,
    pub credential_id: String,
    pub writes: bool,
    /// The browser session or the token that asks.
    login: Hash,
}

struct Session {
    bearer: String,
    /// The admin key that logged in, when it was an admin.
    admin: Option<String>,
    opened: i64,
    used: i64,
}

#[derive(Default)]
struct State {
    /// Login codes: the admin key that asked and the expiry.
    codes: HashMap<Hash, (String, i64)>,
    sessions: HashMap<Hash, Session>,
    /// When a login's read of a bank was last logged.
    reads: HashMap<(Hash, String, String), i64>,
}

/// The page's logins, held by the gateway and lost with the process.
#[derive(Default)]
pub struct UiSessions {
    state: Mutex<State>,
    /// Where the page is served; set when the inspector starts.
    url: OnceLock<String>,
}

fn hash(secret: &str) -> Hash {
    *blake3::hash(secret.as_bytes()).as_bytes()
}

fn secret() -> String {
    util::base64url(&util::random::<32>())
}

impl UiSessions {
    pub(super) fn set_url(&self, url: String) {
        let _ = self.url.set(url);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn open(&self, bearer: String, admin: Option<String>, now: i64) -> String {
        let id = secret();
        let mut s = self.lock();
        s.sessions.retain(|_, x| x.live(now));
        if s.sessions.len() >= MAX_SESSIONS {
            let oldest = s.sessions.iter().min_by_key(|(_, x)| x.used).map(|(k, _)| *k);
            oldest.and_then(|k| s.sessions.remove(&k));
        }
        let session = Session {
            bearer,
            admin,
            opened: now,
            used: now,
        };
        s.sessions.insert(hash(&id), session);
        id
    }

    /// The credential and admin key of a live session, which is used by this.
    fn find(&self, id: &str, now: i64) -> Option<(String, Option<String>)> {
        let mut s = self.lock();
        let x = s.sessions.get_mut(&hash(id)).filter(|x| x.live(now))?;
        x.used = now;
        Some((x.bearer.clone(), x.admin.clone()))
    }

    fn close(&self, id: &str) {
        self.lock().sessions.remove(&hash(id));
    }

    /// Whether the access log needs a row for this read.
    pub(super) fn new_read(&self, access: &Access, agent: &str, what: &str, now: i64) -> bool {
        let reads = &mut self.lock().reads;
        reads.retain(|_, at| now < *at + SAME_READ_MS);
        let key = (access.login, agent.to_string(), what.to_string());
        let new = !reads.contains_key(&key);
        if new {
            reads.insert(key, now);
        }
        new
    }

    fn redeem(&self, code: &str, now: i64) -> Option<String> {
        let (admin, until) = self.lock().codes.remove(&hash(code))?;
        (now < until).then_some(admin)
    }
}

impl Session {
    fn live(&self, now: i64) -> bool {
        now < self.used + IDLE_MS && now < self.opened + LIFE_MS
    }
}

/// `ui login`: a one-time code in the fragment of the page's address, good for a minute.
pub fn ui_login(gw: &Gateway, who: &Who) -> Result<Option<Done>, ApiError> {
    let Some(base) = gw.ui().url.get() else {
        return Err(ApiError::unsupported("the inspector is off").hint("start the server with [inspect_http] listen set"));
    };
    let (code, now) = (secret(), gw.auth.now());
    let until = now + CODE_TTL_MS;
    let mut s = gw.ui().lock();
    s.codes.retain(|_, (_, until)| now < *until);
    s.codes.insert(hash(&code), (who.caller.credential.clone(), until));
    drop(s);
    let url = format!("{base}/#login={code}");
    let text = format!("{url}\n");
    done(
        &UiLoginOutput {
            url,
            expires_at: Some(ms_timestamp(until)),
        },
        text,
    )
}

fn unauthorized(why: &str) -> Response {
    Response::error(401, "unauthorized", why).with("WWW-Authenticate", "Bearer realm=\"agent-memory\"")
}

fn admin_stands(gw: &Gateway, id: &str) -> bool {
    gw.auth.admin_key(id).is_none_or(|k| !k.revoked)
}

fn check_bearer(gw: &Gateway, keys: &McpKeyStore, token: &str) -> Result<Access, Response> {
    if token.starts_with(MCP_KEY_PREFIX) {
        let key = keys
            .verify(token, gw.auth.now())
            .map_err(|_| unauthorized("the API key is unknown, expired or revoked"))?;
        return Ok(Access {
            cred: Credential::Trusted(Caller::agent(key.agent_id.clone(), key.key_id.clone())),
            agent: Some(key.agent_id),
            credential_id: key.key_id,
            writes: true,
            login: hash(token),
        });
    }
    let p = gw
        .auth
        .check_token(token)
        .map_err(|_| unauthorized("the token is unknown, expired or revoked"))?;
    let agent = match (p.role, p.agent) {
        (Role::Admin, _) => None,
        (Role::Agent, Some(a)) => Some(a),
        _ => return Err(Response::error(403, "forbidden", "the token is bound to no memory bank")),
    };
    Ok(Access {
        cred: Credential::Token(token.to_string()),
        agent,
        credential_id: p.credential_id,
        writes: true,
        login: hash(token),
    })
}

fn bearer(req: &Request) -> Option<&str> {
    let (scheme, token) = req.header("authorization")?.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| token.trim())
}

/// Browsers accept the `__Host-` prefix, which pins the cookie to this host, over TLS only.
fn cookie_name(tls: bool) -> &'static str {
    if tls {
        "__Host-am_session"
    } else {
        "am_session"
    }
}

fn cookie(req: &Request, tls: bool) -> Option<&str> {
    req.header("cookie")?
        .split(';')
        .filter_map(|c| c.trim().split_once('='))
        .find(|(k, _)| *k == cookie_name(tls))
        .map(|(_, v)| v)
}

fn set_cookie(tls: bool, value: &str, max_age_s: i64) -> String {
    let secure = if tls { "; Secure" } else { "" };
    format!(
        "{}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age_s}{secure}",
        cookie_name(tls)
    )
}

impl super::Inspect {
    /// The caller's access, from its bearer credential or its cookie.
    pub(super) fn access(&self, req: &Request) -> Result<Access, Response> {
        let gw = &self.gateway;
        if req.header("authorization").is_some() {
            let token = bearer(req).ok_or_else(|| unauthorized("send Authorization: Bearer <token>"))?;
            return check_bearer(gw, &self.keys, token);
        }
        // The cookie works for the page alone: `SameSite` does not tell ports of one host apart.
        let session = cookie(req, self.tls)
            .filter(|_| req.same_origin())
            .and_then(|id| Some((hash(id), gw.ui().find(id, gw.auth.now())?)));
        let Some((login, (token, admin))) = session else {
            return Err(unauthorized("log in with agent-memoryd ui login, or send a bearer token"));
        };
        let by_token = || check_bearer(gw, &self.keys, &token).map(|a| Access { login, ..a });
        let Some(id) = admin else {
            return by_token();
        };
        match gw.auth.check_token(&token) {
            Ok(_) => by_token(),
            Err(AuthError::Revoked) => Err(unauthorized("the admin credential was revoked")),
            Err(_) if admin_stands(gw, &id) => Ok(Access {
                cred: Credential::Trusted(Caller::admin(id.clone())),
                agent: None,
                credential_id: id,
                writes: false,
                login,
            }),
            Err(_) => Err(unauthorized("the admin key was revoked")),
        }
    }

    /// Trades a login code or a bearer credential for a cookie session.
    pub(super) fn login(&self, req: &Request, code: Option<&str>, source: &str) -> Result<Response, Response> {
        let gw = &self.gateway;
        if !req.same_origin() {
            return Err(Response::error(403, "origin_not_allowed", "only the inspector's own page logs in"));
        }
        let now = gw.auth.now();
        let token = match code {
            Some(code) => {
                let admin = gw
                    .ui()
                    .redeem(code, now)
                    .filter(|id| admin_stands(gw, id))
                    .ok_or_else(|| unauthorized("the login code is used or expired; run agent-memoryd ui login again"))?;
                let who = Identified {
                    credential_id: admin,
                    agent: None,
                    role: Role::Admin,
                    protection: 0,
                };
                gw.auth.issue_for(&who).map_err(|e| super::api::refusal(&store_err(e)))?.token
            }
            None => bearer(req)
                .ok_or_else(|| unauthorized("send a login code or a bearer credential"))?
                .to_string(),
        };
        let access = check_bearer(gw, &self.keys, &token)?;
        let admin = access.agent.is_none().then(|| access.credential_id.clone());
        let id = gw.ui().open(token, admin, now);
        self.audit("ui_login", &access, access.agent.as_deref(), source, "");
        Ok(self.whoami(&access).with("Set-Cookie", set_cookie(self.tls, &id, LIFE_MS / 1000)))
    }

    pub(super) fn logout(&self, req: &Request, source: &str) -> Result<Response, Response> {
        let access = self.access(req)?;
        if let Some(id) = cookie(req, self.tls) {
            self.gateway.ui().close(id);
        }
        self.audit("ui_logout", &access, access.agent.as_deref(), source, "");
        Ok(Response::empty(204).with("Set-Cookie", set_cookie(self.tls, "", 0)))
    }
}
