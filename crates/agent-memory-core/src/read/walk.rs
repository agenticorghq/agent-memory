//! The conflict walk (recall §7, AM-ADR-55) and rule delivery (recall §8, AM-ADR-56).
//!
//! The walk is breadth-first over states `(node, clean)` from the start nodes, along every current
//! structural out-edge (no per-node cap), the caller's proposed edges, and `RENAMED_TO` edges in
//! reverse (rendered `RENAMED_FROM`). `clean` means every edge so far is block-capable: not
//! external-trust, not on probation or suspect (stale sources are P2); proposed edges are clean.
//! Each state is visited once with one parent, so a node is reached at most twice and a short
//! untrusted path never hides a longer trusted one. The walk stops, truncated, when 5,000 nodes
//! are visited or 20,000 edges read; `max_depth` bounds the question, not the walk's honesty.
//!
//! Rules are delivered (by `recall` and `about`) when their target or `applies_to` is a seed, or
//! their target is reached by the walk from the seeds; conflicts are forbid rules whose target the
//! walk reached.

use std::collections::{HashMap, HashSet};

use agent_memory_proto::v1::{self as wire, MentionRole, RuleVia, Severity};

use crate::model::enums::{Polarity, Status, Trust};
use crate::model::predicates::BUILTIN;
use crate::read::privacy::Privacy;
use crate::storage::*;

// SPEC: "5,000 nodes are visited" is read as distinct nodes reached (starts included), not
// states (a node reached clean and not clean counts once).
/// Walk caps (recall §7).
pub const MAX_NODES: usize = 5_000;
pub const MAX_EDGES: usize = 20_000;
/// Frontier nodes per edge query.
const CHUNK: usize = 64;

/// A node of the walk: a stored node, or a name known only from a proposed edge.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    Node(NodeRid),
    Virtual(String),
}

/// A hypothetical edge from `check`'s input, resolved to walk keys.
#[derive(Debug, Clone)]
pub struct Proposed {
    pub subject: Key,
    pub predicate: String,
    pub object: Key,
}

#[derive(Debug, Clone)]
struct State {
    key: Key,
    clean: bool,
    depth: u32,
    parent: Option<usize>,
    predicate: String,
    untrusted: bool,
    proposed: bool,
}

/// The states reached by a walk.
#[derive(Debug, Default)]
pub struct Walk {
    states: Vec<State>,
    index: HashMap<(Key, bool), usize>,
    pub truncated: bool,
    /// Display names of the keys on paths (nodes by name, virtual keys as written).
    names: HashMap<Key, String>,
}

/// A reached target: the path from a start, and how trustworthy it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Reach {
    pub path: Vec<String>,
    pub depth: u32,
    pub clean: bool,
    pub untrusted: bool,
    pub proposed: bool,
}

/// The structural predicates `check` walks (`in_check = 1`).
pub fn structural() -> Vec<String> {
    BUILTIN.iter().filter(|p| p.in_check).map(|p| p.name.to_string()).collect()
}

// SPEC: recall §7 also makes stale-sourced edges not block-capable; `Edge` carries no stale flag
// and sources are P2, so E1b judges trust and status only.
fn block_capable(e: &Edge) -> bool {
    e.trust != Trust::External && e.status == Status::Active
}

impl Walk {
    fn add(&mut self, s: State) -> Option<usize> {
        let k = (s.key.clone(), s.clean);
        if self.index.contains_key(&k) {
            return None;
        }
        let i = self.states.len();
        self.index.insert(k, i);
        self.states.push(s);
        Some(i)
    }

    /// Distinct nodes visited.
    pub fn nodes(&self) -> usize {
        self.states.iter().map(|s| &s.key).collect::<HashSet<_>>().len()
    }

