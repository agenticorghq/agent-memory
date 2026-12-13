//! Current support for background reflections. Keep historical rows and their links intact.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::model::enums::{Sensitivity, Stage, Status, Trust};
use crate::model::memory::Origin;
use crate::model::source::{SourceAuthority, WHOLE};
use crate::ports::Uuid;
use crate::storage::*;
use crate::text::text_hash;

const PREFIX: &str = "reflector:";
pub(crate) const VERSIONED_PREFIX: &str = "reflector:v1:";
pub(crate) const MAX_EVIDENCE: u32 = 30;
const MAX_ANCESTORS: usize = 96;

#[derive(PartialEq, Eq, Hash)]
enum Observation {
    Memory(Uuid),
    Text(u64),
    Document(String),
    DocumentHash(String),
    Message(Uuid, u32),
}

pub(crate) struct Support {
    observations: HashSet<Observation>,
    fingerprint: blake3::Hash,
    #[cfg(feature = "extraction")]
    live_fingerprint: blake3::Hash,
}

pub(crate) fn eligible(m: &Memory, now: Millis) -> bool {
    m.valid_at(now)
        && matches!(m.status, Status::Active | Status::Probation | Status::Suspect)
        && !m.is_rule()
        && m.origin != Origin::Reflection
        && m.sensitivity == Sensitivity::Normal
        && m.trust != Trust::External
        && !m.stale
}

fn update_str(hash: &mut blake3::Hasher, s: &str) {
    hash.update(&(s.len() as u64).to_le_bytes());
    hash.update(s.as_bytes());
}

fn update_optional_str(hash: &mut blake3::Hasher, s: Option<&str>) {
    hash.update(&[u8::from(s.is_some())]);
    if let Some(s) = s {
        update_str(hash, s);
    }
}

fn update_memory(hash: &mut blake3::Hasher, m: &Memory) {
    hash.update(&m.id.0);
    hash.update(&[
        m.authority as u8,
        m.stored_kind as u8,
        m.origin as u8,
        m.trust as u8,
        m.sensitivity as u8,
    ]);
    hash.update(&m.valid_from.to_le_bytes());
    update_str(hash, &m.text);
    hash.update(&[u8::from(m.triple.is_some())]);
    if let Some(t) = &m.triple {
        update_str(hash, &t.subject);
        update_str(hash, &t.predicate);
        update_str(hash, &t.object);
    }
}

fn normalized_document_hash(digest: &str) -> String {
    digest
        .strip_prefix("blake3:")
        .or_else(|| digest.strip_prefix("b3:"))
        .unwrap_or(digest)
        .to_ascii_lowercase()
}

fn update_document(
    txn: &dyn ReadTxn,
    hash: &mut blake3::Hasher,
    live: &mut blake3::Hasher,
    m: &Memory,
    observations: &mut HashSet<Observation>,
) -> Result<bool, StoreError> {
    hash.update(&[u8::from(m.source.is_some())]);
    let Some(anchor) = &m.source else {
        return Ok(m.origin != Origin::Projection);
    };
    let Some(source) = txn.sources(&[anchor.source])?.pop().filter(|s| s.state != 2) else {
        return Ok(false);
    };
    if m.origin == Origin::Projection && m.trust == Trust::System && source.authority == SourceAuthority::None {
        return Ok(false);
    }
    if anchor.anchor == WHOLE {
        update_str(live, &source.content_hash);
    } else {
        let Some(chunk) = txn
            .source_chunks(source.rid)?
            .into_iter()
            .find(|c| c.anchor == anchor.anchor && c.state != 2)
        else {
            return Ok(false);
        };
        update_str(live, &chunk.hash);
        update_optional_str(live, chunk.seen_version.as_deref());
        live.update(&[chunk.state]);
    }
    update_optional_str(live, source.version.as_deref());
    live.update(&[source.authority as u8, source.state]);
    hash.update(&source.id.0);
    update_str(hash, &source.uri);
    update_str(hash, &anchor.anchor);
    update_optional_str(hash, anchor.hash.as_deref());
    observations.insert(Observation::Document(source.uri));
    if let Some(digest) = anchor.hash.as_deref().filter(|s| !s.is_empty()) {
        observations.insert(Observation::DocumentHash(normalized_document_hash(digest)));
    }
    Ok(true)
}

