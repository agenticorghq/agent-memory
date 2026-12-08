//! `agent create`, `agent list`, `agent show` (interfaces §8.16, storage §12): admin only.
//! Creating an agent creates its store, registers it and writes its self node.

use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1::{
    AgentCreateInput, AgentCreateOutput, AgentIdentity, AgentInfo, AgentListInput, AgentListOutput, AgentShowInput, AgentShowOutput,
    ServerRef,
};

use crate::dispatch::{check_len, decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::{Status, Trust};
use crate::model::query::{MemoryFilter, MemoryQuery, TimeSel};
use crate::model::{short_ref, RefKind};
use crate::ports::Uuid;
use crate::runtime::lanes::Priority;
use crate::storage::*;
use crate::text::name_key;

/// Agents per `agent list` page.
pub const PAGE: u32 = 100;
/// The agent identity file's schema (access §3).
pub const IDENTITY_SCHEMA: &str = "agent-memory/agent-identity/1";

const CROCKFORD: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// `agt_<ulid>`: the time-ordered default agent id (storage §2.3).
pub fn default_agent_id(id: &Uuid) -> String {
    let v = u128::from_be_bytes(id.0);
    let s: String = (0..26).map(|i| CROCKFORD[((v >> (125 - 5 * i)) & 31) as usize] as char).collect();
    format!("agt_{s}")
}

fn check_agent_id(id: &str) -> Result<(), ApiError> {
    check_len("agent_id", id, 1, 128)?;
    if id.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(ApiError::invalid("agent_id", "an agent id has no whitespace or control characters"));
    }
    Ok(())
}

fn info(ctx: &Ctx, rec: &StoreRecord) -> Result<AgentInfo, ApiError> {
    let mut memories = 0;
    if rec.state == AgentState::Active {
        // Through the store manager: one handle per store, never a second open beside it.
        let Some((_, store)) = ctx.engine.stores.active(&rec.agent)? else {
            return Ok(AgentInfo {
                agent_id: rec.agent.clone(),
                display_name: rec.display_name.clone(),
                state: rec.state.word().into(),
                layout: rec.layout.clone(),
                memories: 0,
                devices: 0,
                last_used_at: rec.last_used_at.map(ms_timestamp),
            });
        };
        let mut filter = MemoryFilter::current(ctx.now);
        filter.at = TimeSel::Any;
        filter.statuses = [
            Status::Proposed,
            Status::Staged,
            Status::Active,
            Status::Probation,
            Status::Suspect,
            Status::Retired,
        ]
        .into_iter()
        .collect();
        memories = store
            .read()?
            .count(&MemoryQuery::new(filter), GroupBy::None)?
            .iter()
            .map(|(_, n)| n)
            .sum();
    }
    Ok(AgentInfo {
        agent_id: rec.agent.clone(),
        display_name: rec.display_name.clone(),
        state: rec.state.word().into(),
        layout: rec.layout.clone(),
        memories,
        devices: 0,
        last_used_at: rec.last_used_at.map(ms_timestamp),
    })
}

