//! `revise` (interfaces §7, ingestion §14): supersede (old `valid_to = at`, new `valid_from = at`),
//! retract or restore a memory the caller's trust allows.

use agent_memory_proto::v1::{EventKind, ReviseAction, ReviseInput, ReviseOutput};
use prost::Message;

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{check_len, decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::{RetiredReason, Status};
use crate::model::memory::Origin;
use crate::model::parse_ref;
use crate::pipeline::shorten;
use crate::runtime::lanes::Priority;
use crate::storage::{MemoryChange, NewEvent};

use super::intake;

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: ReviseInput = decode_input(input)?;
    ctx.set_input(&input);
    check_len("reason", &input.reason, 0, 200)?;
    if parse_ref(&input.r#ref).is_none() {
        return Err(ApiError::invalid("ref", "not a memory ref or id"));
    }
    let action = ReviseAction::try_from(input.action)
        .ok()
        .filter(|a| *a != ReviseAction::Unspecified);
    let action = action.ok_or_else(|| ApiError::invalid("action", "supersede, retract or restore"))?;
    let (trust, now, r) = (ctx.grant.trust, ctx.now, input.r#ref.clone());
    let prepared = match action {
        ReviseAction::Supersede => {
            let replacement = input
                .replacement
                .as_ref()
                .ok_or_else(|| ApiError::invalid("replacement", "supersede needs a replacement"))?;
            if replacement.replaces.is_some() {
                return Err(ApiError::invalid(
                    "replacement.replaces",
                    "revise names the superseded memory in ref",
                ));
            }
            let at = input.at.as_ref().map(agent_memory_proto::time::timestamp_ms).unwrap_or(now);
            let mut p = intake::prepare(ctx, replacement, Origin::Remember, Some(at), "replacement.")?;
            p.replaces = Some((r.clone(), "ref".into()));
            Some(p)
        }
        _ => None,
    };
    let redactions = prepared.as_ref().map_or(0, |p| p.redactions);
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        let old = intake::resolve(txn, &r, "ref")?;
        let id = old.id.hyphenated();
        let mut affected = vec![id.clone()];
        let out = match (action, prepared) {
            (ReviseAction::Supersede, Some(p)) => {
                let (written, _, _) = intake::apply(txn, p, now)?;
                let status = txn.memories(&[old.rid])?.first().map(|m| m.status).unwrap_or(old.status);
                ReviseOutput {
                    replacement: Some(written),
                    status: status.to_wire(),
                }
            }
            (ReviseAction::Retract | ReviseAction::Restore, _) => {
                if !trust.may_supersede(old.trust) {
                    return Err(ApiError::forbidden("a writer cannot revise a memory of higher trust").field("ref"));
                }
                if old.is_rule() {
                    return Err(ApiError::invalid("ref", "a rule changes only through rule add and rule retract"));
                }
                let to = if action == ReviseAction::Retract {
                    (Status::Retired, Some(RetiredReason::Retracted), Some(now))
                } else if old.status == Status::Retired
                    && matches!(old.retired_reason, Some(RetiredReason::Retracted | RetiredReason::Evicted))
                {
                    // C2: restoring an evicted memory starts its utility again from the prior.
                    if old.retired_reason == Some(RetiredReason::Evicted) {
                        txn.put_utility(old.rid, &crate::model::utility::Utility::default())?;
                    }
                    (Status::Active, None, None)
                } else if old.status == Status::Suspect {
                    // C3: restoring a suspect lesson re-stamps it with the current epoch.
                    let epoch = crate::write::epochs::current(txn)?;
                    txn.update_memories(&[MemoryChange {
                        rid: old.rid,
                        epoch: Some(epoch),
                        ..Default::default()
                    }])?;
                    (Status::Active, None, None)
                } else if old.status == Status::Retired {
                    return Err(ApiError::conflict("only a retracted, evicted or suspect memory can be restored").field("ref"));
                } else {
                    (old.status, old.retired_reason, old.retired_at)
                };
                if action == ReviseAction::Retract && old.status != Status::Retired {
                    let rests = shorten::rests(txn, old.rid)?;
                    affected.extend(rests.iter().map(|m| m.id.hyphenated()));
                    let active = rests.iter().filter(|m| m.status == Status::Active);
                    let changes = active.map(|m| MemoryChange {
                        rid: m.rid,
                        status: Some(to),
                        ..Default::default()
                    });
                    txn.update_memories(&changes.collect::<Vec<_>>())?;
                    affected.extend(shorten::undo(txn, std::slice::from_ref(&old), now)?);
                }
                if to.0 != old.status {
                    txn.update_memories(&[MemoryChange {
                        rid: old.rid,
                        status: Some(to),
                        ..Default::default()
                    }])?;
                    let data = vec![("from".into(), old.status.word().into()), ("to".into(), to.0.word().into())];
                    txn.append_events(&[NewEvent {
                        at: now,
                        kind: EventKind::StatusChanged as i32,
                        subject: format!("m:{id}"),
                        session: None,
                        data,
                    }])?;
                    if action == ReviseAction::Restore && old.status == Status::Retired {
                        affected.extend(shorten::redo(txn, &old, old.retired_at, now)?);
                    }
                }
                ReviseOutput {
                    replacement: None,
                    status: to.0.to_wire(),
                }
            }
            _ => return Err(ApiError::internal("revise without a prepared replacement")),
        };
        Ok(Done {
            data: out.encode_to_vec(),
            affected,
        })
    })?;
    let mut out = applied.output(revision);
    let o = ReviseOutput::decode(out.data.as_slice()).unwrap_or_default();
    out.text = Some(match o.replacement {
        Some(w) => format!("ok {}\n", w.r#ref),
        None => "ok\n".into(),
    });
    out.note_redactions(redactions);
    Ok(out)
}