/// Verify current ancestry and collect stable observation identities. Normalized copies, two
/// statements from one document, or overlapping source messages can contribute only once.
pub(crate) fn support(txn: &dyn ReadTxn, row: &Memory, now: Millis) -> Result<Option<Support>, StoreError> {
    if row.stage != Stage::Consolidated {
        return Ok(None);
    }
    let mut found = HashMap::from([(row.rid, row.clone())]);
    let mut seen = HashSet::from([row.rid]);
    let mut frontier = vec![row.rid];
    let mut edges = BTreeSet::new();
    while !frontier.is_empty() {
        let links = txn.links(
            &frontier,
            Direction::Out,
            Some(&[LinkType::DerivedFrom]),
            (MAX_ANCESTORS + 1) as u32,
        )?;
        let mut next = Vec::new();
        for link in links {
            if link.to == row.rid || edges.len() >= MAX_ANCESTORS {
                return Ok(None);
            }
            edges.insert((link.from, link.to));
            if seen.insert(link.to) {
                next.push(link.to);
            }
        }
        let parents = txn.memories(&next)?;
        if parents.len() != next.len() {
            return Ok(None);
        }
        found.extend(parents.into_iter().map(|m| (m.rid, m)));
        frontier = next;
    }
    let mut entries: Vec<_> = found.values().collect();
    entries.sort_unstable_by_key(|m| m.id.0);
    let mut hash = blake3::Hasher::new_derive_key("agent-memory reflection evidence v1");
    let mut live = blake3::Hasher::new_derive_key("agent-memory reflection lease document state v1");
    hash.update(&row.id.0);
    hash.update(&(entries.len() as u64).to_le_bytes());
    let mut observations = HashSet::new();
    for m in entries {
        if !eligible(m, now) || !update_document(txn, &mut hash, &mut live, m, &mut observations)? {
            return Ok(None);
        }
        update_memory(&mut hash, m);
        observations.insert(Observation::Memory(m.id));
        observations.insert(Observation::Text(text_hash(&m.text)));
    }
    let edges: BTreeSet<_> = edges.into_iter().map(|(from, to)| (found[&from].id.0, found[&to].id.0)).collect();
    hash.update(&(edges.len() as u64).to_le_bytes());
    for (from, to) in edges {
        hash.update(&from);
        hash.update(&to);
    }
    let rids: Vec<_> = found.keys().copied().collect();
    let captured: Vec<_> = found.values().filter(|m| m.origin == Origin::Capture).map(|m| m.rid).collect();
    let citations: BTreeSet<_> = txn
        .evidence_of(&rids)?
        .into_iter()
        .chain(txn.linked_messages_of(&captured)?)
        .collect();
    let cited: HashSet<_> = citations.iter().map(|c| c.memory).collect();
    if found.values().any(|m| m.origin == Origin::Extracted && !cited.contains(&m.rid)) {
        return Ok(None);
    }
    let mut episodes = HashMap::new();
    let mut messages = BTreeSet::new();
    for c in citations {
        if let std::collections::hash_map::Entry::Vacant(slot) = episodes.entry(c.episode) {
            let Some(episode) = txn.episode(c.episode)? else {
                return Ok(None);
            };
            slot.insert(episode);
        }
        let (ep, msgs) = &episodes[&c.episode];
        let Some(msg) = msgs
            .iter()
            .find(|msg| msg.seq == c.seq && !msg.injected && msg.source != Trust::External && msg.role != "tool")
        else {
            return Ok(None);
        };
        if ep.occurred_at > now {
            return Ok(None);
        }
        observations.insert(Observation::Message(ep.id, msg.seq));
        observations.insert(Observation::Text(text_hash(&msg.text)));
        let mut message = blake3::Hasher::new_derive_key("agent-memory reflection episode message v1");
        message.update(&ep.occurred_at.to_le_bytes());
        message.update(&[msg.source as u8]);
        update_str(&mut message, &msg.role);
        update_optional_str(&mut message, msg.name.as_deref());
        update_str(&mut message, &msg.text);
        messages.insert((found[&c.memory].id.0, ep.id.0, msg.seq, *message.finalize().as_bytes()));
    }
    hash.update(&(messages.len() as u64).to_le_bytes());
    for (memory, ep, seq, text_hash) in messages {
        hash.update(&memory);
        hash.update(&ep);
        hash.update(&seq.to_le_bytes());
        hash.update(&text_hash);
    }
    Ok(Some(Support {
        observations,
        fingerprint: hash.finalize(),
        #[cfg(feature = "extraction")]
        live_fingerprint: live.finalize(),
    }))
}

