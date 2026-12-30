//! Who said something, for telling one person's facts from another's when one of them is deleted: "I prefer tea" is a
//! fact about each who says it.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::error::ApiError;
use crate::pipeline::distill::{voices, Voices, ACTOR};
use crate::pipeline::shorten;
use crate::read::said_by::SaidBy;
use crate::storage::{EpisodeMessage, MemRid, Memory, Node, NodeRid, ReadTxn};
use crate::text::fts::{unicode61, FtsToken};
use crate::text::name_key;

use super::authors::person_name;
use super::said::{words, Statements};

/// A person, as far as the memory knows them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Speaker {
    /// None for somebody known only by the name that came with a message.
    node: Option<NodeRid>,
    pub name: String,
}

impl Speaker {
    pub fn new(node: Option<NodeRid>, name: &str) -> Self {
        let name = name.trim().into();
        Self { node, name }
    }

    /// The person of this node, or the one whom the memory knows by this name. `None`: it is no person, or not known who.
    pub fn find(txn: &dyn ReadTxn, node: Option<NodeRid>, name: &str) -> Result<Option<Self>, ApiError> {
        let person = |n: &Node| n.kind == "person" && !n.is_self;
        if let Some(rid) = node {
            return Ok(txn.nodes(&[rid])?.iter().any(person).then(|| Self::new(node, name)));
        }
        let Some(name) = person_name(name) else { return Ok(None) };
        let same = txn.nodes_by_key(&[name_key(&name)])?;
        let people: Vec<NodeRid> = same.iter().filter(|n| person(n)).map(|n| n.rid).collect();
        let node = (people.len() == 1).then(|| people[0]);
        Ok(Some(Self::new(node, &name)))
    }

    /// Whether a sentence calls them by their first name. "will" is no name without its capital letter.
    pub fn is_named(&self, sentence: &str) -> bool {
        let first = words(&self.name).into_iter().next();
        let small = |t: &FtsToken| sentence[t.start..].starts_with(char::is_lowercase);
        unicode61(sentence).iter().any(|t| Some(&t.text) == first.as_ref() && !small(t))
    }
}

/// Whether two different people speak.
pub(super) fn differ(a: Option<&Speaker>, b: Option<&Speaker>) -> bool {
    let (Some(a), Some(b)) = (a, b) else { return false };
    match (a.node, b.node) {
        (Some(a), Some(b)) => a != b,
        _ => name_key(&a.name) != name_key(&b.name),
    }
}

/// Which person's words each of these messages of a conversation has. An assistant repeats what it was told, so its words
/// are those of the only person there, or of somebody else than the `deleted` ones when none of those was there.
pub(super) fn of_messages(
    txn: &dyn ReadTxn,
    voices: &Voices,
    messages: &[EpisodeMessage],
    deleted: Option<&Statements>,
) -> Result<HashMap<u32, Speaker>, ApiError> {
    let mut known: BTreeMap<_, Option<Speaker>> = BTreeMap::new();
    let mut out = HashMap::new();
    let (mut people, mut unknown): (Vec<Speaker>, bool) = (vec![], false);
    for m in messages.iter().filter(|m| m.role == "user") {
        let by = match voices.get(&m.seq) {
            Some(v) if known.contains_key(v) => known[v].clone(),
            Some(v) => {
                let by = Speaker::find(txn, v.node, &v.name)?;
                known.insert(v, by.clone());
                by
            }
            None => None,
        };
        match by {
            Some(by) => {
                if people.iter().all(|p| differ(Some(p), Some(&by))) {
                    people.push(by.clone());
                }
                out.insert(m.seq, by);
            }
            None => unknown = true,
        }
    }
    let of_others = people.len() == 1 || deleted.is_some_and(|d| people.iter().all(|p| d.of_others(p)));
    if let Some(one) = people.first().filter(|_| of_others && !unknown) {
        let answers = messages.iter().filter(|m| m.role == "assistant");
        out.extend(answers.map(|m| (m.seq, one.clone())));
    }
    Ok(out)
}

/// Whose words these memories hold. Background learning also quotes the assistant, which is no person. Such a memory has
/// the words of the person in the conversation that it came from.
pub(super) fn of_memories(
    txn: &dyn ReadTxn,
    memories: &[Memory],
    deleted: Option<&Statements>,
) -> Result<HashMap<MemRid, Speaker>, ApiError> {
    let rids: Vec<MemRid> = memories.iter().map(|m| m.rid).collect();
    let said_by = SaidBy::load(txn, &rids)?;
    let nodes: BTreeSet<NodeRid> = rids.iter().filter_map(|m| said_by.node(*m)).collect();
    let people = txn.nodes(&nodes.into_iter().collect::<Vec<_>>())?;
    let author = |m: &MemRid| {
        let node = said_by.node(*m)?;
        let person = people.iter().any(|n| n.rid == node && n.kind == "person" && !n.is_self);
        Some((*m, Speaker::new(Some(node), said_by.name(*m).filter(|_| person)?)))
    };
    let mut out: HashMap<MemRid, Speaker> = rids.iter().filter_map(author).collect();
    let mut quotes: Vec<MemRid> = Vec::new();
    for m in memories.iter().filter(|m| !out.contains_key(&m.rid)) {
        if learned(txn, m)? {
            quotes.push(m.rid);
        }
    }
    let mut talks = BTreeMap::new();
    for e in txn.evidence_of(&quotes)? {
        if let Entry::Vacant(talk) = talks.entry(e.episode) {
            let messages = txn.episode(e.episode)?.map(|e| e.1).unwrap_or_default();
            talk.insert(of_messages(txn, &voices(txn, e.episode, &messages)?, &messages, deleted)?);
        }
        if let Some(by) = talks[&e.episode].get(&e.seq) {
            out.entry(e.memory).or_insert_with(|| by.clone());
        }
    }
    Ok(out)
}

/// Whether background learning made it.
pub(super) fn learned(txn: &dyn ReadTxn, m: &Memory) -> Result<bool, ApiError> {
    // What is left of a list is as the list was.
    let list = match shorten::told(m) {
        rid if rid == m.rid => None,
        rid => txn.memories(&[rid])?.pop(),
    };
    let by = &list.as_ref().unwrap_or(m).created_by;
    Ok(by == ACTOR || by.starts_with("pipeline:") || by.starts_with("extractor:"))
}
