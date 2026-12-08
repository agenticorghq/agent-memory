//! The server layer without sockets: the bench and the harness run S10 through the server's own
//! authentication in process (tokens, their revocation and their expiry on the injected clock),
//! and every other operation through `Engine::handle`, exactly as a connection would.

use std::sync::Arc;

use agent_memory_core::ports::Clock;
use agent_memory_core::{Caller, Engine, Reply};

use crate::auth::Auth;
use crate::gateway::{ConnInfo, Credential, Gateway, Payload, ServerInfo};

/// A gateway over an engine, with its own credential state on the engine's clock.
pub struct Layer {
    gateway: Gateway,
    conn: ConnInfo,
}

impl Layer {
    pub fn new(engine: Arc<Engine>, clock: Arc<dyn Clock>) -> Layer {
        let server_id = "srv_inproc".to_string();
        let auth = Arc::new(Auth::ephemeral(clock, server_id.clone()));
        let info = ServerInfo {
            server_id,
            urls: vec!["unix:default".into()],
            pins: vec![],
            single_user: true,
            name: format!("agent-memoryd/{}", env!("CARGO_PKG_VERSION")),
        };
        Layer {
            gateway: Gateway::new(engine, auth, info),
            conn: ConnInfo::in_process(),
        }
    }

    /// One call with AMP-JSON text: with a token, or as a caller the harness vouches for.
    pub fn call(&self, token: Option<&str>, caller: &Caller, method: &str, json: &str) -> Reply {
        let cred = match token {
            Some(t) => Credential::Token(t.to_string()),
            None => Credential::Trusted(caller.clone()),
        };
        self.gateway.call(&self.conn, &cred, method, Payload::Json(json))
    }

    pub fn gateway(&self) -> &Gateway {
        &self.gateway
    }
}
