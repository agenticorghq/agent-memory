//! The server layer of the harness (fixtures README, `meta.layer: "server"`): the steps go through
//! `agent-memory-server`'s authentication in process, so access tokens, their revocation and their
//! expiry on the virtual clock are tested exactly as the server applies them, and every operation
//! still reaches `Engine::handle`.

use std::sync::Arc;

use agent_memory_core::Caller;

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
