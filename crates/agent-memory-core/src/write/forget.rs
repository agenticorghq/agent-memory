//! `forget` (interfaces §8.6): retract (default) or purge memories by ref; the trust rule holds
//! (a writer cannot remove a memory of higher trust; an agent cannot forget an admin rule).
//! `subject` retracts or purges every memory whose subject is the entity (a claim about it).
//! `agent_wide` needs an admin and purges all of the agent's content: memories, episodes and their
//! messages, entities but the self node, notes, watchpoints and jobs (tombstones keep the ids of
//! forgotten memories). `person` is P1b. `source` (C4a) retracts or purges the memories anchored
//! to a document, within the writer's trust; the source row stays.

use agent_memory_proto::v1::{forget_input::Target, EventKind, ForgetInput, ForgetOutput};
use prost::Message;

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{check_len, decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::{RetiredReason, Status, Trust};
use crate::model::query::{MemoryFilter, TimeSel};
use crate::read::entities::{ambiguous, resolve as resolve_entity, Resolved};
use crate::runtime::lanes::Priority;
use crate::sanitize::for_render;
use crate::storage::{MemoryChange, MentionOrder, NewEvent, Tombstone, WriteTxn};

use super::intake::resolve;

/// The most refs one call forgets.
pub const MAX_REFS: usize = 100;

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: ForgetInput = decode_input(input)?;
    ctx.set_input(&input);
    check_len("reason", &input.reason, 0, 200)?;
    let (trust, now, purge, reason) = (ctx.grant.trust, ctx.now, input.purge, input.reason.clone());
    let all_content = matches!(input.target, Some(Target::AgentWide(true)));
    let mut subject: Option<String> = None;
    let mut source: Option<String> = None;
    let refs = match input.target {
        None => {
            return Err(ApiError::invalid(
                "refs",
                "forget needs a target: refs, subject, person, source or agent_wide",
            ))
        }
        Some(Target::Refs(list)) => {
            if list.refs.is_empty() || list.refs.len() > MAX_REFS {
                return Err(ApiError::invalid("refs.refs", "1 to 100 refs"));
            }
            Some(list.refs)
        }
        Some(Target::AgentWide(true)) => {
            if !ctx.is_admin() {
                return Err(ApiError::forbidden("forget --agent-wide needs the admin").field("agent_wide"));
            }
            None
        }
        Some(Target::AgentWide(false)) => return Err(ApiError::invalid("agent_wide", "agent_wide must be true when given")),
        Some(Target::Subject(s)) => {
            check_len("subject", s.trim(), 1, 200)?;
            subject = Some(s);
            None
        }
        Some(Target::Person(p)) => return crate::forget_person::request(ctx, p, &reason),
        Some(Target::Source(s)) => {
            check_len("source", s.trim(), 1, crate::model::source::URI_MAX)?;
            source = Some(s);
            None
        }
    };
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        let (out, affected) = match (refs, &subject, &source) {
            (Some(refs), _, _) => forget_refs(txn, &refs, trust, purge, &reason, now)?,
            (None, Some(name), _) => forget_subject(txn, name, trust, purge, &reason, now)?,
            (None, None, Some(s)) => forget_source(txn, s, trust, purge, &reason, now)?,
            (None, None, None) => purge_all(txn, &reason, now)?,
        };
        Ok(Done {
            data: out.encode_to_vec(),
            affected,
        })
    })?;
    if all_content {
        // The resident vector index and the query-vector cache still hold the purged rows.
        if let Ok(agent) = ctx.agent().cloned() {
            ctx.engine.codes.forget(&agent);
            if let Ok(mut c) = ctx.engine.query_vectors.lock() {
                c.forget(&agent);
            }
        }
    }
    let mut out = applied.output(revision);
    let o = ForgetOutput::decode(out.data.as_slice()).unwrap_or_default();
    out.text = Some(format!("ok retracted {} purged {}\n", o.retracted, o.purged));
    Ok(out)
}

fn forget_refs(
    txn: &mut dyn WriteTxn,
    refs: &[String],
    trust: Trust,
    purge: bool,
    reason: &str,
    now: i64,
) -> Result<(ForgetOutput, Vec<String>), ApiError> {
    let mut out = ForgetOutput::default();
    let mut affected = Vec::new();
    for (i, r) in refs.iter().enumerate() {
        let field = format!("refs.refs[{i}]");
        let m = resolve(txn, r, &field)?;
        if !trust.may_supersede(m.trust) {
            let what = if m.is_rule() {
                "an admin rule is retracted only by the admin"
            } else {
                "a writer cannot forget a memory of higher trust"
            };
            return Err(ApiError::forbidden(what).field(field));
        }
        act(txn, &m, purge, reason, now, &mut out, &mut affected)?;
    }
    Ok((out, affected))
}

