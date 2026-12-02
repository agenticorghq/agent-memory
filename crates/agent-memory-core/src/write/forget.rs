//! `forget` (interfaces §8.6): retract (default) or purge memories by ref; the trust rule holds
//! (a writer cannot remove a memory of higher trust; an agent cannot forget an admin rule).
//! `agent_wide` needs an admin. `subject` needs the link stage (E1), `person` P1b, `source` P2.

use agent_memory_proto::v1::{forget_input::Target, EventKind, ForgetInput, ForgetOutput};
use prost::Message;

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{check_len, decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::{RetiredReason, Status, Trust};
use crate::model::query::{MemoryFilter, MemoryQuery, TimeSel};
use crate::runtime::lanes::Priority;
use crate::storage::{MemoryChange, NewEvent, Tombstone, WriteTxn};

use super::intake::resolve;

/// The most refs one call forgets.
pub const MAX_REFS: usize = 100;

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: ForgetInput = decode_input(input)?;
    ctx.set_input(&input);
    check_len("reason", &input.reason, 0, 200)?;
    let (trust, now, purge, reason) = (ctx.grant.trust, ctx.now, input.purge, input.reason.clone());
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
        Some(Target::Subject(_)) => {
            return Err(
                ApiError::unsupported("forget --subject resolves the subject entity, which needs the link stage (E1)").field("subject"),
            )
        }
        Some(Target::Person(_)) => return Err(ApiError::unsupported("forget --person (pseudonymisation) arrives in P1b").field("person")),
        Some(Target::Source(_)) => return Err(ApiError::unsupported("forget --source needs document projections (P2)").field("source")),
    };
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        let (out, affected) = match refs {
            Some(refs) => forget_refs(txn, &refs, trust, purge, &reason, now)?,
            None => purge_all(txn, &reason, now)?,
        };
        Ok(Done {
            data: out.encode_to_vec(),
            affected,
        })
    })?;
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
    }
    Ok((out, affected))
}

fn purge_all(txn: &mut dyn WriteTxn, reason: &str, now: i64) -> Result<(ForgetOutput, Vec<String>), ApiError> {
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
    let mut q = MemoryQuery::new(filter);
    q.limit = u32::MAX;
    let all = txn.query(&q)?.items;
    let rids: Vec<_> = all.iter().map(|m| m.rid).collect();
    let purged = txn.delete_memories(
        &rids,
        &Tombstone {
            kind: "memory",
            deleted_at: now,
            reason: reason.to_string(),
        },
    )?;
    let out = ForgetOutput {
        purged: purged as u32,
        ..Default::default()
    };
    Ok((out, vec!["agent_wide".into()]))
}
