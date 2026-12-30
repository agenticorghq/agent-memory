//! Who said what a memory quotes. "I prefer tea" keeps its words, and the person who said it is the
//! memory's `author` mention. Whoever reads the words also needs the name: the embedder, the verifier,
//! the comparison of two memories, and the agent that gets them from Recall.

use std::borrow::Cow;
use std::collections::HashMap;

use agent_memory_proto::v1::MentionRole;

use crate::sanitize::for_render;
use crate::storage::{MemRid, Memory, Mention, NodeRid, ReadTxn, StoreError};
use crate::text::normalize_gist;

/// The people who said these memories, by their current names. Empty for memories nobody is known to have said.
#[derive(Debug, Clone, Default)]
pub(crate) struct SaidBy(HashMap<MemRid, (NodeRid, String)>);

impl SaidBy {
    pub fn load(txn: &dyn ReadTxn, memories: &[MemRid]) -> Result<Self, StoreError> {
        Self::of(txn, &txn.mentions_in(memories)?)
    }

    /// The same from mentions that were read already.
    pub fn of(txn: &dyn ReadTxn, mentions: &[Mention]) -> Result<Self, StoreError> {
        let mut authors: Vec<(MemRid, NodeRid)> = mentions
            .iter()
            .filter(|m| m.role == MentionRole::Author as i32)
            .map(|m| (m.memory, m.node))
            .collect();
        authors.sort_unstable();
        if authors.is_empty() {
            return Ok(Self::default());
        }
        let mut rids: Vec<NodeRid> = authors.iter().map(|a| a.1).collect();
        rids.sort_unstable();
        rids.dedup();
        let names: HashMap<NodeRid, String> = txn.nodes(&rids)?.into_iter().map(|n| (n.rid, n.name)).collect();
        let mut out = HashMap::new();
        for (memory, node) in authors {
            if let Some(name) = names.get(&node).filter(|n| !n.trim().is_empty()) {
                out.entry(memory).or_insert_with(|| (node, name.trim().to_string()));
            }
        }
        Ok(Self(out))
    }

    pub fn name(&self, memory: MemRid) -> Option<&str> {
        self.0.get(&memory).map(|(_, name)| name.as_str())
    }

    /// The memory as its speaker says it: `Marta: I prefer tea`.
    pub fn voice<'a>(&self, m: &'a Memory) -> Cow<'a, str> {
        match self.name(m.rid) {
            Some(name) => Cow::Owned(format!("{name}: {}", m.text)),
            None => Cow::Borrowed(&m.text),
        }
    }

    /// Two memories as they are compared: with names only when two different people said them. What one
    /// person said twice needs none.
    pub fn voices<'a>(&self, a: &'a Memory, b: &'a Memory) -> (Cow<'a, str>, Cow<'a, str>) {
        if self.differ(a, b) {
            (self.voice(a), self.voice(b))
        } else {
            (Cow::Borrowed(&a.text), Cow::Borrowed(&b.text))
        }
    }

    pub fn node(&self, memory: MemRid) -> Option<NodeRid> {
        self.0.get(&memory).map(|(node, _)| *node)
    }

    /// Whether two different people said them.
    pub fn differ(&self, a: &Memory, b: &Memory) -> bool {
        matches!((self.0.get(&a.rid), self.0.get(&b.rid)), (Some(x), Some(y)) if x.0 != y.0)
    }

    /// Whether they are the same sentence in one voice.
    pub fn repeats(&self, a: &Memory, b: &Memory) -> bool {
        self.one_voice(a, b) && normalize_gist(&a.text) == normalize_gist(&b.text)
    }

    /// Whether one person said both, or nobody is known to have said either.
    pub fn one_voice(&self, a: &Memory, b: &Memory) -> bool {
        self.node(a.rid) == self.node(b.rid)
    }

    /// A line that shows the memory, with who said it.
    pub fn sign(&self, memory: MemRid, line: String) -> String {
        match self.note(memory) {
            Some(note) => format!("{line} {note}"),
            None => line,
        }
    }

    /// What a reader is told after the words: `(said by Marta)`.
    pub fn note(&self, memory: MemRid) -> Option<String> {
        self.name(memory).map(|name| format!("(said by {})", for_render(name)))
    }
}
