//! The admin management API's operations that are the server's to do (P1a A11, interfaces §8.16,
//! storage §12): `agent delete` today. Kept out of `ops.rs`, which belongs to the access packages.

use agent_memory_core::storage::{AgentState, ArchiveMode};
use agent_memory_core::ApiError;
use agent_memory_proto::v1::*;
use std::time::{Duration, Instant};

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

/// The agent's record when it is active: an archived agent answers `not_found` (storage §12), a
/// detached one `conflict`.
fn active_record(gw: &crate::gateway::Gateway, agent: &str) -> Result<agent_memory_core::storage::StoreRecord, ApiError> {
    crate::admin_export::check_agent(agent)?;
    let rec = gw
        .engine
        .store_manager()
        .record(&agent.to_string())?
        .ok_or_else(|| ApiError::not_found("no such agent").field("agent_id"))?;
    match rec.state {
        AgentState::Active => Ok(rec),
        AgentState::Archived => Err(ApiError::not_found("no such agent").field("agent_id")),
        AgentState::Detached => Err(ApiError::conflict("the agent is detached").field("agent_id")),
    }
}

/// What `AgentShow` says about the agent now (the answer's `agent`).
fn shown(gw: &crate::gateway::Gateway, agent: &str) -> Option<AgentInfo> {
    engine_admin(
        gw,
        "AgentShow",
        RequestMeta::default(),
        &AgentShowInput {
            agent_id: agent.to_string(),
        },
    )
    .ok()
    .and_then(|d| decode::<AgentShowOutput>(&d).ok())
    .and_then(|o| o.agent)
}

/// `agent detach`: drains the agent's lane, checkpoints and closes its file, registry `detached`;
/// answers the directory to copy (storage §12). Nothing else changes: its credentials stay, and
/// `agent attach` of the directory (here or on another server) serves it again.
pub fn agent_detach(gw: &crate::gateway::Gateway, who: &Who, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: AgentDetachInput = decode(input)?;
    let rec = active_record(gw, &inp.agent_id)?;
    // Writes in the lane finish first.
    let until = Instant::now() + Duration::from_secs(5);
    while !gw.engine.lanes().is_idle(&rec.agent) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    let backend = gw.engine.store_manager().backend().clone();
    // The registry flips first (no new handle is handed out), then the open one is closed.
    let path = backend.detach(&rec.id).map_err(|e| ApiError::from(e).field("agent_id"))?;
    gw.engine.store_manager().forget(&rec.agent);
    gw.auth.audit("agent_detached", &who.caller.credential, &rec.agent);
    let path = path.to_string_lossy().into_owned();
    done(
        &AgentDetachOutput { path: path.clone() },
        format!("ok detached {} at {path}\n", rec.agent),
    )
}

/// `agent attach`: takes over the store directory at `path` (a detached store, one in `trash/`, or
/// a copy from another data root) and serves its agent again; credentials revoked by an archive
/// stay revoked (the agent's machines enroll again).
pub fn agent_attach(gw: &crate::gateway::Gateway, who: &Who, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: AgentAttachInput = decode(input)?;
    if let Some(a) = &inp.agent_id {
        crate::admin_export::check_agent(a)?;
    }
    let path = std::path::Path::new(&inp.path);
    if !path.is_absolute() {
        return Err(ApiError::invalid("path", "the directory is an absolute path"));
    }
    let backend = gw.engine.store_manager().backend().clone();
    let rec = backend.attach(path, inp.agent_id.as_ref()).map_err(|e| {
        let e = ApiError::from(e);
        if e.field.is_some() {
            e
        } else {
            e.field("path")
        }
    })?;
    gw.engine.store_manager().forget(&rec.agent);
    gw.auth.audit("agent_attached", &who.caller.credential, &rec.agent);
    let agent = shown(gw, &rec.agent).or(Some(AgentInfo {
        agent_id: rec.agent.clone(),
        display_name: rec.display_name.clone(),
        state: "active".into(),
        ..Default::default()
    }));
    done(&AgentAttachOutput { agent }, format!("ok attached {}\n", rec.agent))
}
