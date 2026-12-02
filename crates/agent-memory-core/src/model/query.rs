//! Query shapes of the storage port: the filter every read applies (storage §5) and the
//! structured `list` query (interfaces §8.11).

use std::collections::BTreeSet;

use crate::model::enums::{Kind, Stage, Status, Trust};
use crate::model::memory::{MemRid, Millis};

/// Which validity a read sees (architecture §2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeSel {
    /// Current at now: `valid_from <= now < valid_to`.
    Current(Millis),
    /// Valid time `T` (history queries).
    AsOf(Millis),
    /// Every version, whatever its validity (timelines, audits).
    Any,
}

/// The filter every method applies exactly (storage §5 rule 2).
#[derive(Debug, Clone, PartialEq)]
pub struct MemoryFilter {
    pub at: TimeSel,
    pub statuses: BTreeSet<Status>,
    /// The caller's own trajectory: its `staged` rows are visible too.
    pub own_trajectory: Option<String>,
    pub min_trust: Option<Trust>,
    pub include_personal: bool,
}

impl MemoryFilter {
    /// The default statuses of reads: `active`, `probation`, `suspect` (+ own `staged`).
    pub fn current(now: Millis) -> Self {
        Self {
            at: TimeSel::Current(now),
            statuses: [Status::Active, Status::Probation, Status::Suspect].into_iter().collect(),
            own_trajectory: None,
            min_trust: None,
            include_personal: true,
        }
    }
}

/// A `group_by` key (interfaces §8.11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupBy {
    None,
    Kind,
    Predicate,
    Subject,
    Emotion,
    Day,
    Month,
    Source,
}

/// `order` of `list` items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// `valid_from` descending (default for `items`).
    Newest,
    /// `valid_from` ascending (default for `timeline`).
    Oldest,
    /// Salience descending.
    Salience,
}

/// A structured query over one store's memories.
#[derive(Debug, Clone, PartialEq)]
pub struct MemoryQuery {
    pub filter: MemoryFilter,
    pub kinds: Vec<Kind>,
    /// Graph filters (name keys / predicate); they see a memory from `graph_min_stage`.
    pub subject: Option<String>,
    pub predicate: Option<String>,
    pub object: Option<String>,
    pub about: Option<String>,
    pub graph_min_stage: Stage,
    /// Every tag must be present.
    pub tags: Vec<String>,
    /// Lexical match: every term in the gist, search_extra or the hot detail.
    pub text: Option<String>,
    /// `valid_from` in `[from, to)`.
    pub valid_from_in: Option<(Millis, Millis)>,
    /// `valid_from` in `(lo, hi]` or `[lo, hi)`: the windows of `around` (interfaces §8.11).
    pub around: Vec<AroundWindow>,
    pub exclude: Option<MemRid>,
    pub stale: Option<bool>,
    pub order: Order,
    pub limit: u32,
    pub offset: u32,
}

/// One window of `around`: `valid_from` in `(anchor, anchor + d]` (after) or `[anchor − d, anchor)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AroundWindow {
    pub lo: Millis,
    pub hi: Millis,
    pub lo_inclusive: bool,
    pub hi_inclusive: bool,
}

impl AroundWindow {
    pub fn contains(&self, t: Millis) -> bool {
        (if self.lo_inclusive { t >= self.lo } else { t > self.lo }) && (if self.hi_inclusive { t <= self.hi } else { t < self.hi })
    }
}

impl MemoryQuery {
    pub fn new(filter: MemoryFilter) -> Self {
        Self {
            filter,
            kinds: vec![],
            subject: None,
            predicate: None,
            object: None,
            about: None,
            graph_min_stage: Stage::Linked,
            tags: vec![],
            text: None,
            valid_from_in: None,
            around: vec![],
            exclude: None,
            stale: None,
            order: Order::Newest,
            limit: 50,
            offset: 0,
        }
    }
}

/// One page of results with the total number of matches.
#[derive(Debug, Clone, PartialEq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: u64,
    /// The offset of the next page, when there is one.
    pub next_offset: Option<u32>,
}