    /// How a key was reached: the clean state's path if it was reached clean, else the other.
    pub fn reach(&self, key: &Key) -> Option<Reach> {
        let i = self
            .index
            .get(&(key.clone(), true))
            .or_else(|| self.index.get(&(key.clone(), false)))?;
        let mut chain = vec![*i];
        while let Some(p) = self.states[*chain.last()?].parent {
            chain.push(p);
        }
        chain.reverse();
        let mut path = Vec::new();
        let (mut untrusted, mut proposed) = (false, false);
        for (n, &si) in chain.iter().enumerate() {
            let s = &self.states[si];
            if n > 0 {
                path.push(s.predicate.clone());
                untrusted |= s.untrusted;
                proposed |= s.proposed;
            }
            path.push(self.names.get(&s.key).cloned().unwrap_or_default());
        }
        let s = &self.states[*i];
        Some(Reach {
            path,
            depth: s.depth,
            clean: s.clean,
            untrusted,
            proposed,
        })
    }
}

/// Walks from `starts` (in order: earlier starts win ties) to `max_depth`.
pub fn walk(
    txn: &dyn ReadTxn,
    f: &MemoryFilter,
    starts: &[(Key, String)],
    proposed: &[Proposed],
    max_depth: u32,
) -> Result<Walk, StoreError> {
    walk_scoped(txn, f, starts, proposed, max_depth, &Privacy::default())
}

/// Excludes references to forgotten people and their private evidence before traversing a hop.
pub fn walk_scoped(
    txn: &dyn ReadTxn,
    f: &MemoryFilter,
    starts: &[(Key, String)],
    proposed: &[Proposed],
    max_depth: u32,
    privacy: &Privacy,
) -> Result<Walk, StoreError> {
    let mut w = Walk::default();
    let preds = structural();
    let renamed = vec!["RENAMED_TO".to_string()];
    let mut frontier = Vec::new();
    for (k, name) in starts {
        if matches!(k, Key::Node(node) if privacy.hides_node(*node)) || privacy.hides_text(name) {
            continue;
        }
        w.names.entry(k.clone()).or_insert_with(|| name.clone());
        if let Some(i) = w.add(State {
            key: k.clone(),
            clean: true,
            depth: 0,
            parent: None,
            predicate: String::new(),
            untrusted: false,
            proposed: false,
        }) {
            frontier.push(i);
        }
    }
    for p in proposed {
        for k in [&p.subject, &p.object] {
            if let Key::Virtual(n) = k {
                w.names.entry(k.clone()).or_insert_with(|| n.clone());
            }
        }
    }
    let mut visited: HashSet<Key> = w.states.iter().map(|s| s.key.clone()).collect();
    let mut edges_read = 0usize;
    'depth: for depth in 1..=max_depth {
        let mut nodes: Vec<NodeRid> = frontier
            .iter()
            .filter_map(|&i| match &w.states[i].key {
                Key::Node(n) => Some(*n),
                Key::Virtual(_) => None,
            })
            .collect();
        nodes.sort();
        nodes.dedup();
        // Out-edges (and reversed renames) per node, in the backend's order.
        let mut out: HashMap<NodeRid, Vec<(Key, String, bool, bool)>> = HashMap::new();
        for chunk in nodes.chunks(CHUNK) {
            let fwd = txn.edges(f, chunk, Some(&preds), Direction::Out, None)?;
            let back = txn.edges(f, chunk, Some(&renamed), Direction::In, None)?;
            edges_read += fwd.len() + back.len();
            let hidden = if privacy.is_empty() {
                HashSet::new()
            } else {
                let rids: Vec<MemRid> = fwd.iter().chain(&back).map(|e| e.memory).collect();
                privacy.hidden_memories(txn, &rids)?
            };
            let visible = |e: &Edge| !privacy.hides_node(e.subject) && !privacy.hides_node(e.object) && !hidden.contains(&e.memory);
            for e in fwd.into_iter().filter(visible) {
                out.entry(e.subject).or_default().push((
                    Key::Node(e.object),
                    e.predicate.clone(),
                    block_capable(&e),
                    e.trust == Trust::External,
                ));
            }
            for e in back.into_iter().filter(visible) {
                out.entry(e.object).or_default().push((
                    Key::Node(e.subject),
                    "RENAMED_FROM".into(),
                    block_capable(&e),
                    e.trust == Trust::External,
                ));
            }
            if edges_read >= MAX_EDGES {
                w.truncated = true;
            }
        }
        let mut next = Vec::new();
        for &si in &frontier {
            let s = w.states[si].clone();
            let mut steps: Vec<(Key, String, bool, bool, bool)> = Vec::new();
            for p in proposed.iter().filter(|p| p.subject == s.key) {
                steps.push((p.object.clone(), p.predicate.clone(), true, false, true));
            }
            if let Key::Node(n) = &s.key {
                for (k, pred, clean, ext) in out.get(n).into_iter().flatten() {
                    steps.push((k.clone(), pred.clone(), *clean, *ext, false));
                }
            }
            for (k, pred, edge_clean, ext, prop) in steps {
                if matches!(&k, Key::Node(node) if privacy.hides_node(*node))
                    || matches!(&k, Key::Virtual(name) if privacy.hides_text(name))
                {
                    continue;
                }
                let added = w.add(State {
                    key: k.clone(),
                    clean: s.clean && edge_clean,
                    depth,
                    parent: Some(si),
                    predicate: pred,
                    untrusted: ext,
                    proposed: prop,
                });
                if let Some(i) = added {
                    next.push(i);
                    if visited.insert(k) && visited.len() >= MAX_NODES {
                        w.truncated = true;
                        break 'depth;
                    }
                }
            }
        }
        if w.truncated {
            break;
        }
        frontier = next;
        if frontier.is_empty() {
            break;
        }
    }
    let rids: Vec<NodeRid> = w
        .states
        .iter()
        .filter_map(|s| match &s.key {
            Key::Node(n) if !w.names.contains_key(&s.key) => Some(*n),
            _ => None,
        })
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    for n in txn.nodes(&rids)? {
        if !privacy.hides_text(&n.name) {
            w.names.insert(Key::Node(n.rid), n.name);
        }
    }
    Ok(w)
}