// Decided in round 13 (was a SPEC note of E0): idempotency (interfaces §3.1) is keyed per (credential, agent store) in the store's
// `ops_log`; `agent create` has no store yet, so E0 does not replay it (a repeat answers `conflict`).
pub fn create(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: AgentCreateInput = decode_input(input)?;
    check_len("display_name", input.display_name.trim(), 1, 128)?;
    let now = ctx.now;
    let agent = match &input.agent_id {
        Some(a) => {
            check_agent_id(a)?;
            a.clone()
        }
        None => default_agent_id(&ctx.engine.ids.uuid_v7(now)),
    };
    if let Some(h) = &input.handle {
        check_len("handle", h, 1, 64)?;
        if !h.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
            return Err(ApiError::invalid("handle", "a handle is lower case letters, digits and -"));
        }
    }
    for (k, v) in &input.settings {
        check_len(&format!("settings.{k}"), v, 0, 1024)?;
    }
    // Decided in round 13 (was a SPEC note of E0): interfaces §8.16 does not say what creating an existing agent answers; E0 answers
    // `conflict` (a precondition failed) and changes nothing.
    if ctx.engine.stores.record(&agent)?.is_some() {
        return Err(ApiError::conflict("an agent with this id exists").field("agent_id"));
    }
    if ctx.meta.dry_run {
        let rec = StoreRecord {
            id: agent.clone(),
            agent: agent.clone(),
            display_name: input.display_name.clone(),
            state: AgentState::Active,
            layout: String::new(),
            created_at: now,
            last_used_at: None,
        };
        let mut out = Output::new(&AgentCreateOutput {
            agent: Some(info_of(&rec)),
            identity: None,
        });
        out.status = Some(agent_memory_proto::v1::ResponseStatus::DryRun);
        return Ok(out);
    }
    let spec = NewStore {
        store_id: ctx.engine.ids.uuid_v7(now).hyphenated(),
        agent: agent.clone(),
        display_name: input.display_name.trim().to_string(),
        settings: input.settings.clone().into_iter().collect(),
        created_at: now,
    };
    ctx.engine.stores.backend().create(&spec)?;
    let (rec, store) = ctx
        .engine
        .stores
        .active(&agent)?
        .ok_or_else(|| ApiError::internal("the new store did not open"))?;
    // The self node (storage §2.3): kind agent, named `self`, the display name an alias (FX-18).
    let self_id = ctx.engine.ids.uuid_v7(now);
    let display = spec.display_name.clone();
    let self_node = Node {
        rid: NodeRid(0),
        id: self_id,
        r#ref: short_ref(RefKind::Node, &self_id),
        name: "self".into(),
        name_key: name_key("self"),
        disambig: String::new(),
        kind: "agent".into(),
        is_self: true,
        aliases: vec![display],
        identities: vec![],
        summary: None,
        trust: Trust::Admin,
        created_at: now,
        updated_at: now,
    };
    ctx.engine.lanes.submit(&agent, store, Priority::Ack, move |txn| {
        txn.put_nodes(&[self_node])?;
        Ok(())
    })?;
    let identity = input.handle.as_ref().map(|h| AgentIdentity {
        schema: IDENTITY_SCHEMA.into(),
        handle: h.clone(),
        agent_id: agent.clone(),
        display_name: rec.display_name.clone(),
        server: Some(ServerRef {
            id: ctx.engine.cfg.server_id.clone(),
            urls: vec![],
            tls_pins: vec![],
        }),
        created_at: Some(ms_timestamp(now)),
    });
    let out = AgentCreateOutput {
        agent: Some(info(ctx, &rec)?),
        identity,
    };
    let mut o = Output::new(&out);
    o.text = Some(format!("ok {agent}\n"));
    Ok(o)
}

fn info_of(rec: &StoreRecord) -> AgentInfo {
    AgentInfo {
        agent_id: rec.agent.clone(),
        display_name: rec.display_name.clone(),
        state: rec.state.word().into(),
        layout: rec.layout.clone(),
        memories: 0,
        devices: 0,
        last_used_at: None,
    }
}

pub fn list(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: AgentListInput = decode_input(input)?;
    let after = input.cursor.clone();
    let page = ctx.engine.stores.backend().registry().stores(after.as_ref(), PAGE + 1)?;
    let more = page.len() > PAGE as usize;
    let mut agents = Vec::new();
    for rec in page.iter().take(PAGE as usize) {
        agents.push(info(ctx, rec)?);
    }
    let next_cursor = more.then(|| agents.last().map(|a| a.agent_id.clone())).flatten();
    let text = agents
        .iter()
        .map(|a| format!("{} {} ({})\n", a.agent_id, crate::sanitize::for_render(&a.display_name), a.state))
        .collect();
    let mut out = Output::new(&AgentListOutput {
        agents,
        next_cursor: next_cursor.clone(),
    });
    out.next_cursor = next_cursor;
    out.text = Some(text);
    Ok(out)
}

pub fn show(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: AgentShowInput = decode_input(input)?;
    check_len("agent_id", &input.agent_id, 1, 128)?;
    let rec = ctx
        .engine
        .stores
        .record(&input.agent_id)?
        .ok_or_else(|| ApiError::not_found("no such agent").field("agent_id"))?;
    let agent = info(ctx, &rec)?;
    let text = format!(
        "{} {} ({}), {} memories\n",
        agent.agent_id,
        crate::sanitize::for_render(&agent.display_name),
        agent.state,
        agent.memories
    );
    let mut out = Output::new(&AgentShowOutput {
        agent: Some(agent),
        devices: vec![],
    });
    out.text = Some(text);
    Ok(out)
}
