//! What the comparisons of memories found, to be written later in one transaction ([`super::consolidate::apply_links`]).

use std::collections::HashSet;

use crate::ports::{CuratorAction, MemoryCurator};
use crate::read::said_by::SaidBy;
use crate::storage::{MemRid, Memory, Millis};

use super::partial::{self, Left};

/// Off-transaction background reconciliation work computed before acquiring the writer lane.
#[derive(Debug, Default)]
pub struct ConsolidatePlan {
    pub contradicts: Vec<(MemRid, MemRid, f32)>,
    pub supports: Vec<(MemRid, MemRid, f32)>,
    /// The pairs of `supports` that may be merged ([`super::restate::mergeable`]).
    pub merges: Vec<(MemRid, MemRid)>,
    /// System-1 bi-temporal invalidations: `(newer_rid, older_rid, close_valid_to_ms, confidence)`.
    pub supersedes: Vec<(MemRid, MemRid, Millis, f32)>,
    /// Partial updates to multi-part memories: `(newer_rid, older_rid, confidence)` recorded as
    /// `LinkType::Supersedes` without closing `older.valid_to`.
    pub partial_supersedes: Vec<(MemRid, MemRid, f32)>,
    /// Those of `partial_supersedes` that go on without what the news took away ([`super::shorten`]).
    pub shortened: HashSet<(MemRid, MemRid)>,
    /// Whether the curator found one surely true that the verifier takes for over. Then the news is no mere repetition of a still
    /// older memory.
    pub objected: bool,
    pub actions: Vec<CuratorAction>,
}

impl ConsolidatePlan {
    pub(super) fn is_empty(&self) -> bool {
        self.contradicts.is_empty()
            && self.supports.is_empty()
            && self.supersedes.is_empty()
            && self.partial_supersedes.is_empty()
            && self.actions.is_empty()
            && !self.objected
    }

    /// Plans what is to become of `older` where `verdict` is against it but the news leaves something of it
    /// ([`partial::left`]). Returns whether it does.
    pub(super) fn record_part(
        &mut self,
        newer: &Memory,
        older: &Memory,
        verdict: Verdict,
        said_by: &SaidBy,
        curator: Option<&dyn MemoryCurator>,
    ) -> bool {
        let (Verdict::Replaces(confidence) | Verdict::Contradicts(confidence)) = verdict else {
            return false;
        };
        // Two that disagree both stay as they are.
        let curator = curator.filter(|_| matches!(verdict, Verdict::Replaces(_)));
        self.record_left(newer, older, confidence, partial::left(newer, older, said_by, curator))
    }

    pub(super) fn record_left(&mut self, newer: &Memory, older: &Memory, confidence: f32, left: Left) -> bool {
        if left == Left::Nothing {
            return false;
        }
        self.partial_supersedes.push((newer.rid, older.rid, confidence));
        if left == Left::Rest {
            self.shortened.insert((newer.rid, older.rid));
        }
        true
    }

    /// Whether it is planned what becomes of `older`.
    pub(super) fn settled(&self, older: &Memory) -> bool {
        self.supersedes.iter().any(|s| s.1 == older.rid) || self.partial_supersedes.iter().any(|s| s.1 == older.rid)
    }

    /// Plans what `verdict` asks for. Returns whether `older` is to be closed.
    pub(super) fn record(&mut self, newer: &Memory, older: &Memory, verdict: Verdict) -> bool {
        match verdict {
            Verdict::Replaces(p) => self.supersedes.push((newer.rid, older.rid, newer.valid_from, p)),
            Verdict::Contradicts(p) => self.contradicts.push((newer.rid, older.rid, p)),
            Verdict::Supports(p) => self.supports.push((newer.rid, older.rid, p)),
            Verdict::Unclear => {}
        }
        matches!(verdict, Verdict::Replaces(_))
    }
}

/// What a newer memory means for an older one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Verdict {
    Replaces(f32),
    Contradicts(f32),
    Supports(f32),
    Unclear,
}