/// A rule with its target and `applies_to` nodes (its mention edges: object and subject).
#[derive(Debug, Clone)]
pub struct RuleNodes {
    pub rule: Memory,
    pub target: Option<NodeRid>,
    pub applies_to: Option<NodeRid>,
    pub target_name: String,
    pub applies_name: Option<String>,
}

/// The rules in force at `t`: active and proposed (unconfirmed suggestions), current.
pub fn rules_at(txn: &dyn ReadTxn, t: Millis) -> Result<Vec<RuleNodes>, StoreError> {
    let mut rules: Vec<Memory> = txn
        .rules(None)?
        .into_iter()
        .filter(|r| matches!(r.status, Status::Active | Status::Proposed) && r.valid_at(t))
        .collect();
    rules.sort_by(|a, b| a.recorded_at.cmp(&b.recorded_at).then_with(|| a.r#ref.cmp(&b.r#ref)));
    let mentions = txn.mentions_in(&rules.iter().map(|r| r.rid).collect::<Vec<_>>())?;
    let mut rids: Vec<NodeRid> = mentions.iter().map(|m| m.node).collect();
    rids.sort();
    rids.dedup();
    let nodes: HashMap<NodeRid, String> = txn.nodes(&rids)?.into_iter().map(|n| (n.rid, n.name)).collect();
    Ok(rules
        .into_iter()
        .map(|rule| {
            let end = |role: MentionRole| {
                mentions
                    .iter()
                    .find(|m| m.memory == rule.rid && m.role == role as i32)
                    .map(|m| m.node)
            };
            let (target, applies_to) = (end(MentionRole::Object), end(MentionRole::Subject));
            RuleNodes {
                target_name: target.and_then(|t| nodes.get(&t).cloned()).unwrap_or_default(),
                applies_name: applies_to.and_then(|a| nodes.get(&a).cloned()),
                rule,
                target,
                applies_to,
            }
        })
        .collect())
}

/// Whether two delivered rules contradict: one requires and one forbids the same target
/// (recall §8: both are delivered, with `rule_contradiction`).
pub fn contradiction(delivered: &[Delivery]) -> bool {
    delivered.iter().any(|a| {
        delivered.iter().any(|b| {
            a.rule.target.is_some()
                && a.rule.target == b.rule.target
                && a.rule.rule.polarity == Some(crate::model::enums::Polarity::Forbid)
                && b.rule.rule.polarity == Some(crate::model::enums::Polarity::Require)
        })
    })
}

/// A delivered rule with its delivery path (for ordering and rendering).
#[derive(Debug, Clone)]
pub struct Delivery {
    pub rule: RuleNodes,
    pub via: RuleVia,
    pub path: Vec<String>,
}

impl Delivery {
    pub fn to_wire(&self) -> wire::DeliveredRule {
        let r = &self.rule.rule;
        wire::DeliveredRule {
            r#ref: r.r#ref.clone(),
            polarity: r.polarity.map(|p| p.to_wire()).unwrap_or(0),
            via: self.via as i32,
            path: self.path.clone(),
            text: r.text.clone(),
            scope: r.rule_scope.map(|s| s.to_wire()).unwrap_or(0),
            key: r.rule_key.clone(),
            proposed: r.status == Status::Proposed,
        }
    }
}

// SPEC: recall §8 says rules are typed "in delivery order" without defining it; E1b delivers the
// rules matched by a seed (target, then applies_to) first, then the rules reached by the walk by
// path length, each group in rule order (recorded_at, ref).
/// The rules delivered for `seeds` (explicit, spotted and touched only, AM-ADR-56) and the walk
/// from them.
pub fn deliver(rules: &[RuleNodes], seeds: &[NodeRid], w: &Walk) -> Vec<Delivery> {
    let mut direct = Vec::new();
    let mut by_path = Vec::new();
    for r in rules {
        if r.target.is_some_and(|t| seeds.contains(&t)) {
            direct.push(Delivery {
                rule: r.clone(),
                via: RuleVia::Target,
                path: vec![],
            });
        } else if r.applies_to.is_some_and(|a| seeds.contains(&a)) {
            direct.push(Delivery {
                rule: r.clone(),
                via: RuleVia::AppliesTo,
                path: vec![],
            });
        } else if let Some(reach) = r.target.and_then(|t| w.reach(&Key::Node(t))) {
            by_path.push((
                reach.depth,
                Delivery {
                    rule: r.clone(),
                    via: RuleVia::Path,
                    path: reach.path,
                },
            ));
        }
    }
    by_path.sort_by_key(|(d, _)| *d);
    direct.extend(by_path.into_iter().map(|(_, d)| d));
    direct
}

/// The conflicts of a walk: one per forbid rule whose target was reached (depth 0 included).
pub fn conflicts(rules: &[RuleNodes], w: &Walk) -> Vec<wire::Conflict> {
    let mut out: Vec<(bool, u32, wire::Conflict)> = Vec::new();
    for r in rules.iter().filter(|r| r.rule.polarity == Some(Polarity::Forbid)) {
        let Some(reach) = r.target.and_then(|t| w.reach(&Key::Node(t))) else {
            continue;
        };
        let block = r.rule.status == Status::Active && reach.clean;
        out.push((
            block,
            reach.depth,
            wire::Conflict {
                rule: r.rule.r#ref.clone(),
                severity: if block { Severity::Block } else { Severity::Warn } as i32,
                rule_text: r.rule.text.clone(),
                path: reach.path,
                via_untrusted: reach.untrusted,
                via_proposed: reach.proposed,
            },
        ));
    }
    // Block before warn, then the rule's ref (interfaces §9).
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.rule.cmp(&b.2.rule)));
    out.into_iter().map(|c| c.2).collect()
}

/// `- BLOCK Docling -REQUIRES_RUNTIME-> Python_Runtime (rule m-3f9a1c2b7d)`.
pub fn conflict_line(c: &wire::Conflict) -> String {
    let sev = if c.severity == Severity::Block as i32 { "BLOCK" } else { "WARN" };
    format!("{sev} {} (rule {})", path_text(&c.path), c.rule)
}

/// `A -PRED-> B -PRED-> C`.
pub fn path_text(path: &[String]) -> String {
    let mut s = String::new();
    for (i, p) in path.iter().enumerate() {
        if i % 2 == 0 {
            s.push_str(&crate::sanitize::for_render(p));
        } else {
            s.push_str(&format!(" -{p}-> "));
        }
    }
    s
}
