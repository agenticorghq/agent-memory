//! Which stored memories a memory is compared with (stage consolidate and [`super::rem`]): the closest
//! in meaning, looked up in the whole bank, however old they are.

use std::collections::HashMap;

use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::enums::{Kind, Status, Trust};
use crate::read::privacy::Privacy;
use crate::runtime::codes::VectorQuery;
use crate::storage::*;

/// How many of a memory's closest matches it is compared with.
pub(super) const NEIGHBORS: usize = 6;
/// Closest matches read to find [`NEIGHBORS`] that may be compared (rules, external and hidden
/// memories, and events of another day may not).
const FETCH: usize = 4 * NEIGHBORS;

/// Looks up closest matches in one snapshot.
pub(crate) struct Finder<'a> {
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
        let spaces = txn.spaces()?;
        let Some(space) = embedder.space().find_space(&spaces, false).cloned() else {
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
    pub fn nearest(&self, m: &Memory) -> Result<Option<Vec<Memory>>, ApiError> {
        let codes = self.txn.codes_of(self.space.id, &[m.rid])?;
        let rows: Vec<VecRid> = codes.into_iter().map(|(_, c)| c.rid).collect();
        let Some(vector) = self.txn.vectors(self.space.id, &rows)?.into_iter().next() else {
            return Ok(None);
        };
        self.around(m, &vector.vec, -1.0).map(Some)
    }

    /// The same for a memory whose `vector` isn't stored yet, and only what is at least so much `alike`.
    pub fn around(&self, m: &Memory, vector: &[f32], alike: f32) -> Result<Vec<Memory>, ApiError> {
        let query = VectorQuery {
            space: &self.space.name,
            vector,
            k: FETCH + 1,
            filter: &self.filter,
            deep: true,
            max_candidates: 0,
        };
        let hits = self.engine.codes.search(self.agent, self.txn, &query)?.unwrap_or_default();
        let rids: Vec<MemRid> = hits.iter().filter(|h| h.1 >= alike && h.0 != m.rid).map(|h| h.0).collect();
        let mut found: HashMap<MemRid, Memory> = self.visible(&rids)?.into_iter().map(|n| (n.rid, n)).collect();
        Ok(rids
            .iter()
            .filter_map(|rid| found.remove(rid))
            .filter(|n| eligible(n) && comparable(m, n))
            .take(NEIGHBORS)
            .collect())
    }
}
