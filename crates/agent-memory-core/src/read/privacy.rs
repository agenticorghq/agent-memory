//! The current person-forget fence for automatically surfaced content.
//!
//! The request publishes the fence with the forget job. Both the original node and its
//! placeholder are hidden while rows move. Completed jobs keep the placeholder fenced, so a
//! pseudonymized record remains available for explicit inspection without entering recall.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use crate::forget_person::{forms_of, Checkpoint, Step};
use crate::model::forget::privacy_epoch;
use crate::read::walk::RuleNodes;
use crate::storage::{Direction, EpisodeMessage, EpisodeRid, ForgetState, LinkType, MemRid, Memory, NodeRid, ReadTxn, Store, StoreError};
use crate::text::{contains_any, find_spans, fold};

const SOURCE_DEPTH: usize = 4;
const SOURCE_FANOUT: u32 = 32;
const SOURCE_NODES: usize = 2_048;

#[derive(Clone, Default)]
pub struct Privacy {
    epoch: Option<u64>,
    explicit_inspection: bool,
    nodes: HashSet<NodeRid>,
    completed: HashSet<NodeRid>,
    forms: Vec<(Option<NodeRid>, String)>,
    folded: Vec<String>,
}

impl Privacy {
    pub fn load(txn: &dyn ReadTxn) -> Result<Self, StoreError> {
        let epoch = privacy_epoch(txn)?;
        let mut scope = Self { epoch, ..Self::default() };
        if scope.epoch.is_none() {
            return Ok(scope);
        }
        let mut originals = Vec::new();
        let mut placeholders = Vec::new();
        for log in txn.forget_logs()? {
            if let Some(placeholder) = log.placeholder.map(NodeRid) {
                placeholders.push(placeholder);
                scope.nodes.insert(placeholder);
                if log.state == ForgetState::Completed {
                    scope.completed.insert(placeholder);
                }
            }
            scope.forms.extend(log.label.map(|label| (log.placeholder.map(NodeRid), label)));
            if let Some(cp) = log
                .checkpoint
                .as_deref()
                .and_then(Checkpoint::parse)
                .filter(|cp| cp.step != Step::Cleanup)
            {
                let original = NodeRid(cp.node);
                originals.push(original);
                originals.extend(txn.merged_members(original)?);
                scope.nodes.insert(original);
            }
        }
        scope.nodes.extend(originals.iter().copied());
        scope.completed.retain(|node| !originals.contains(node));
        for n in txn.nodes(&originals)? {
            scope.forms.extend(forms_of(&n).into_iter().map(|form| (None, form)));
            scope.forms.push((None, n.id.hyphenated()));
        }
        for n in txn.nodes(&placeholders)? {
            scope.forms.push((Some(n.rid), n.r#ref));
            scope.forms.push((Some(n.rid), n.id.hyphenated()));
        }
        scope.forms.retain(|(_, form)| !form.is_empty());
        scope.forms.sort_unstable();
        scope.forms.dedup();
        scope.folded = scope.forms.iter().map(|(_, f)| fold(f)).collect();
        Ok(scope)
    }

    /// Compare to a fresh store snapshot before publishing work from an older snapshot.
    pub fn is_current(&self, txn: &dyn ReadTxn) -> Result<bool, StoreError> {
        Ok(self.epoch == privacy_epoch(txn)?)
    }

    /// Check the fence and obtain the response revision in one fresh
    /// snapshot. The caller must release the evidence snapshot first.
    /// No reader survives a retry, even with a one-connection store.
    pub(super) fn validated_revision(&self, store: &dyn Store) -> Result<Option<u64>, StoreError> {
        let latest = store.read()?;
        if !self.is_current(latest.as_ref())? {
            return Ok(None);
        }
        Ok(Some(latest.revision()?.0))
    }

    pub(super) fn epoch(&self) -> Option<u64> {
        self.epoch
    }

    pub(super) fn cache_key(&self) -> (Option<u64>, bool) {
        (self.epoch, self.explicit_inspection)
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.forms.is_empty()
    }

    /// Constrain a retrieval to its resolved identities while keeping the current forget fence.
    pub(super) fn with_hidden_nodes(&self, nodes: &HashSet<NodeRid>) -> Cow<'_, Self> {
        if nodes.is_empty() {
            return Cow::Borrowed(self);
        }
        let mut scope = self.clone();
        scope.nodes.extend(nodes);
        Cow::Owned(scope)
    }

    pub fn hides_node(&self, node: NodeRid) -> bool {
        self.nodes.contains(&node)
    }

    pub(super) fn hides_memory_endpoints(&self, memory: &Memory) -> bool {
        [memory.subject_rid, memory.object_rid]
            .into_iter()
            .flatten()
            .any(|rid| self.hides_node(rid))
    }

    pub fn is_completed_placeholder(&self, node: NodeRid) -> bool {
        self.completed.contains(&node)
    }

    /// Explicit About may inspect this completed pseudonym while respecting other forgets.
    pub fn for_placeholder_inspection(&self, node: NodeRid) -> Self {
        self.allow_placeholders(|owner| owner == node)
    }

    /// Direct inspection still honors requests whose pseudonymization has not finished.
    pub fn for_explicit_inspection(&self) -> Self {
        self.allow_placeholders(|_| true)
    }

    fn allow_placeholders(&self, allows: impl Fn(NodeRid) -> bool) -> Self {
        let allowed = |node| self.completed.contains(&node) && allows(node);
        let mut scope = self.clone();
        scope.explicit_inspection = true;
        scope.nodes.retain(|&node| !allowed(node));
        scope.forms.retain(|(owner, _)| !owner.is_some_and(allowed));
        scope.folded = scope.forms.iter().map(|(_, f)| fold(f)).collect();
        scope
    }

    pub fn hides_text(&self, text: &str) -> bool {
        if self.forms.is_empty() || !contains_any(text, &self.folded) {
            return false;
        }
        let forms: Vec<&str> = self.forms.iter().map(|(_, f)| f.as_str()).collect();
        !find_spans(text, &forms).is_empty()
    }

    pub fn filter_rules(&self, txn: &dyn ReadTxn, mut rules: Vec<RuleNodes>) -> Result<Vec<RuleNodes>, StoreError> {
        if self.is_empty() {
            return Ok(rules);
        }
        let rids: Vec<MemRid> = rules.iter().map(|r| r.rule.rid).collect();
        let hidden = self.hidden_memories(txn, &rids)?;
        rules.retain(|r| {
            !hidden.contains(&r.rule.rid)
                && !r.rule.rule_key.as_deref().is_some_and(|key| self.hides_text(key))
                && !self.hides_text(&r.target_name)
                && !r.applies_name.as_deref().is_some_and(|name| self.hides_text(name))
        });
        Ok(rules)
    }

    /// Read current provenance regardless of the candidate's effective or knowledge time.
    pub fn hidden_memories(&self, txn: &dyn ReadTxn, rids: &[MemRid]) -> Result<HashSet<MemRid>, StoreError> {
        if self.is_empty() || rids.is_empty() {
            return Ok(HashSet::new());
        }
        let mut hidden = self.directly_hidden_memories(txn, rids)?;
        let requested: HashSet<MemRid> = rids.iter().copied().collect();
        let mut visited = requested.clone();
        let mut frontier: Vec<MemRid> = requested.difference(&hidden).copied().collect();
        let budget = requested.len().saturating_add(SOURCE_NODES);
        let mut dependents: HashMap<MemRid, Vec<MemRid>> = HashMap::new();
        for depth in 0..=SOURCE_DEPTH {
            if frontier.is_empty() {
                break;
            }
            frontier.sort_unstable();
            let links = txn.links(&frontier, Direction::Out, Some(&[LinkType::DerivedFrom]), SOURCE_FANOUT + 1)?;
            let mut fanout = HashMap::new();
            let mut next = Vec::new();
            for link in links {
                let count = fanout.entry(link.from).or_insert(0u32);
                *count += 1;
                let new_source = !visited.contains(&link.to);
                if *count > SOURCE_FANOUT || (new_source && (depth == SOURCE_DEPTH || visited.len() >= budget)) {
                    // This derivative has a source outside the verification window.
                    hidden.insert(link.from);
                    continue;
                }
                dependents.entry(link.to).or_default().push(link.from);
                if new_source {
                    visited.insert(link.to);
                    next.push(link.to);
                }
            }
            hidden.extend(self.directly_hidden_memories(txn, &next)?);
            next.retain(|rid| !hidden.contains(rid));
            frontier = next;
        }
        let mut queue: Vec<MemRid> = hidden.iter().copied().collect();
        while let Some(source) = queue.pop() {
            for rid in dependents.remove(&source).into_iter().flatten() {
                if hidden.insert(rid) {
                    queue.push(rid);
                }
            }
        }
        hidden.retain(|rid| requested.contains(rid));
        Ok(hidden)
    }

    fn directly_hidden_memories(&self, txn: &dyn ReadTxn, rids: &[MemRid]) -> Result<HashSet<MemRid>, StoreError> {
        if rids.is_empty() {
            return Ok(HashSet::new());
        }
        let mut hidden: HashSet<MemRid> = txn
            .mentions_in(rids)?
            .into_iter()
            .filter(|m| self.hides_node(m.node))
            .map(|m| m.memory)
            .collect();
        for m in txn.memories(rids)? {
            let matched = self.hides_text(&m.text)
                || self.hides_text(&m.search_extra)
                || m.triple
                    .as_ref()
                    .is_some_and(|t| self.hides_text(&t.subject) || self.hides_text(&t.object))
                || m.tags.iter().any(|tag| self.hides_text(tag));
            if self.hides_memory_endpoints(&m) || matched {
                hidden.insert(m.rid);
            }
        }
        for (rid, detail) in txn.details(rids)? {
            if self.hides_text(&detail) {
                hidden.insert(rid);
            }
        }
        for (rid, hints) in txn.link_hints(rids)? {
            if hints.about.iter().any(|a| self.hides_text(a)) {
                hidden.insert(rid);
            }
        }
        let mut private_messages = HashMap::new();
        for e in txn.evidence_of(rids)?.into_iter().chain(txn.linked_messages_of(rids)?) {
            if let std::collections::hash_map::Entry::Vacant(slot) = private_messages.entry(e.episode) {
                let seqs = match txn.episode(e.episode)? {
                    Some((_, messages)) => self.directly_hidden_messages(txn, e.episode, &messages)?,
                    None => HashSet::new(),
                };
                slot.insert(seqs);
            }
            if private_messages[&e.episode].contains(&e.seq) {
                hidden.insert(e.memory);
            }
        }
        Ok(hidden)
    }

    pub fn hidden_episode_messages(
        &self,
        txn: &dyn ReadTxn,
        episode: EpisodeRid,
        messages: &[EpisodeMessage],
    ) -> Result<HashSet<u32>, StoreError> {
        if self.is_empty() || messages.is_empty() {
            return Ok(HashSet::new());
        }
        let mut hidden = self.directly_hidden_messages(txn, episode, messages)?;
        let rids: Vec<MemRid> = messages.iter().flat_map(|m| m.memories.iter().copied()).collect();
        let hidden_memories = self.hidden_memories(txn, &rids)?;
        hidden.extend(
            messages
                .iter()
                .filter(|m| m.memories.iter().any(|r| hidden_memories.contains(r)))
                .map(|m| m.seq),
        );
        Ok(hidden)
    }

    fn directly_hidden_messages(
        &self,
        txn: &dyn ReadTxn,
        episode: EpisodeRid,
        messages: &[EpisodeMessage],
    ) -> Result<HashSet<u32>, StoreError> {
        let mut hidden: HashSet<u32> = txn
            .message_authors(episode)?
            .into_iter()
            .filter(|(_, node)| self.hides_node(*node))
            .map(|(seq, _)| seq)
            .collect();
        hidden.extend(
            messages
                .iter()
                .filter(|m| self.hides_text(&m.text) || m.name.as_deref().is_some_and(|name| self.hides_text(name)))
                .map(|m| m.seq),
        );
        Ok(hidden)
    }
}
