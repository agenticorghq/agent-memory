use std::collections::HashSet;

use agent_memory_proto::v1::ResolvedBy;

use crate::model::enums::{RuleScope, Status};
use crate::read::entities::{resolve, spot_matches, Resolved};
use crate::read::privacy::Privacy;
use crate::read::walk::RuleNodes;
use crate::storage::{Node, NodeRid, ReadTxn, StoreError};

/// Explicit, spotted and touched entities can deliver scoped rules.
#[derive(Default)]
pub(super) struct SeedSet {
    pub seeds: Vec<(Node, f64)>,
    pub named: Vec<NodeRid>,
    /// A unique identity spotted in the question, excluding session and tool focus.
    pub mentioned: Option<NodeRid>,
    pub excluded: HashSet<NodeRid>,
    pub ambiguous: bool,
}

impl SeedSet {
    pub fn resolve(
        txn: &dyn ReadTxn,
        query: &str,
        about: &[String],
        touched: &[String],
        workspace: Option<Node>,
        privacy: &Privacy,
    ) -> Result<Self, StoreError> {
        let mut set = Self::default();
        if let Some(node) = workspace {
            set.add(node, 1.0);
        }
        let mut pins = HashSet::new();
        let mut ambiguous_about = Vec::new();
        for name in about {
            match resolve(txn, name)? {
                Resolved::One(node, by) if !privacy.hides_node(node.rid) => {
                    if matches!(by, ResolvedBy::Ref | ResolvedBy::Identity) {
                        pins.insert(node.rid);
                    }
                    set.add(*node, 1.0);
                }
                Resolved::Ambiguous(nodes) => ambiguous_about.push(nodes),
                _ => {}
            }
        }
        for matches in ambiguous_about {
            if let Some(node) = set.select(matches, &pins, privacy) {
                set.add(node, 1.0);
            }
        }
        set.named = set.seeds.iter().map(|(node, _)| node.rid).collect();
        let mut spotted = HashSet::new();
        for matches in spot_matches(txn, query)? {
            if let Some(node) = set.select(matches, &pins, privacy) {
                if spotted.len() < 16 && spotted.insert(node.rid) {
                    set.add(node, 0.7);
                }
            }
        }
        if spotted.len() == 1 {
            set.mentioned = spotted.into_iter().next();
        }
        for name in touched {
            let node = match resolve(txn, name)? {
                Resolved::One(node, _) => Some(*node),
                Resolved::Ambiguous(nodes) => set.select(nodes, &pins, privacy),
                Resolved::NotFound => None,
            };
            if let Some(node) = node {
                set.add(node, 0.5);
            }
        }
        let excluded = &set.excluded;
        set.seeds
            .retain(|(node, _)| !privacy.hides_node(node.rid) && !excluded.contains(&node.rid));
        set.mentioned = set.mentioned.filter(|id| !excluded.contains(id) && !privacy.hides_node(*id));
        set.named.retain(|node| !privacy.hides_node(*node) && !excluded.contains(node));
        Ok(set)
    }

    pub fn retain_rules(&self, txn: &dyn ReadTxn, rules: &mut Vec<RuleNodes>, scope: &Privacy) -> Result<(), StoreError> {
        if self.excluded.is_empty() {
            return Ok(());
        }
        let mandatory = |r: &RuleNodes| r.rule.rule_scope == Some(RuleScope::Always) && r.rule.status == Status::Active;
        let rids: Vec<_> = rules.iter().filter(|r| !mandatory(r)).map(|r| r.rule.rid).collect();
        let hidden = scope.hidden_memories(txn, &rids)?;
        rules.retain(|r| {
            mandatory(r)
                || (!hidden.contains(&r.rule.rid) && ![r.target, r.applies_to].into_iter().flatten().any(|rid| scope.hides_node(rid)))
        });
        Ok(())
    }

    fn select(&mut self, mut matches: Vec<Node>, pins: &HashSet<NodeRid>, privacy: &Privacy) -> Option<Node> {
        matches.retain(|node| !privacy.hides_node(node.rid));
        if matches.len() <= 1 {
            return matches.pop();
        }
        let mut matching_pins = matches.iter().filter(|node| pins.contains(&node.rid));
        let selected = match (matching_pins.next(), matching_pins.next()) {
            (Some(node), None) => Some(node.rid),
            _ => None,
        };
        self.ambiguous |= selected.is_none();
        self.excluded
            .extend(matches.iter().map(|node| node.rid).filter(|rid| Some(*rid) != selected));
        matches.into_iter().find(|node| Some(node.rid) == selected)
    }

    fn add(&mut self, node: Node, weight: f64) {
        match self.seeds.iter_mut().find(|(existing, _)| existing.rid == node.rid) {
            Some(seed) => seed.1 = seed.1.max(weight),
            None => self.seeds.push((node, weight)),
        }
    }
}
