//! C2: trajectories and staging (ingestion §13, interfaces §8.14). Lessons and preferences written
//! under a trajectory are `staged`: visible to reads that carry the same trajectory, invisible to
//! others. `trajectory resolve {trajectory, verdict, used?, note?}` makes them `active` on
//! `success` or `partial` and `retired(aborted)` otherwise, gives the trajectory's memories an
//! outcome signal, and rates the `used` refs (a use event, and utility evidence on `success` or
//! `failure`). A trajectory resolves once; what it writes afterwards is active at once. The hourly
//! purge aborts staged items of trajectories idle for [`STAGING_TTL`].

use agent_memory_proto::v1::{EventKind, Outcome, TrajectoryResolveInput, TrajectoryResolveOutput};
use prost::Message;

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{check_len, decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::activation::Use;
use crate::model::enums::{RetiredReason, Status};
use crate::model::memory::Memory;
use crate::model::utility;
use crate::pipeline::decay;
use crate::runtime::lanes::Priority;
use crate::storage::{MemRid, MemoryChange, Millis, NewEvent, ReadTxn, SignalWrite, StoreError, WriteTxn};
use crate::write::feedback::MAX_REFS;
use crate::write::intake::resolve;

/// Staged items of a trajectory with no write for this long are aborted by the purge.
pub const STAGING_TTL: Millis = 24 * 3_600_000;
/// The most staged memories one resolution or one purge pass handles.
const LIMIT: u32 = 10_000;

fn key(trajectory: &str) -> String {
    format!("trajectory:{trajectory}")
}

/// The verdict a resolved trajectory was given, if it was resolved.
pub(crate) fn resolved(txn: &dyn ReadTxn, trajectory: &str) -> Result<Option<String>, StoreError> {
    txn.meta_value(&key(trajectory))
}

/// The status a new memory starts in: `staged` for a lesson or preference under a trajectory that
/// is not resolved yet, else `active` (V8).
pub(crate) fn initial_status(txn: &dyn ReadTxn, m: &Memory) -> Result<Status, StoreError> {
    match &m.trajectory {
        Some(t) if utility::applies(m.kind()) && resolved(txn, t)?.is_none() => Ok(Status::Staged),
        _ => Ok(Status::Active),
    }
}

fn status_event(m: &Memory, to: Status, reason: Option<RetiredReason>, now: Millis) -> NewEvent {
    let mut data = vec![("from".into(), m.status.word().into()), ("to".into(), to.word().into())];
    if let Some(r) = reason {
        data.push(("reason".into(), r.word().into()));
    }
    NewEvent {
        at: now,
        kind: EventKind::StatusChanged as i32,
        subject: format!("m:{}", m.id.hyphenated()),
        session: None,
        data,
    }
}

/// Moves staged memories to `active`, or retires them as `aborted`; returns how many moved.
fn settle(txn: &mut dyn WriteTxn, rids: &[MemRid], activate: bool, now: Millis) -> Result<u32, StoreError> {
    let (to, reason, at) = if activate {
        (Status::Active, None, None)
    } else {
        (Status::Retired, Some(RetiredReason::Aborted), Some(now))
    };
    let mut n = 0;
    for m in txn.memories(rids)? {
        if m.status != Status::Staged {
            continue;
        }
        txn.update_memories(&[MemoryChange {
            rid: m.rid,
            status: Some((to, reason, at)),
            ..Default::default()
        }])?;
        txn.append_events(&[status_event(&m, to, reason, now)])?;
        n += 1;
    }
    Ok(n)
}

pub fn resolve_handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: TrajectoryResolveInput = decode_input(input)?;
    ctx.set_input(&input);
    check_len("trajectory", &input.trajectory, 1, 128)?;
    let verdict = Outcome::try_from(input.verdict)
        .ok()
        .filter(|v| {
            matches!(
                v,
                Outcome::Success | Outcome::Partial | Outcome::Failure | Outcome::Abandoned | Outcome::Timeout
            )
        })
        .ok_or_else(|| ApiError::invalid("verdict", "success, partial, failure, abandoned or timeout"))?;
    if input.used.len() > MAX_REFS {
        return Err(ApiError::invalid("used", "at most 50 refs"));
    }
    if let Some(n) = &input.note {
        check_len("note", n, 0, 2000)?;
    }
    let store = ctx.store()?.clone();
    let mut used = Vec::new();
    {
        let txn = store.read()?;
        for (i, r) in input.used.iter().enumerate() {
            let rid = resolve(txn.as_ref(), r, &format!("used[{i}]"))?.rid;
            if !used.contains(&rid) {
                used.push(rid);
            }
        }
    }
    let default =
        crate::write::outcomes::default_outcome("task", verdict).ok_or_else(|| ApiError::invalid("verdict", "an outcome is required"))?;
    let signal = SignalWrite {
        memory: MemRid(0),
        channel: "outcome".into(),
        value: default.x * crate::write::capture_events::TRAJECTORY_SHARE,
        valence: Some(default.valence),
        tags: vec![],
        source_kind: "task".into(),
        source_trust: ctx.grant.trust,
        at: ctx.now,
    };
    let word = verdict.as_str_name().trim_start_matches("OUTCOME_").to_ascii_lowercase();
    let trajectory = input.trajectory.clone();
    let now = ctx.now;
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        if resolved(txn, &trajectory)?.is_some() {
            return Err(ApiError::conflict("the trajectory is already resolved").field("trajectory"));
        }
        let activate = matches!(verdict, Outcome::Success | Outcome::Partial);
        let staged = txn.staged(Some(&trajectory), LIMIT)?;
        let moved = settle(txn, &staged, activate, now)?;
        // The outcome reaches the trajectory's live memories (late evidence, model §4.4).
        let window = txn.trajectory_window(&trajectory, 0, now, 200)?;
        let mut targets = Vec::new();
        for m in txn.memories(&window)? {
            if !m.is_rule() && matches!(m.status, Status::Active | Status::Probation | Status::Suspect) {
                targets.push(SignalWrite {
                    memory: m.rid,
                    ..signal.clone()
                });
            }
        }
        if !targets.is_empty() {
            txn.put_signals(&targets)?;
            let rids: Vec<MemRid> = targets.iter().map(|x| x.memory).collect();
            crate::pipeline::appraise::request(txn, &rids, now)?;
        }
        // `used` refs: a use event each, and utility evidence on success or failure (recall §11).
        let pinned = txn.pinned(&used, now)?;
        let mut affected = Vec::new();
        for m in txn.memories(&used)? {
            affected.push(m.id.hyphenated());
            let mut act = txn.activations(&[m.rid])?.into_iter().next().map(|a| a.1).unwrap_or_default();
            if act.events.is_empty() {
                act.record(m.recorded_at, Use::Creation);
            }
            decay::record_use(txn, &m, act, Use::Used, now, pinned.contains(&m.rid))?;
        }
        match verdict {
            Outcome::Success => {
                crate::write::utility::rate(txn, &used, true, utility::FULL, now)?;
            }
            Outcome::Failure => {
                crate::write::utility::rate(txn, &used, false, utility::FULL, now)?;
            }
            _ => {}
        }
        txn.set_meta_value(&key(&trajectory), &word)?;
        for m in txn.memories(&staged)? {
            affected.push(m.id.hyphenated());
        }
        let out = TrajectoryResolveOutput {
            activated: if activate { moved } else { 0 },
            aborted: if activate { 0 } else { moved },
        };
        Ok(Done {
            data: out.encode_to_vec(),
            affected,
        })
    })?;
    Ok(applied.output(revision))
}

/// The purge's pass: staged items of trajectories with no write for [`STAGING_TTL`] are aborted.
pub(crate) fn abort_idle(txn: &mut dyn WriteTxn, now: Millis) -> Result<u32, StoreError> {
    let staged = txn.staged(None, LIMIT)?;
    let mut idle: Vec<MemRid> = Vec::new();
    let mut checked: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
    for m in txn.memories(&staged)? {
        let Some(t) = m.trajectory.clone() else { continue };
        let stale = match checked.get(&t) {
            Some(s) => *s,
            None => {
                let s = txn.trajectory_window(&t, now - STAGING_TTL, i64::MAX, 1)?.is_empty();
                checked.insert(t, s);
                s
            }
        };
        if stale {
            idle.push(m.rid);
        }
    }
    settle(txn, &idle, false, now)
}
