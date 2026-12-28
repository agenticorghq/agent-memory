use std::collections::{BTreeSet, HashSet};

use crate::error::ApiError;
use crate::model::enums::{RetiredReason, Stage, Status, Trust};
use crate::storage::*;
use crate::text::text_hash;

use super::super::replay;

/// The indexed claim neighborhood and incoming evidence each have a fixed work budget.
pub(super) const NEIGHBORS: u32 = 64;
const LINEAGE_LIMIT: usize = 32;

pub(in crate::pipeline) fn neighbors(txn: &dyn ReadTxn, row: &Memory, now: Millis) -> Result<Vec<MemRid>, ApiError> {
    let (Some(subject), Some(triple)) = (row.subject_rid, &row.triple) else {
        return Ok(vec![]);
    };
    let edges = txn.edges(
        &MemoryFilter::current(now),
        &[subject],
        Some(std::slice::from_ref(&triple.predicate)),
        Direction::Out,
        Some(NEIGHBORS),
    )?;
    Ok(edges
        .into_iter()
        .filter(|edge| edge.memory != row.rid && edge.subject == subject && Some(edge.object) == row.object_rid)
        .map(|edge| edge.memory)
        .collect())
}

pub(super) fn same_claim(a: &Memory, b: &Memory) -> bool {
    match (a.triple.as_ref(), b.triple.as_ref()) {
        (Some(t), Some(u)) => {
            a.subject_rid.is_some()
                && a.subject_rid == b.subject_rid
                && a.object_rid.is_some()
                && a.object_rid == b.object_rid
                && t.predicate == u.predicate
        }
        (None, None) => a.subject_rid.is_none() && a.object_rid.is_none() && b.subject_rid.is_none() && b.object_rid.is_none(),
        _ => false,
    }
}

pub(super) fn compatible(a: &Memory, b: &Memory) -> bool {
    a.authority == b.authority
        && a.stored_kind == b.stored_kind
        && a.origin == b.origin
        && a.trust == b.trust
        && a.sensitivity == b.sensitivity
        && a.polarity == b.polarity
        && a.stack == b.stack
        && a.valid_to == b.valid_to
        && same_claim(a, b)
}

pub(super) type ClaimOwners = (BTreeSet<NodeRid>, BTreeSet<String>);

/// The people and agents in the written record, including authors bound to its citations.
/// A worker's credential alone does not identify the owner of an extracted claim.
pub(super) fn owners(txn: &dyn ReadTxn, row: &Memory) -> Result<Option<ClaimOwners>, ApiError> {
    let mentions = txn.mentions_in(&[row.rid])?;
    let rids: Vec<_> = mentions.iter().map(|m| m.node).collect();
    let mut people: BTreeSet<_> = txn
        .nodes(&rids)?
        .into_iter()
        .filter(|n| crate::read::review::GUARDED.contains(&n.kind.as_str()) || n.is_self)
        .map(|n| n.rid)
        .collect();
    let mut writers = BTreeSet::from([row.created_by.clone()]);
    let mut citations = txn.evidence_of(&[row.rid])?;
    citations.extend(txn.linked_messages_of(&[row.rid])?);
    if citations.len() > LINEAGE_LIMIT || (row.origin == Origin::Extracted && citations.is_empty()) {
        return Ok(None);
    }
    for citation in citations {
        let Some((episode, _)) = txn.episode(citation.episode)? else {
            return Ok(None);
        };
        writers.insert(episode.created_by);
        people.extend(
            txn.message_authors(citation.episode)?
                .into_iter()
                .filter_map(|(seq, node)| (seq == citation.seq).then_some(node)),
        );
    }
    Ok(Some((people, writers)))
}

fn eligible(row: &Memory, now: Millis) -> bool {
    row.subject_rid.is_some()
        && row.stage >= Stage::Linked
        && matches!(row.status, Status::Active | Status::Probation)
        && !row.stale
        && row.valid_at(now)
        && !row.is_rule()
        && !matches!(row.origin, Origin::Reflection | Origin::Projection)
        && row.trust != Trust::External
        && !replay::is_outcome(row)
}

fn compatible_support(base: &Memory, witness: &Memory, now: Millis) -> bool {
    base.rid != witness.rid
        && eligible(base, now)
        && eligible(witness, now)
        && compatible(base, witness)
        && base.source.is_some() == witness.source.is_some()
}

#[derive(PartialEq, Eq, Hash)]
enum EvidenceKey {
    Memory(MemRid),
    Episode(EpisodeRid),
    Session(String),
    Trajectory(String),
    Source(SourceRid),
    SourceHash(String),
    Text(u64),
}

