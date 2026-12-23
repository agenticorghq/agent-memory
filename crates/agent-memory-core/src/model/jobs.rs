//! The pipeline job queue's types (storage §7.4, ingestion §5), re-exported by `storage`.

use super::memory::*;

/// A pipeline job kind (storage §7.4 `pipeline_jobs.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum JobKind {
    Encode = 1,
    Appraise = 2,
    Link = 3,
    /// Extraction of an episode by a worker (ingestion §7); target `e:<rid>`.
    Extract = 4,
    /// Re-appraisal of a memory: new signals arrived (model §4.4); target `m:<rid>`.
    Reappraise = 5,
    /// The decay sweep (model §6, ingestion §12): the sweep itself runs in the sleep cycle's slot;
    /// the kind is reserved for jobs that name a memory to re-check.
    Decay = 9,
    /// C5: a background reflection of the store's unreflected memories (ingestion §8); target `r:*`.
    Reflect = 7,
    /// Adds the vector of a memory encoded without one (ingestion §3.2).
    Reembed = 11,
    /// C4a2: projection of one chunk of a source by a worker (ingestion §9.3); target
    /// `p:<source rid>#<anchor>`.
    Project = 13,
    /// Forgetting a person in this store, one resumable step per job (ingestion §14.1); target `f:<forget_log seq>`.
    ForgetPerson = 14,
    /// The fourth stage (ingestion §6), numbered last so kinds 1-14 keep their values (round 13).
    Consolidate = 15,
    /// C4c: a projection of a workspace document whose manifest the server computed; the built-in
    /// worker claims these (`kinds: ["workspace"]`), any worker asking for `projection` too.
    ProjectWorkspace = 16,
}

impl JobKind {
    pub fn from_int(i: i64) -> Option<JobKind> {
        Some(match i {
            1 => JobKind::Encode,
            2 => JobKind::Appraise,
            3 => JobKind::Link,
            4 => JobKind::Extract,
            5 => JobKind::Reappraise,
            7 => JobKind::Reflect,
            9 => JobKind::Decay,
            11 => JobKind::Reembed,
            13 => JobKind::Project,
            14 => JobKind::ForgetPerson,
            15 => JobKind::Consolidate,
            16 => JobKind::ProjectWorkspace,
            _ => return None,
        })
    }
}

/// A job to enqueue; enqueue coalesces into a ready job with the same `(kind, target)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewJob {
    pub kind: JobKind,
    /// `m:<rid>` for a memory.
    pub target: String,
    pub priority: i64,
    pub next_attempt_at: Millis,
}

/// A lease token (128 random bits, hex).
pub type LeaseToken = String;

/// A claimed job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lease {
    pub job: JobRid,
    pub kind: JobKind,
    pub target: String,
    pub token: LeaseToken,
    pub attempts: u32,
}

/// How a job ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobOutcome {
    Done,
    /// Nothing was tried yet: ready again at the given time.
    Later(Millis),
    /// Retry at the given time (after the backoff), or dead when `retry_at` is `None`.
    Failed {
        error: String,
        retry_at: Option<Millis>,
    },
}
