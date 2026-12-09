//! C3: epochs and quarantine (recall §12). `epoch bump {label, stack?}` (admin) starts a new epoch
//! for the agent: in one transaction every `active` or `probation` lesson of an older epoch (whose
//! `stack` starts with `stack`, when one is given) becomes `suspect`. Rules, facts, events,
//! observations and preferences are never touched; a core memory whose lesson becomes suspect is
//! named in the `epoch_bumped` event for review. Suspect lessons rank at 0.7 and render under
//! SUSPECT; one full-weight helpful rating, a `used` ref of a successful trajectory or `revise
//! restore` returns them to `active` in the current epoch.
//!
//! The current epoch is the store's `epoch` meta value (1 before any bump); each bump's label and
//! stack are kept in its `epoch_bumped` event.

use agent_memory_proto::v1::{EpochBumpInput, EpochBumpOutput, EventKind};
use prost::Message;

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{check_len, decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::{Kind, Status};
use crate::runtime::lanes::Priority;
use crate::storage::{ExportTable, MemRid, MemoryChange, NewEvent, ReadTxn, StoreError};

/// The `store_meta` key of the current epoch.
pub const EPOCH_KEY: &str = "epoch";
/// Memories read per page while bumping.
const PAGE: u32 = 2_000;

/// The agent's current epoch (1 before the first bump).
pub fn current(txn: &dyn ReadTxn) -> Result<u32, StoreError> {
    Ok(txn.meta_value(EPOCH_KEY)?.and_then(|v| v.parse().ok()).unwrap_or(1))
}

pub fn bump_handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: EpochBumpInput = decode_input(input)?;
    ctx.set_input(&input);
    check_len("label", &input.label, 1, 128)?;
    let stack = input.stack.clone().filter(|s| !s.is_empty());
    if let Some(s) = &stack {
        check_len("stack", s, 1, 128)?;
    }
    let label = input.label.clone();
    let now = ctx.now;
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        let epoch = current(txn)? + 1;
        let mut suspected: Vec<MemRid> = Vec::new();
        let mut affected = Vec::new();
        let mut after = 0;
        loop {
            let rids = txn.export_rids(ExportTable::Memory, after, PAGE)?;
            let Some(&last) = rids.last() else { break };
            after = last;
            let rids: Vec<MemRid> = rids.into_iter().map(MemRid).collect();
            for m in txn.memories(&rids)? {
                let older = m.epoch < epoch;
                let live = matches!(m.status, Status::Active | Status::Probation);
                let in_stack = match (&stack, &m.stack) {
                    (None, _) => true,
                    (Some(p), Some(s)) => s.starts_with(p.as_str()),
                    (Some(_), None) => false,
                };
                if m.kind() == Kind::Lesson && older && live && in_stack {
                    suspected.push(m.rid);
                    affected.push(m.id.hyphenated());
                }
            }
        }
        let changes: Vec<MemoryChange> = suspected
            .iter()
            .map(|rid| MemoryChange {
                rid: *rid,
                status: Some((Status::Suspect, None, None)),
                ..Default::default()
            })
            .collect();
        for chunk in changes.chunks(500) {
            txn.update_memories(chunk)?;
        }
        // Core memories whose lesson is now suspect: named for review, never changed.
        let review: Vec<String> = txn
            .core_memories(&[
                crate::model::identity::CoreStatus::Active,
                crate::model::identity::CoreStatus::Probation,
            ])?
            .into_iter()
            .filter(|c| suspected.contains(&c.memory))
            .map(|c| c.r#ref)
            .collect();
        txn.set_meta_value(EPOCH_KEY, &epoch.to_string())?;
        let mut data = vec![
            ("epoch".into(), epoch.to_string()),
            ("label".into(), label.clone()),
            ("suspected".into(), suspected.len().to_string()),
        ];
        if let Some(s) = &stack {
            data.push(("stack".into(), s.clone()));
        }
        if !review.is_empty() {
            data.push(("review".into(), review.join(",")));
        }
        txn.append_events(&[NewEvent {
            at: now,
            kind: EventKind::EpochBumped as i32,
            subject: format!("epoch:{epoch}"),
            session: None,
            data,
        }])?;
        Ok(Done {
            data: EpochBumpOutput {
                epoch,
                suspected: suspected.len() as u32,
            }
            .encode_to_vec(),
            affected,
        })
    })?;
    Ok(applied.output(revision))
}