impl Support {
    #[cfg(feature = "extraction")]
    pub(crate) fn fingerprint(&self) -> String {
        let mut hash = blake3::Hasher::new_derive_key("agent-memory reflection lease evidence v1");
        hash.update(self.fingerprint.as_bytes());
        hash.update(self.live_fingerprint.as_bytes());
        hash.finalize().to_hex().to_string()
    }

    pub(crate) fn independent_of(&self, other: &Self) -> bool {
        self.observations.is_disjoint(&other.observations)
    }
}

pub(crate) fn evidence_digest<'a>(evidence: impl IntoIterator<Item = &'a Support>) -> String {
    let fingerprints: BTreeSet<_> = evidence.into_iter().map(|s| *s.fingerprint.as_bytes()).collect();
    let mut hash = blake3::Hasher::new_derive_key("agent-memory reflection sources v1");
    for fingerprint in fingerprints {
        hash.update(&fingerprint);
    }
    hash.finalize().to_hex().to_string()
}

/// Current automatic reads suppress a background insight as soon as its cited evidence no longer
/// supports it. The original rows and links remain available for historical inspection.
pub(crate) fn unsupported_insights(txn: &dyn ReadTxn, rows: &[Memory], now: Millis) -> Result<HashSet<MemRid>, StoreError> {
    let mut hidden = HashSet::new();
    let mut checked = HashMap::new();
    for row in rows
        .iter()
        .filter(|m| m.origin == Origin::Reflection && m.created_by.starts_with(PREFIX))
    {
        let links = txn.links(&[row.rid], Direction::Out, Some(&[LinkType::DerivedFrom]), MAX_EVIDENCE + 1)?;
        if !(2..=MAX_EVIDENCE as usize).contains(&links.len()) {
            hidden.insert(row.rid);
            continue;
        }
        let rids: Vec<_> = links.iter().map(|link| link.to).collect();
        let missing: Vec<_> = rids.iter().copied().filter(|rid| !checked.contains_key(rid)).collect();
        for m in txn.memories(&missing)? {
            checked.insert(m.rid, support(txn, &m, now)?);
        }
        let sources: Vec<_> = rids.iter().filter_map(|r| checked.get(r).and_then(Option::as_ref)).collect();
        let independent = sources
            .iter()
            .enumerate()
            .any(|(i, a)| sources[..i].iter().any(|b| a.independent_of(b)));
        let unchanged = row.created_by.strip_prefix(VERSIONED_PREFIX).is_none_or(|s| {
            s.split_once(':')
                .is_some_and(|(digest, _)| evidence_digest(sources.iter().copied()) == digest)
        });
        if sources.len() != rids.len() || !independent || !unchanged {
            hidden.insert(row.rid);
        }
    }
    Ok(hidden)
}
