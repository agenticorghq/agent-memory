//! C2: rated uses update the utility of preferences and lessons (recall §11). `feedback helpful`
//! and `harmful`, `reflect --helped` and `--misled`, and the `used` refs of a resolved trajectory
//! rate the memories they name; each rating may move a memory to probation, back to active, or
//! retire it as `evicted`. Other kinds, and memories in any other status, are left alone.

use agent_memory_proto::v1::EventKind;

use crate::model::enums::Status;
use crate::model::utility::{self, EVENTS_KEY};
use crate::storage::{MemRid, MemoryChange, Millis, NewEvent, StoreError, WriteTxn};

/// Rates each memory once with weight `a` (1.0, or 0.25 for "shown, not used"); returns how many
/// were rated. The agent's event count `N` grows by the same number.
pub(crate) fn rate(txn: &mut dyn WriteTxn, rids: &[MemRid], helped: bool, a: f64, now: Millis) -> Result<u64, StoreError> {
    let mut rated = 0u64;
    let mut seen = std::collections::HashSet::new();
    for rid in rids {
        if !seen.insert(*rid) {
            continue;
        }
        let Some(m) = txn.memories(&[*rid])?.into_iter().next() else {
            continue;
        };
        if !utility::applies(m.kind()) || !matches!(m.status, Status::Active | Status::Probation | Status::Suspect) {
            continue;
        }
        let mut u = txn.utilities(&[*rid])?.into_iter().next().map(|x| x.1).unwrap_or_default();
        u.rate(a, helped);
        // C3 (recall §12): a suspect lesson that proves itself (one full-weight helpful rating)
        // returns to active in the current epoch; a harmful one keeps it suspect and counts.
        let (to, reason) = if m.status == Status::Suspect {
            if helped && a >= utility::FULL {
                (Status::Active, None)
            } else {
                (Status::Suspect, None)
            }
        } else {
            u.next_status(m.status, m.trust, helped)
        };
        txn.put_utility(*rid, &u)?;
        rated += 1;
        if to != m.status {
            let epoch = (m.status == Status::Suspect)
                .then(|| crate::write::epochs::current(txn))
                .transpose()?;
            let retired_at = (to == Status::Retired).then_some(now);
            txn.update_memories(&[MemoryChange {
                rid: *rid,
                status: Some((to, reason, retired_at)),
                epoch,
                ..Default::default()
            }])?;
            let mut data = vec![("from".into(), m.status.word().into()), ("to".into(), to.word().into())];
            if let Some(r) = reason {
                data.push(("reason".into(), r.word().into()));
            }
            txn.append_events(&[NewEvent {
                at: now,
                kind: EventKind::StatusChanged as i32,
                subject: format!("m:{}", m.id.hyphenated()),
                session: None,
                data,
            }])?;
        }
    }
    if rated > 0 {
        let n = events(txn)? + rated;
        txn.set_meta_value(EVENTS_KEY, &n.to_string())?;
    }
    Ok(rated)
}

/// `N`: the agent's rated events so far.
pub(crate) fn events(txn: &dyn crate::storage::ReadTxn) -> Result<u64, StoreError> {
    Ok(txn.meta_value(EVENTS_KEY)?.and_then(|v| v.parse().ok()).unwrap_or(0))
}
