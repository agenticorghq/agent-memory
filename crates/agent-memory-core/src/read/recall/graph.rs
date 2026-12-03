//! The graph generator G of `recall` (recall §3.1): spreading activation from the seeds.
//!
//! A seed node `n` with weight `W_n` passes `W_n · r(role) / ln(e + fan(n))` to each memory that
//! mentions it (role weights: subject 1.0, author 0.8, object 0.8, mention 0.6, source 0.5;
//! `fan(n)` the node's current mention count), reading at most the 32 most recent and the 32 most
//! salient mentions per node (H8, H9). One claim-edge hop passes `0.5 · W_n` to each neighbouring
//! node (at most 32 per node), which spreads in turn. Memories mentioning several seeds accumulate.
//! At most 2,000 mentions are visited.

use std::collections::{HashMap, HashSet};

use agent_memory_proto::v1::MentionRole;

use crate::storage::*;

/// Mentions read per node and order (H8, H9).
pub const PER_NODE: u32 = 32;
/// Neighbours per node on the claim-edge hop.
pub const NEIGHBOURS: usize = 32;
/// Mentions visited at most.
pub const MAX_MENTIONS: usize = 2_000;

/// A seed with its weight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seed {
    pub node: NodeRid,
    pub weight: f64,
}

/// The weight of a mention role.
pub fn role_weight(role: i32) -> f64 {
    match MentionRole::try_from(role) {
        Ok(MentionRole::Subject) => 1.0,
        Ok(MentionRole::Author) | Ok(MentionRole::Object) => 0.8,
        Ok(MentionRole::Mention) => 0.6,
        Ok(MentionRole::Source) => 0.5,
        _ => 0.5,
    }
}

/// Spreads activation from `seeds`; returns memories with their activation, highest first.
pub fn spread(txn: &dyn ReadTxn, f: &MemoryFilter, seeds: &[Seed], limit: usize) -> Result<Vec<(MemRid, f64)>, StoreError> {
    let mut weights: Vec<(NodeRid, f64)> = Vec::new();
    let add = |n: NodeRid, w: f64, weights: &mut Vec<(NodeRid, f64)>| match weights.iter_mut().find(|x| x.0 == n) {
        Some(x) => x.1 += w,
        None => weights.push((n, w)),
    };
    for s in seeds {
        add(s.node, s.weight, &mut weights);
    }
    for s in seeds {
        let edges = txn.edges(f, &[s.node], None, Direction::Both, Some(PER_NODE))?;
        let mut seen = HashSet::new();
        for e in edges {
            let other = if e.subject == s.node { e.object } else { e.subject };
            if other != s.node && seen.insert(other) && seen.len() <= NEIGHBOURS {
                add(other, 0.5 * s.weight, &mut weights);
            }
        }
    }
    weights.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut activation: HashMap<MemRid, f64> = HashMap::new();
    let mut visited = 0usize;
    'nodes: for (node, w) in weights {
        let recent = txn.mentions_of(node, MentionOrder::Recent, f, PER_NODE)?;
        let fan = recent.total as f64;
        let salient = if recent.total > u64::from(PER_NODE) {
            txn.mentions_of(node, MentionOrder::Salient, f, PER_NODE)?.items
        } else {
            vec![]
        };
        let mut seen = HashSet::new();
        for m in recent.items.into_iter().chain(salient) {
            if !seen.insert((m.memory, m.role)) {
                continue;
            }
            visited += 1;
            *activation.entry(m.memory).or_default() += w * role_weight(m.role) / (std::f64::consts::E + fan).ln();
            if visited >= MAX_MENTIONS {
                break 'nodes;
            }
        }
    }
    let mut out: Vec<(MemRid, f64)> = activation.into_iter().collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    out.truncate(limit);
    Ok(out)
}
