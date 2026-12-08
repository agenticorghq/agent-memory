//! The identity layer (P1b B6; model §8, interfaces §8.15, recall §9): the self-model rendered
//! from the core memories, the admin's edits and reverts with their lineage and change feed, and
//! `entity_stats` for the relationship and appraisal sections of `about`. Emergent formation and
//! evolution stay in P3b.

pub mod edit;
pub mod ops;
pub mod self_model;
pub mod stats;
pub mod wire;
