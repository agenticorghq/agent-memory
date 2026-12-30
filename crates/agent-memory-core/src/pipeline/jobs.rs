//! Stage job bookkeeping: kinds, targets, priorities and the retry schedule (ingestion §3.6, §5).

use crate::error::ApiError;
use crate::model::enums::Stage;
use crate::storage::{JobKind, JobOutcome, Lease, MemRid, Memory, Millis, NewEvent, NewJob, TextKind, TextRewrite, WriteTxn};

/// The four stage processors' job kinds.
pub const STAGE_KINDS: [JobKind; 4] = [JobKind::Encode, JobKind::Appraise, JobKind::Link, JobKind::Consolidate];

/// Retries after 1 s, 10 s, 1 min, 10 min, 1 h; dead after 5 attempts.
pub const BACKOFF_MS: [i64; 5] = [1_000, 10_000, 60_000, 600_000, 3_600_000];

/// `m:<rid>`.
pub fn target(rid: MemRid) -> String {
    format!("m:{}", rid.0)
}

pub fn parse_target(t: &str) -> Option<MemRid> {
    t.strip_prefix("m:")?.parse().ok().map(MemRid)
}

/// The job that takes a memory from `stage` to the next one.
pub fn job_for(stage: Stage) -> Option<JobKind> {
    match stage {
        Stage::Received => Some(JobKind::Encode),
        Stage::Encoded => Some(JobKind::Appraise),
        Stage::Appraised => Some(JobKind::Link),
        Stage::Linked => Some(JobKind::Consolidate),
        Stage::Consolidated => None,
    }
}

/// Pipeline priority (ingestion §3.5): `100 + 800 · S` for salience `S`, plus 100 for `admin` and
/// `person` sources. Salience is 0 before appraisal.
pub fn priority(salience: f32, trust: crate::model::enums::Trust) -> i64 {
    use crate::model::enums::Trust;
    let s = if salience.is_finite() { salience.clamp(0.0, 1.0) } else { 0.0 };
    let bonus = if matches!(trust, Trust::Admin | Trust::Person) { 100 } else { 0 };
    100 + (800.0 * f64::from(s)).round() as i64 + bonus
}

/// A job of base priority (no memory at hand).
pub fn new_job(kind: JobKind, rid: MemRid, now: Millis) -> NewJob {
    NewJob {
        kind,
        target: target(rid),
        priority: 100,
        next_attempt_at: now,
    }
}

/// A job for memory `m`, at the priority its salience and source earn. `consolidate` jobs all have the base
/// priority, so they run in the order they were queued: newer, more salient memories would otherwise keep an
/// older one from ever being compared, and an outdated fact from being closed.
pub fn new_job_for(kind: JobKind, m: &Memory, now: Millis) -> NewJob {
    let job = new_job(kind, m.rid, now);
    if kind == JobKind::Consolidate {
        return job;
    }
    NewJob {
        priority: priority(m.appraisal.salience, m.trust),
        ..job
    }
}

/// Deletes the vectors of these memories, whose texts stay, and has them made again. Returns how many memories.
pub fn embed_anew(txn: &mut dyn WriteTxn, memories: &[MemRid], now: Millis) -> Result<u32, ApiError> {
    let memories = txn.memories(memories)?;
    let same: Vec<TextRewrite> = memories
        .iter()
        .map(|m| TextRewrite {
            kind: TextKind::Gist,
            rid: m.rid.0,
            key: String::new(),
            text: m.text.clone(),
            extra: None,
        })
        .collect();
    txn.rewrite_texts(&same)?;
    let made: Vec<NewJob> = memories.iter().map(|m| new_job_for(JobKind::Reembed, m, now)).collect();
    txn.enqueue(&made)?;
    Ok(made.len() as u32)
}

/// An intake job: salience is 0, the source's trust decides.
pub fn intake_job(kind: JobKind, rid: MemRid, trust: crate::model::enums::Trust, now: Millis) -> NewJob {
    NewJob {
        priority: priority(0.0, trust),
        ..new_job(kind, rid, now)
    }
}

pub fn failure(lease: &Lease, now: Millis, error: &str) -> JobOutcome {
    let attempt = lease.attempts as usize;
    let retry_at = BACKOFF_MS.get(attempt).map(|d| now + d);
    JobOutcome::Failed {
        error: crate::redact::redact(error).text,
        retry_at,
    }
}

/// A failure that would only repeat itself, so the work is not done again: `maintain requeue` gives it another
/// try after an update.
pub fn refusal(error: &str) -> JobOutcome {
    JobOutcome::Failed {
        error: crate::redact::redact(error).text,
        retry_at: None,
    }
}

/// The failure of a result that could not be saved. What the store refuses as it is, it refuses every time.
pub fn unsaved(lease: &Lease, now: Millis, error: &ApiError) -> JobOutcome {
    use agent_memory_proto::v1::ErrorCode;
    match error.code {
        ErrorCode::Conflict | ErrorCode::InvalidInput => refusal(&error.message),
        _ => failure(lease, now, &error.message),
    }
}

/// The memory a stage job targets; `None` when it was purged meanwhile (the job is done).
pub fn target_memory(txn: &mut dyn WriteTxn, lease: &Lease) -> Result<Option<Memory>, ApiError> {
    let rid = parse_target(&lease.target).ok_or_else(|| ApiError::internal("a stage job without a memory target"))?;
    Ok(txn.memories(&[rid])?.into_iter().next())
}

/// Records that `m` reached `stage`, enqueues the next stage's job and appends the stage event.
pub fn advance(txn: &mut dyn WriteTxn, m: &Memory, stage: Stage, now: Millis) -> Result<(), ApiError> {
    advance_with(txn, m, stage, now, vec![])
}

/// [`advance`] with more data on the stage event (the appraisal on `appraised`).
pub fn advance_with(txn: &mut dyn WriteTxn, m: &Memory, stage: Stage, now: Millis, extra: Vec<(String, String)>) -> Result<(), ApiError> {
    use agent_memory_proto::v1::EventKind;
    if m.stage >= stage {
        return Ok(());
    }
    txn.update_memories(&[crate::storage::MemoryChange {
        rid: m.rid,
        stage: Some(stage),
        ..Default::default()
    }])?;
    if let Some(next) = job_for(stage) {
        txn.enqueue(&[new_job_for(next, m, now)])?;
    }
    let kind = match stage {
        Stage::Encoded => EventKind::Encoded,
        Stage::Appraised => EventKind::Appraised,
        Stage::Linked => EventKind::Linked,
        _ => EventKind::Consolidated,
    };
    txn.append_events(&[NewEvent {
        at: now,
        kind: kind as i32,
        subject: format!("m:{}", m.id.hyphenated()),
        session: m.session.clone(),
        data: [vec![("stage".into(), stage.word().into())], extra].concat(),
    }])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{JobRid, StoreError, StoreErrorKind};

    #[test]
    fn what_the_store_refuses_as_it_is_is_not_tried_again() {
        let lease = Lease {
            job: JobRid(1),
            kind: JobKind::Extract,
            target: "e:1".into(),
            token: String::new(),
            attempts: 0,
        };
        let again = |kind| match unsaved(&lease, 5, &StoreError::new(kind, "no").into()) {
            JobOutcome::Failed { retry_at, .. } => retry_at,
            _ => panic!("it failed"),
        };
        assert_eq!(again(StoreErrorKind::Conflict), None);
        assert_eq!(again(StoreErrorKind::Busy), Some(5 + BACKOFF_MS[0]));
        assert_eq!(again(StoreErrorKind::Io), Some(5 + BACKOFF_MS[0]));
    }
}