/// Follow attribution, retaining both known ancestors and fingerprints of copied content.
/// An incomplete or exhausted walk cannot establish independence.
fn lineage(txn: &dyn ReadTxn, root: &Memory) -> Result<Option<HashSet<EvidenceKey>>, ApiError> {
    let mut keys = HashSet::new();
    let mut todo = vec![root.clone()];
    let mut seen = 0;
    let mut attributed = false;
    while let Some(row) = todo.pop() {
        if !keys.insert(EvidenceKey::Memory(row.rid)) {
            continue;
        }
        seen += 1;
        if seen > LINEAGE_LIMIT || row.stale || (row.status == Status::Retired && row.retired_reason != Some(RetiredReason::Merged)) {
            return Ok(None);
        }
        keys.insert(EvidenceKey::Text(row.text_hash));
        if let Some(trajectory) = row.trajectory {
            attributed = true;
            keys.insert(EvidenceKey::Trajectory(trajectory));
        }
        if let Some(session) = row.session {
            attributed = true;
            if !session_lineage(txn, session, &mut keys)? {
                return Ok(None);
            }
        }
        if let Some(source) = row.source {
            attributed = true;
            keys.insert(EvidenceKey::Source(source.source));
            if let Some(hash) = source.hash.filter(|hash| !hash.is_empty()) {
                keys.insert(EvidenceKey::SourceHash(hash));
            }
        }
        let mut citations = txn.evidence_of(&[row.rid])?;
        citations.extend(txn.linked_messages_of(&[row.rid])?);
        if citations.len() > LINEAGE_LIMIT || (row.origin == Origin::Extracted && citations.is_empty()) {
            return Ok(None);
        }
        for citation in citations {
            let Some((episode, messages)) = txn.episode(citation.episode)? else {
                return Ok(None);
            };
            let Some(message) = messages
                .iter()
                .find(|m| m.seq == citation.seq && !m.injected && m.source != Trust::External)
            else {
                return Ok(None);
            };
            attributed = true;
            keys.insert(EvidenceKey::Episode(episode.rid));
            keys.insert(EvidenceKey::Text(text_hash(&message.text)));
        }
        let links = txn.links(
            &[row.rid],
            Direction::Out,
            Some(&[LinkType::DerivedFrom, LinkType::SameEvent]),
            LINEAGE_LIMIT as u32 + 1,
        )?;
        if links.len() > LINEAGE_LIMIT {
            return Ok(None);
        }
        let parents: Vec<_> = links
            .iter()
            .map(|link| link.to)
            .filter(|rid| !keys.contains(&EvidenceKey::Memory(*rid)))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if parents.len() + todo.len() > LINEAGE_LIMIT {
            return Ok(None);
        }
        let rows = txn.memories(&parents)?;
        if rows.len() != parents.len() {
            return Ok(None);
        }
        todo.extend(rows);
    }
    Ok(attributed.then_some(keys))
}

fn session_lineage(txn: &dyn ReadTxn, session: String, keys: &mut HashSet<EvidenceKey>) -> Result<bool, ApiError> {
    let mut pending = vec![session];
    let mut count = 0;
    while let Some(id) = pending.pop() {
        if !keys.insert(EvidenceKey::Session(id.clone())) {
            continue;
        }
        count += 1;
        if count > LINEAGE_LIMIT {
            return Ok(false);
        }
        if let Some(info) = txn.session_infos(&[id])?.pop() {
            pending.extend(info.parent);
            pending.extend(info.thread.fork_of.map(|f| f.session));
        }
    }
    Ok(true)
}

pub(crate) fn independent_support(txn: &dyn ReadTxn, base: &Memory, witness: &Memory, now: Millis) -> Result<bool, ApiError> {
    if !compatible_support(base, witness, now) {
        return Ok(false);
    }
    let Some(prior) = lineage(txn, base)? else { return Ok(false) };
    Ok(lineage(txn, witness)?.is_some_and(|new| prior.is_disjoint(&new)))
}

/// Recheck the witness and previously counted support before updating the counter.
/// Each witness can add weight to one representative of its typed assertion.
pub(in crate::pipeline) fn add_support(txn: &mut dyn WriteTxn, base: &Memory, witness: &Memory, now: Millis) -> Result<bool, ApiError> {
    if !compatible_support(base, witness, now)
        || !txn
            .links(&[witness.rid], Direction::Out, Some(&[LinkType::Supports]), 1)?
            .is_empty()
    {
        return Ok(false);
    }
    let Some(witness_lineage) = lineage(txn, witness)? else {
        return Ok(false);
    };
    if !lineage(txn, base)?.is_some_and(|prior| prior.is_disjoint(&witness_lineage)) {
        return Ok(false);
    }
    let incoming = txn.links(&[base.rid], Direction::In, Some(&[LinkType::Supports]), NEIGHBORS)?;
    if incoming.len() == NEIGHBORS as usize {
        return Ok(false);
    }
    let sources: Vec<_> = incoming.iter().map(|l| l.from).collect();
    for prior in txn.memories(&sources)? {
        if !lineage(txn, &prior)?.is_some_and(|keys| keys.is_disjoint(&witness_lineage)) {
            return Ok(false);
        }
    }
    txn.put_links(&[Link {
        from: witness.rid,
        kind: LinkType::Supports,
        to: base.rid,
        weight: 1.0,
        created_at: now,
    }])?;
    txn.update_memories(&[MemoryChange {
        rid: base.rid,
        support_add: Some(1),
        ..Default::default()
    }])?;
    Ok(true)
}

/// A newly linked assertion revisits its indexed slot. The recent replay pass still handles
/// current, unreplayed anchors in its usual window, including already linked legacy rows.
pub(super) fn late_support(txn: &mut dyn WriteTxn, row: &Memory, now: Millis) -> Result<(), ApiError> {
    if !eligible(row, now) {
        return Ok(());
    }
    let neighbors = neighbors(txn, row, now)?;
    let mut peers: Vec<_> = txn
        .memories(&neighbors)?
        .into_iter()
        .filter(|peer| compatible_support(row, peer, now))
        .collect();
    if peers.is_empty() {
        return Ok(());
    }
    peers.sort_by_key(|peer| (peer.recorded_at, peer.rid));
    let done = replay::replayed(txn)?;
    let (base, witnesses): (&Memory, &[Memory]) = match peers.first() {
        Some(peer) if replay::later(peer, row) => (peer, std::slice::from_ref(row)),
        _ => (row, &peers),
    };
    if done.contains(&base.rid) || !replay::replayable(base, now) {
        for witness in witnesses {
            add_support(txn, base, witness, now)?;
        }
    }
    Ok(())
}
