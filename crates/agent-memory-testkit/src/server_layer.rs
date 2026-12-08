//! The server layer of the harness (fixtures README, `meta.layer: "server"`): the steps go through
//! `agent-memory-server`'s authentication in process, so access tokens, their revocation and their
//! expiry on the virtual clock are tested exactly as the server applies them, and every operation
//! still reaches `Engine::handle`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use agent_memory_core::{Caller, CallerRole};

use crate::runner::{Cred, ServerCall, ServerFactory};

/// The factory the runner uses for traces of layer `server`.
pub fn factory() -> ServerFactory {
    Arc::new(|engine, clock| {
        let layer = agent_memory_server::inproc::Layer::new(engine, clock);
        let call: ServerCall = Arc::new(move |cred, method, json| match cred {
            Cred::Token(t) => layer.call(Some(t), &Caller::anonymous(), method, json),
            Cred::Caller(c) => layer.call(None, c, method, json),
        });
        call
    })
}

/// The factory of `RunOptions::server` (P1a A13): every trace, whatever its own layer, goes
/// through the server's authentication. An agent caller is given a real access token issued by the
/// server's credential service (kept per agent, long-lived on the virtual clock, re-issued when
/// the server refuses it), so each agent call is authenticated, role-checked and audited as a
/// connection's call would be; an admin caller is the one the harness vouches for (admin tokens
/// need a key proof, which the server's own access and admin-key tests cover over real sockets).
pub fn forced_factory() -> ServerFactory {
    Arc::new(|engine, clock| {
        let layer = Arc::new(agent_memory_server::inproc::Layer::new(engine, clock));
        let tokens: Arc<Mutex<HashMap<String, String>>> = Arc::new(Mutex::new(HashMap::new()));
        let call: ServerCall = Arc::new(move |cred, method, json| match cred {
            Cred::Token(t) => layer.call(Some(t), &Caller::anonymous(), method, json),
            Cred::Caller(c) => match (&c.role, &c.agent) {
                (CallerRole::Agent, Some(agent)) => agent_call(&layer, &tokens, c, agent, method, json),
                _ => layer.call(None, c, method, json),
            },
        });
        call
    })
}

/// 100 days: the traces advance the virtual clock by months at most, and a refused token is
/// re-issued anyway.
const TOKEN_TTL_S: u32 = 8_640_000;

fn agent_call(
    layer: &agent_memory_server::inproc::Layer,
    tokens: &Mutex<HashMap<String, String>>,
    caller: &Caller,
    agent: &str,
    method: &str,
    json: &str,
) -> agent_memory_core::Reply {
    let issue = || {
        layer
            .gateway()
            .auth
            .issue_to_agent(agent, TOKEN_TTL_S, "testkit", "adm_testkit")
            .ok()
            .map(|i| i.token)
    };
    let held = tokens.lock().unwrap().get(agent).cloned();
    let Some(token) = held.or_else(issue) else {
        return layer.call(None, caller, method, json);
    };
    tokens.lock().unwrap().insert(agent.to_string(), token.clone());
    let reply = layer.call(Some(&token), &Caller::anonymous(), method, json);
    if reply.code == Some(agent_memory_core::proto::v1::ErrorCode::Unauthenticated) {
        // Expired, or revoked with its agent: a fresh token, and if the server will not issue one
        // the call is the engine's to judge.
        if let Some(t) = issue() {
            tokens.lock().unwrap().insert(agent.to_string(), t.clone());
            return layer.call(Some(&t), &Caller::anonymous(), method, json);
        }
        return layer.call(None, caller, method, json);
    }
    reply
}
