//! Back-pressure on the live write path (ingestion §3.5), per agent store, by the number of
//! memories still in the pipeline (`meta.pending`):
//!
//! | Pending | Effect |
//! | --- | --- |
//! | > 10,000 | `meta.warnings: ["pipeline_backlog"]` |
//! | > 50,000 | low-priority captures (`observation`, `episode`) answer `busy` |
//! | > 100,000 | an agent's `remember` answers `busy` too |
//!
//! Principal operations (content of `person`, `system` or `admin` trust) and `outcome` and
//! `feedback` captures are always accepted within the size limits.

use agent_memory_proto::v1::ErrorCode;

use crate::dispatch::Ctx;
use crate::error::ApiError;
use crate::model::enums::Trust;
use crate::storage::PipelineDepth;

/// The thresholds, in pending jobs (configuration, `EngineConfig::backpressure`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thresholds {
    pub warn: u64,
    pub low_priority: u64,
    pub all: u64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            warn: 10_000,
            low_priority: 50_000,
            all: 100_000,
        }
    }
}

/// What kind of write is asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteClass {
    /// An agent's `remember`: refused past the top threshold.
    Remember,
    /// `observation` and `episode` captures: refused past the middle one.
    LowCapture,
    /// `outcome` and `feedback` captures.
    Always,
}

/// The pipeline's backlog: memories that have not reached `consolidated`.
// SPEC: ingestion §3.5 counts "pending pipeline jobs"; a `reembed` job waits for the model for as
// long as the model is missing, and every extraction job waits for a worker, so counting jobs
// would refuse writes on a healthy store. The conservative reading counts the memories still in
// flight (`meta.pending`), one stage job each.
pub fn pending(depth: &PipelineDepth) -> u64 {
    depth.pending_memories
}

/// Whether `pipeline_backlog` is warned about.
pub fn backlog(depth: &PipelineDepth, t: &Thresholds) -> bool {
    pending(depth) > t.warn
}

/// The refusal for a write of `class` by content of `trust`, if the queue is too deep.
pub fn refuse(depth: &PipelineDepth, t: &Thresholds, class: WriteClass, trust: Trust) -> Option<ApiError> {
    if matches!(trust, Trust::Admin | Trust::System | Trust::Person) {
        return None;
    }
    let n = pending(depth);
    let (limit, retry) = match class {
        WriteClass::Always => return None,
        WriteClass::LowCapture => (t.low_priority, 5_000),
        WriteClass::Remember => (t.all, 5_000),
    };
    // `remember` is also refused past the low-priority threshold only through captures, never
    // before the top one.
    if n > limit {
        let mut e = ApiError::new(ErrorCode::Busy, "the agent's pipeline is backed up; retry later");
        e.retry_after_ms = Some(retry);
        return Some(e);
    }
    None
}

/// Checks the bound store's queue for a write of `class` (the handlers call this before the lane).
pub fn admit(ctx: &Ctx, class: WriteClass) -> Result<(), ApiError> {
    let store = ctx.store()?;
    // The store's counter, not the O(backlog) count of `pipeline_depth` (the thresholds are the same).
    let depth = PipelineDepth {
        pending_memories: store.pending_memories()?,
        ..Default::default()
    };
    match refuse(&depth, &ctx.engine.cfg.backpressure, class, ctx.grant.trust) {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn depth(ready: u64) -> PipelineDepth {
        PipelineDepth {
            pending_memories: ready,
            ..Default::default()
        }
    }

    #[test]
    fn thresholds_by_class_and_trust() {
        let t = Thresholds::default();
        assert!(!backlog(&depth(10_000), &t) && backlog(&depth(10_001), &t));
        assert!(refuse(&depth(50_000), &t, WriteClass::LowCapture, Trust::Agent).is_none());
        let e = refuse(&depth(50_001), &t, WriteClass::LowCapture, Trust::Agent).unwrap();
        assert_eq!(e.code, ErrorCode::Busy);
        assert!(e.retry_after_ms.is_some());
        // Remember holds on until 100,000.
        assert!(refuse(&depth(99_999), &t, WriteClass::Remember, Trust::Agent).is_none());
        assert!(refuse(&depth(100_001), &t, WriteClass::Remember, Trust::Agent).is_some());
        // Principals and outcome/feedback are always accepted.
        assert!(refuse(&depth(1_000_000), &t, WriteClass::Remember, Trust::Person).is_none());
        assert!(refuse(&depth(1_000_000), &t, WriteClass::LowCapture, Trust::Admin).is_none());
        assert!(refuse(&depth(1_000_000), &t, WriteClass::Always, Trust::Agent).is_none());
        // Jobs that wait for a model or a worker are not a backlog of memories.
        let d = PipelineDepth {
            ready_jobs: 300_000,
            pending_memories: 3,
            ..Default::default()
        };
        assert!(refuse(&d, &t, WriteClass::Remember, Trust::External).is_none());
    }
}
