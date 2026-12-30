//! The search over both vectors of a memory: that of its text and that of its aside key.

use std::collections::HashMap;

use super::{Codes, VectorQuery};
use crate::error::ApiError;
use crate::storage::*;

/// A memory that [`Codes::search_keys`] found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyHit {
    pub memory: MemRid,
    /// The higher of its two cosines.
    pub cosine: f32,
    /// The aside key is closer to the query than the memory's own text.
    pub by_aside: bool,
}

impl Codes {
    /// [`Codes::search`] over a space and its aside space (`<space>#aside`, recall §3.1): a memory
    /// scores the higher of its two cosines; the `k` best memories. `Ok(None)` when neither space
    /// exists.
    pub fn search_keys(&self, agent: &AgentId, txn: &dyn ReadTxn, q: &VectorQuery<'_>) -> Result<Option<Vec<KeyHit>>, ApiError> {
        let name = format!("{}{}", q.space, crate::model::vectors::ASIDE_SUFFIX);
        let spaces = txn.spaces()?;
        let main = spaces.iter().find(|s| s.name == q.space);
        let aside = spaces.iter().find(|s| s.name == name);
        if main.is_none() && aside.is_none() {
            return Ok(None);
        }
        // Both indexes take the same changed memories: a status change reaches the aside codes too.
        let pending = self.drain(agent, txn)?;
        let mut best: HashMap<MemRid, KeyHit> = HashMap::new();
        for (space, by_aside) in [(main, false), (aside, true)] {
            let Some(space) = space else { continue };
            for (memory, cosine) in self.search_with(agent, txn, space, q, &pending)? {
                let hit = KeyHit { memory, cosine, by_aside };
                let e = best.entry(memory).or_insert(hit);
                if cosine > e.cosine {
                    *e = hit;
                }
            }
        }
        let mut out: Vec<KeyHit> = best.into_values().collect();
        out.sort_by(|a, b| b.cosine.total_cmp(&a.cosine).then(a.memory.cmp(&b.memory)));
        out.truncate(q.k);
        Ok(Some(out))
    }
}