/// Retracts (or purges) one memory the caller may touch, with its event.
fn act(
    txn: &mut dyn WriteTxn,
    m: &crate::storage::Memory,
    purge: bool,
    reason: &str,
    now: i64,
    out: &mut ForgetOutput,
    affected: &mut Vec<String>,
) -> Result<(), ApiError> {
    let subject = format!("m:{}", m.id.hyphenated());
    affected.push(m.id.hyphenated());
    if purge {
        out.purged += txn.delete_memories(
            &[m.rid],
            &Tombstone {
                kind: "memory",
                deleted_at: now,
                reason: reason.to_string(),
            },
        )? as u32;
        txn.append_events(&[NewEvent {
            at: now,
            kind: EventKind::Forgotten as i32,
            subject,
            session: None,
            data: vec![],
        }])?;
    } else if m.status != Status::Retired {
        txn.update_memories(&[MemoryChange {
            rid: m.rid,
            status: Some((Status::Retired, Some(RetiredReason::Retracted), Some(now))),
            ..Default::default()
        }])?;
        let data = vec![
            ("from".into(), m.status.word().into()),
            ("to".into(), "retired".into()),
            ("reason".into(), "retracted".into()),
        ];
        txn.append_events(&[NewEvent {
            at: now,
            kind: EventKind::StatusChanged as i32,
            subject,
            session: None,
            data,
        }])?;
        out.retracted += 1;
    }
    Ok(())
}

/// Every memory whose subject is the entity: retracted or purged, within the writer's trust.
fn forget_subject(
    txn: &mut dyn WriteTxn,
    name: &str,
    trust: Trust,
    purge: bool,
    reason: &str,
    now: i64,
) -> Result<(ForgetOutput, Vec<String>), ApiError> {
    let node = match resolve_entity(&*txn, name)? {
        Resolved::One(n, _) => *n,
        Resolved::Ambiguous(ns) => return Err(ambiguous(&*txn, name, &ns, "subject", now)?),
        Resolved::NotFound => {
            return Err(ApiError::not_found(format!("no entity \"{}\" in this memory", for_render(name))).field("subject"))
        }
    };
    let page = txn.mentions_of(node.rid, MentionOrder::Recent, &any_status(now), u32::MAX)?;
    let mut rids: Vec<_> = page
        .items
        .iter()
        .filter(|m| m.role == agent_memory_proto::v1::MentionRole::Subject as i32)
        .map(|m| m.memory)
        .collect();
    rids.sort();
    rids.dedup();
    let mut out = ForgetOutput::default();
    let mut affected = Vec::new();
    for m in txn.memories(&rids)? {
        if m.subject_rid != Some(node.rid) || !trust.may_supersede(m.trust) {
            continue;
        }
        act(txn, &m, purge, reason, now, &mut out, &mut affected)?;
    }
    Ok((out, affected))
}

/// Every memory anchored to the source: retracted or purged, within the writer's trust.
fn forget_source(
    txn: &mut dyn WriteTxn,
    name: &str,
    trust: Trust,
    purge: bool,
    reason: &str,
    now: i64,
) -> Result<(ForgetOutput, Vec<String>), ApiError> {
    let src = crate::write::sources::resolve(&*txn, name, "source")?;
    let page = txn.mentions_of(src.node, MentionOrder::Recent, &any_status(now), u32::MAX)?;
    let mut rids: Vec<_> = page
        .items
        .iter()
        .filter(|m| m.role == agent_memory_proto::v1::MentionRole::Source as i32)
        .map(|m| m.memory)
        .collect();
    rids.sort();
    rids.dedup();
    let mut out = ForgetOutput::default();
    let mut affected = Vec::new();
    for m in txn.memories(&rids)? {
        if m.source.as_ref().map(|s| s.source) != Some(src.rid) || !trust.may_supersede(m.trust) {
            continue;
        }
        act(txn, &m, purge, reason, now, &mut out, &mut affected)?;
    }
    Ok((out, affected))
}

/// Every status, at any time: what `forget` by subject or source reaches.
fn any_status(now: i64) -> MemoryFilter {
    let mut filter = MemoryFilter::current(now);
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
    filter
}

fn purge_all(txn: &mut dyn WriteTxn, reason: &str, now: i64) -> Result<(ForgetOutput, Vec<String>), ApiError> {
    let purged = txn.purge_all_content(now, reason)?;
    txn.append_events(&[NewEvent {
        at: now,
        kind: EventKind::Forgotten as i32,
        subject: "agent".into(),
        session: None,
        data: vec![("memories".into(), purged.to_string())],
    }])?;
    let out = ForgetOutput {
        purged: purged as u32,
        ..Default::default()
    };
    Ok((out, vec!["agent_wide".into()]))
}
