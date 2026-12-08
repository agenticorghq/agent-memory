//! The admin management API's operations that are the server's to do (P1a A11, interfaces §8.16,
//! storage §12): `agent delete` today. Kept out of `ops.rs`, which belongs to the access packages.

use agent_memory_core::storage::{AgentState, ArchiveMode};
use agent_memory_core::ApiError;
use agent_memory_proto::v1::*;

use crate::gateway::Who;
use crate::ops::{decode, done, engine_admin, store_err, Done};
use std::result::Result;

/// `agent delete [--purge]`: archive (drain the agent's lane, close its store, move it to
/// `trash/`, registry `archived`) or purge (files and backups gone, registry row removed), and
/// revoke every credential of the agent: its devices and every token bound to it. An archived agent
/// answers `not_found` to agent-scoped calls (its own credentials are gone, so `unauthenticated`
/// first); `agent show` and `agent list` report `state: archived`.
pub fn agent_delete(gw: &crate::gateway::Gateway, who: &Who, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: AgentDeleteInput = decode(input)?;
    let backend = gw.engine.store_manager().backend().clone();
    let rec = backend
        .registry()
        .store_by_agent(&inp.agent_id)
        .map_err(|e| ApiError::internal(e.message))?
        .ok_or_else(|| ApiError::not_found("no such agent").field("agent_id"))?;
    if rec.state == AgentState::Archived && !inp.purge {
        return Err(ApiError::new(ErrorCode::Conflict, "the agent is already archived").hint("agent delete --purge removes it for good"));
    }
    // What the answer shows: the agent as it was, with its new state.
    let shown = engine_admin(
        gw,
        "AgentShow",
        RequestMeta::default(),
        &AgentShowInput {
            agent_id: inp.agent_id.clone(),
        },
    )
    .ok()
    .and_then(|d| decode::<AgentShowOutput>(&d).ok())
    .and_then(|o| o.agent);
    // Credentials first: from this moment the agent's tokens and devices answer `unauthenticated`.
    let revoked = gw.auth.revoke_agent(&inp.agent_id, &who.caller.credential).map_err(store_err)?;
    // Closing the handle waits for the store's in-flight work; the manager then refuses the agent.
    gw.engine.store_manager().forget(&inp.agent_id);
    let mode = if inp.purge { ArchiveMode::Purge } else { ArchiveMode::Archive };
    backend.archive(&rec.id, mode).map_err(|e| ApiError::internal(e.message))?;
    gw.engine.store_manager().forget(&inp.agent_id);
    let mut agent = shown.unwrap_or(AgentInfo {
        agent_id: rec.agent.clone(),
        display_name: rec.display_name.clone(),
        ..Default::default()
    });
    agent.state = if inp.purge { "purged" } else { "archived" }.into();
    gw.auth.audit(
        if inp.purge { "agent_purged" } else { "agent_archived" },
        &who.caller.credential,
        &inp.agent_id,
    );
    done(
        &AgentDeleteOutput {
            agent: Some(agent),
            credentials_revoked: revoked as u32,
        },
        format!(
            "ok {} {} ({revoked} credentials revoked)\n",
            if inp.purge { "purged" } else { "archived" },
            inp.agent_id
        ),
    )
}
