//! Query shapes of the storage port: the filter every read applies (storage §5) and the
//! structured `list` query (interfaces §8.11).

use std::collections::BTreeSet;

use crate::model::enums::{Kind, Sensitivity, Stage, Status, Trust};
use crate::model::memory::{MemRid, Memory, Millis};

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
    /// T1: the id of the session that wrote the memory.
    Session,
}

/// How a memory stands to others, by its `supersedes` column and its links.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// A newer memory replaced it.
    Superseded,
    /// It replaced this memory.
    Replaces(MemRid),
    /// It contradicts another memory the filter admits.
    Contested,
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
    /// P1b-B2: salience at least this (interfaces §8.11 `min_salience`).
    pub min_salience: Option<f32>,
    /// P1b-B2: the wire `Emotion` number the memory carries as its first or second label
    /// (`neutral` also matches a memory with no label).
    pub emotion: Option<i32>,
    /// T1: only memories written in this session (its id).
    pub session: Option<String>,
    /// C4a: only memories anchored to this source, and to this anchor when given.
    pub source: Option<crate::model::memory::SourceRid>,
    pub anchor: Option<String>,
    pub standing: Option<Standing>,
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
            min_salience: None,
            emotion: None,
            session: None,
            source: None,
            anchor: None,
            standing: None,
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

impl MemoryFilter {
    /// Whether `m` passes the filter (storage §5 rule 2): the status set (plus the caller's own
    /// trajectory's staged rows), the validity selection, the minimum trust and personal rows.
    pub fn admits(&self, m: &Memory) -> bool {
        let status_ok = self.statuses.contains(&m.status)
            || (m.status == Status::Staged && self.own_trajectory.is_some() && m.trajectory == self.own_trajectory);
        let time_ok = match self.at {
            TimeSel::Current(t) | TimeSel::AsOf(t) => m.valid_at(t),
            TimeSel::Any => true,
        };
        status_ok
            && time_ok
            && self.min_trust.is_none_or(|t| m.trust.rank() >= t.rank())
            && (self.include_personal || m.sensitivity == Sensitivity::Normal)
    }
}

/// Whether a memory carries the wire emotion `want` (`neutral` is no label at all).
pub fn emotion_matches(m: &Memory, want: i32) -> bool {
    let (a, b) = (m.appraisal.emotion, m.appraisal.emotion2);
    if want <= 1 {
        return a <= 1;
    }
    a == want || b == want
}

/// The group key of a memory (interfaces §8.11): kind word, predicate, subject name, emotion
/// word, UTC day or month of `valid_from`. Both backends group with this function.
pub fn group_key(m: &Memory, by: GroupBy) -> String {
    use agent_memory_proto::time::{format_day, format_month};
    match by {
        GroupBy::None => String::new(),
        GroupBy::Source => m.source.as_ref().map(|s| s.uri.clone()).unwrap_or_default(),
        GroupBy::Kind => m.kind().word().to_string(),
        GroupBy::Predicate => m.triple.as_ref().map(|t| t.predicate.clone()).unwrap_or_default(),
        GroupBy::Subject => m.triple.as_ref().map(|t| t.subject.clone()).unwrap_or_default(),
        GroupBy::Emotion => crate::model::emotion_word(m.appraisal.emotion.max(1)).to_string(),
        GroupBy::Day => format_day(m.valid_from),
        GroupBy::Month => format_month(m.valid_from),
        GroupBy::Session => m.session.clone().unwrap_or_default(),
    }
}

/// Groups ordered by count descending then key; `day` and `month` by key (interfaces §8.11).
pub fn group_counts<'a>(rows: impl Iterator<Item = &'a Memory>, by: GroupBy) -> Vec<(String, u64)> {
    let mut groups: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    for m in rows {
        *groups.entry(group_key(m, by)).or_default() += 1;
    }
    let mut out: Vec<(String, u64)> = groups.into_iter().collect();
    match by {
        GroupBy::Day | GroupBy::Month => out.sort_by(|a, b| a.0.cmp(&b.0)),
        _ => out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0))),
    }
    out
}

/// The order of `list` items: by `valid_from` (or salience), then `recorded_at`, then ref.
pub fn compare(a: &Memory, b: &Memory, order: Order) -> std::cmp::Ordering {
    let tie = a.recorded_at.cmp(&b.recorded_at).then_with(|| a.r#ref.cmp(&b.r#ref));
    match order {
        Order::Oldest => a.valid_from.cmp(&b.valid_from).then(tie),
        Order::Newest => b.valid_from.cmp(&a.valid_from).then(tie.reverse()),
        Order::Salience => b.appraisal.salience.total_cmp(&a.appraisal.salience).then(tie.reverse()),
    }
}

/// Every query term occurs in the haystacks (`list --text`): terms as the lexical index has them
/// (FTS5's `porter unicode61` tokenizer, storage §10.3), so `deploys` finds `deploy`.
pub fn text_matches(query: &str, hay: &[&str]) -> bool {
    let mut terms: std::collections::HashSet<String> = std::collections::HashSet::new();
    for h in hay {
        terms.extend(crate::text::fts::terms(h));
    }
    crate::text::fts::terms(query).iter().all(|t| terms.contains(t))
}
