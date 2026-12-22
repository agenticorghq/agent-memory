//! Which stored memory a memory should be compared with (stage consolidate and [`super::rem`]).
//!
//! The verifier and the curator decide well what holds *between* two memories about the same thing,
//! and badly whether two memories are about the same thing at all: asked about two unrelated facts
//! of one person they often answer "replaces" or "contradicts". So they are only asked about a
//! pair in which each memory is the other's closest match in meaning. That test has no cutoff to
//! tune, and it looks at the whole bank, however old the partner is.

use std::collections::{HashMap, HashSet};

use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::enums::{Kind, Status, Trust};
use crate::read::privacy::Privacy;
use crate::runtime::codes::VectorQuery;
use crate::storage::*;

/// How many of a memory's closest matches count as its neighborhood.
pub(super) const NEIGHBORS: usize = 6;
/// Closest matches read to find [`NEIGHBORS`] that may be compared (rules, external and hidden
/// memories, and events of another day may not).
const FETCH: usize = 4 * NEIGHBORS;

/// A memory's mutual closest match.
#[derive(Debug, Clone)]
pub(super) struct Partner {
    pub memory: Memory,
    /// The two are at most half as far apart as either is from the edge of its neighborhood: they
    /// say nearly the same thing, not just something about the same subject.
    pub twin: bool,
}

/// Looks up closest matches in one snapshot.
pub(super) struct Finder<'a> {
    engine: &'a Engine,
    agent: &'a AgentId,
    txn: &'a dyn ReadTxn,
    privacy: Privacy,
    filter: MemoryFilter,
    space: EmbeddingSpace,
}

/// Whether background work may compare, link or close this memory at all.
pub(super) fn eligible(m: &Memory) -> bool {
    !m.is_rule() && m.status == Status::Active && m.trust != Trust::External
}

/// Whether the two can bear on each other. Events on different dates are a timeline, and a memory
/// and the one it replaced are already settled.
pub(super) fn comparable(a: &Memory, b: &Memory) -> bool {
    a.rid != b.rid
        && !(a.kind() == Kind::Event && b.kind() == Kind::Event && a.valid_from != b.valid_from)
        && a.supersedes != Some(b.rid)
        && b.supersedes != Some(a.rid)
}

impl<'a> Finder<'a> {
    /// `None` when the bank has no vectors of the configured embedder.
    pub fn open(engine: &'a Engine, agent: &'a AgentId, txn: &'a dyn ReadTxn, now: Millis) -> Result<Option<Self>, ApiError> {
        let Some(embedder) = engine.embedder() else { return Ok(None) };
        let name = embedder.space().space_name();
        let Some(space) = txn.spaces()?.into_iter().find(|s| s.name == name) else {
            return Ok(None);
        };
        Ok(Some(Self {
            engine,
            agent,
            txn,
            privacy: Privacy::load(txn)?,
            filter: MemoryFilter::current(now),
            space,
        }))
    }

    /// The memories of `rids` that nobody asked to have forgotten.
    fn visible(&self, rids: &[MemRid]) -> Result<Vec<Memory>, ApiError> {
        let hidden = self.privacy.hidden_memories(self.txn, rids)?;
        Ok(self.txn.memories(rids)?.into_iter().filter(|m| !hidden.contains(&m.rid)).collect())
    }

    /// Whether `m` may be reviewed: eligible, current and not hidden.
    pub fn reviewable(&self, m: &Memory, now: Millis) -> Result<bool, ApiError> {
        Ok(eligible(m) && m.valid_at(now) && !self.visible(&[m.rid])?.is_empty())
    }

    /// Up to [`NEIGHBORS`] comparable memories closest to `m`, best first; `None` when `m` has no
    /// vector yet.
    pub fn nearest(&self, m: &Memory, skip: &HashSet<MemRid>) -> Result<Option<Vec<(Memory, f32)>>, ApiError> {
        let codes = self.txn.codes_of(self.space.id, &[m.rid])?;
        let rows: Vec<VecRid> = codes.into_iter().map(|(_, c)| c.rid).collect();
        let Some(vector) = self.txn.vectors(self.space.id, &rows)?.into_iter().next() else {
            return Ok(None);
        };
        let query = VectorQuery {
            space: &self.space.name,
            vector: &vector.vec,
            k: FETCH + skip.len() + 1,
            filter: &self.filter,
            deep: true,
            max_candidates: 0,
        };
        let hits = self.engine.codes.search(self.agent, self.txn, &query)?.unwrap_or_default();
        let rids: Vec<MemRid> = hits.iter().map(|h| h.0).filter(|r| *r != m.rid && !skip.contains(r)).collect();
        let mut found: HashMap<MemRid, Memory> = self.visible(&rids)?.into_iter().map(|n| (n.rid, n)).collect();
        Ok(Some(
            hits.into_iter()
                .filter_map(|(rid, cosine)| Some((found.remove(&rid)?, cosine)))
                .filter(|(n, _)| eligible(n) && comparable(m, n))
                .take(NEIGHBORS)
                .collect(),
        ))
    }

    /// The memory closest to `m`, when `m` is also closest to it. Memories in `skip` do not count.
    pub fn partner(&self, m: &Memory, skip: &HashSet<MemRid>) -> Result<Option<Partner>, ApiError> {
        let Some(near) = self.nearest(m, skip)? else { return Ok(None) };
        let Some((n, cosine)) = near.first() else { return Ok(None) };
        let Some(back) = self.nearest(n, skip)? else { return Ok(None) };
        if back.first().map(|(b, _)| b.rid) != Some(m.rid) {
            return Ok(None);
        }
        let edge = |hits: &[(Memory, f32)]| hits.get(NEIGHBORS - 1).map(|(_, c)| 1.0 - c);
        let twin = match (edge(&near), edge(&back)) {
            (Some(a), Some(b)) => 1.0 - cosine <= 0.5 * a.min(b),
            // Too few memories to say what "far" is.
            _ => false,
        };
        Ok(Some(Partner { memory: n.clone(), twin }))
    }
}
