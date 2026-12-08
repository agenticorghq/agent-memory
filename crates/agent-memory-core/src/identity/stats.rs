//! `entity_stats` (storage §7.4): per-entity aggregates behind `about`'s relationship and
//! appraisal sections. The link stage folds each memory in once, when it is linked: its mentions,
//! first and last instants, valence and salience and emotion label as appraised then. The table is
//! derived and rebuildable; `about` falls back to the entity's memories when a node has no row.

use crate::error::ApiError;
use crate::model::identity::{EntityStats, EntityStatsDelta};
use crate::storage::*;

/// The stats a set of memories adds up to (the same fold the stage applies, one memory at a time).
pub fn of_memories(mems: &[&Memory]) -> EntityStats {
    let mut s = EntityStats::default();
    for m in mems {
        s.add(&of_memory(m));
    }
    s
}

/// One memory's contribution.
pub fn of_memory(m: &Memory) -> EntityStats {
    let mut d = EntityStats {
        mentions: 1,
        first_at: Some(m.valid_from),
        last_at: Some(m.valid_from),
        valence_sum: m.appraisal.valence,
        valence_n: 1,
        salience_max: m.appraisal.salience,
        ..Default::default()
    };
    let e = m.appraisal.emotion;
    if (1..=7).contains(&e) {
        d.emotions[(e - 1) as usize] += 1;
    }
    d
}

/// Folds a linked memory into the stats of every entity it mentions (rules do not count).
pub fn on_linked(txn: &mut dyn WriteTxn, m: &Memory) -> Result<(), ApiError> {
    if m.is_rule() {
        return Ok(());
    }
    let mut nodes: Vec<NodeRid> = txn.mentions_in(&[m.rid])?.into_iter().map(|x| x.node).collect();
    nodes.sort();
    nodes.dedup();
    if nodes.is_empty() {
        return Ok(());
    }
    let delta = of_memory(m);
    let deltas: Vec<EntityStatsDelta> = nodes
        .into_iter()
        .map(|node| EntityStatsDelta {
            node,
            delta: delta.clone(),
        })
        .collect();
    txn.put_entity_stats(&deltas)?;
    Ok(())
}
