//! Deterministic entity scoping, graph-bridge lookup, and write-time conflict detection.
//! Contains zero English grammar or synonym rules: all invariants operate strictly on
//! structured graph IDs, snapshot triples, and explicit link hints.

use std::collections::{HashMap, HashSet};

use crate::model::{enums::Stage, memory::RawTriple, predicates};
use crate::read::{entities::unique_names, privacy::Privacy, said_by::SaidBy, setting::Setting};
use crate::storage::*;
use crate::text::{find_spans, fts, name_key};

/// Scoped view of eligible memories for the current Recall call.
pub(super) struct Scoped<'a> {
    pub eligible: Vec<&'a Memory>,
    /// Map from memory RID to the set of graph nodes mentioning it.
    pub mem_nodes: HashMap<MemRid, Vec<NodeRid>>,
    /// Memories about what the call names in `about` (empty when it names nothing).
    pub direct: HashSet<MemRid>,
    /// Memories reachable via a 1-hop bridge entity from a direct memory.
    pub bridged: HashSet<MemRid>,
    /// Active pairs carrying an explicit write-time `CONFLICTS_WITH` relation.
    pub explicit_conflicts: Vec<(MemRid, MemRid)>,
    /// Active `(newer, older)` pairs where `newer` partially updates an still-open `older` memory.
    pub partial_updates: Vec<(MemRid, MemRid)>,
    /// Who said what the memories quote.
    pub said_by: SaidBy,
    /// What stood before the assistant's own words, for the memories that the verifier reads.
    pub settings: HashMap<MemRid, Setting>,
    /// Those that the query is closer to together with what was said before them than alone.
    pub in_place: HashSet<MemRid>,
}

fn query_names_subject(query: &str, subject: &str) -> bool {
    let subject: Vec<_> = fts::unicode61(subject).into_iter().map(|t| t.text).collect();
    if subject.is_empty() {
        return false;
    }
    let query: Vec<_> = fts::unicode61(query).into_iter().map(|t| t.text).collect();
    query.windows(subject.len()).any(|w| w == subject)
}

fn pending_subjects(triple: Option<&RawTriple>, hints: &LinkHints) -> Vec<String> {
    if let Some(triple) = triple {
        vec![triple.subject.clone()]
    } else {
        hints.about.clone()
    }
}

/// Computes the deterministically authorized, entity-scoped candidate set.
#[allow(clippy::too_many_arguments)]
pub(super) fn resolve<'a>(
    txn: &dyn ReadTxn,
    query: &str,
    head: &'a [(Memory, f64)],
    named: &[NodeRid],
    requested: &[String],
    historical: bool,
    link_scope: Option<&Privacy>,
) -> Result<Option<Scoped<'a>>, StoreError> {
    let ids: Vec<_> = head.iter().map(|(m, _)| m.rid).collect();
    let mut pending_direct = HashSet::new();
    let mut subjects = HashSet::new();

    if !historical && named.len() <= 1 && requested.len() <= 1 {
        let pending: Vec<_> = head.iter().filter(|(m, _)| m.stage < Stage::Linked).map(|(m, _)| m.rid).collect();
        if !pending.is_empty() {
            let hints: HashMap<_, _> = txn.link_hints(&pending)?.into_iter().collect();
            let empty = LinkHints::default();
            let explicit = requested.first().map(|s| name_key(s));
            for (m, _) in head.iter().filter(|(m, _)| pending.contains(&m.rid)) {
                for subject in pending_subjects(m.triple.as_ref(), hints.get(&m.rid).unwrap_or(&empty)) {
                    let key = name_key(&subject);
                    if !key.is_empty()
                        && explicit
                            .as_ref()
                            .map_or_else(|| query_names_subject(query, &subject), |n| *n == key)
                    {
                        pending_direct.insert(m.rid);
                        subjects.insert(key);
                    }
                }
            }
            if subjects.len() > 1 {
                pending_direct.clear();
            }
        }
    }

    if historical && named.is_empty() && !requested.is_empty() {
        let selectors: HashSet<_> = requested.iter().map(|s| name_key(s)).collect();
        for (m, _) in head {
            if let Some(t) = &m.triple {
                let key = name_key(&t.subject);
                if !key.is_empty() && selectors.contains(&key) {
                    pending_direct.insert(m.rid);
                }
            }
        }
        if pending_direct.is_empty() {
            // Historical explicit selector absent from snapshot must abstain, never widen.
            return Ok(None);
        }
    }

    let mentions = if !historical && !ids.is_empty() {
        txn.mentions_in(&ids)?
    } else {
        Vec::new()
    };
    let mut mem_nodes: HashMap<MemRid, Vec<NodeRid>> = HashMap::new();
    for m in &mentions {
        mem_nodes.entry(m.memory).or_default().push(m.node);
    }

    let mut direct: HashSet<MemRid> = if named.is_empty() {
        HashSet::new()
    } else if historical {
        head.iter()
            .filter_map(|(m, _)| {
                [m.subject_rid, m.object_rid]
                    .into_iter()
                    .flatten()
                    .any(|id| named.contains(&id))
                    .then_some(m.rid)
            })
            .collect()
    } else {
        mentions.iter().filter(|m| named.contains(&m.node)).map(|m| m.memory).collect()
    };
    direct.extend(pending_direct);
    // Agents often save a fact without naming its subject in `about`. Its text still says it.
    if !historical && !named.is_empty() {
        let nodes = txn.nodes(named)?;
        let names = unique_names(txn, &nodes)?;
        direct.extend(
            head.iter()
                .map(|(m, _)| m)
                .filter(|m| !find_spans(&m.text, &names).is_empty())
                .map(|m| m.rid),
        );
    }

    // 1-hop graph bridge: when scoped to a single entity, also admit memories mentioning
    // bridge entities linked by a direct memory so 2-hop queries can be verified cleanly.
    let mut bridged = HashSet::new();
    let scoped = named.len() == 1 || (!direct.is_empty() && !requested.is_empty());
    if scoped && !historical && link_scope.is_some() && !direct.is_empty() {
        let mut bridge_nodes = HashSet::new();
        for &rid in &direct {
            if let Some(nodes) = mem_nodes.get(&rid) {
                for &n in nodes {
                    if !named.contains(&n) {
                        bridge_nodes.insert(n);
                    }
                }
            }
        }
        if !bridge_nodes.is_empty() {
            for (m, _) in head {
                if direct.contains(&m.rid) {
                    continue;
                }
                if mem_nodes
                    .get(&m.rid)
                    .is_some_and(|nodes| nodes.iter().any(|n| bridge_nodes.contains(n)))
                {
                    bridged.insert(m.rid);
                }
            }
        }
    }

    let eligible: Vec<&Memory> = head
        .iter()
        .map(|(m, _)| m)
        .filter(|m| !scoped || direct.contains(&m.rid) || bridged.contains(&m.rid))
        .collect();

    // Detect explicit write-time conflicts and partial updates:
    // 1) Explicit `LinkType::Contradicts` and `LinkType::Supersedes` edges written by consolidation.
    // 2) Cardinality-1 triple disagreement on the same subject and predicate.
    let mut explicit_conflicts = Vec::new();
    let mut partial_updates = Vec::new();
    let eligible_ids: Vec<MemRid> = eligible.iter().map(|m| m.rid).collect();
    let eligible_set: HashSet<MemRid> = eligible_ids.iter().copied().collect();
    if !historical && eligible_ids.len() >= 2 {
        for link in txn.links(
            &eligible_ids,
            Direction::Both,
            Some(&[LinkType::Contradicts, LinkType::Supersedes]),
            16,
        )? {
            if link.from == link.to || !eligible_set.contains(&link.from) || !eligible_set.contains(&link.to) {
                continue;
            }
            match link.kind {
                LinkType::Contradicts => {
                    let pair = if link.from < link.to {
                        (link.from, link.to)
                    } else {
                        (link.to, link.from)
                    };
                    if !explicit_conflicts.contains(&pair) {
                        explicit_conflicts.push(pair);
                    }
                }
                LinkType::Supersedes => {
                    let pair = (link.from, link.to);
                    if !partial_updates.contains(&pair) {
                        partial_updates.push(pair);
                    }
                }
                _ => {}
            }
        }
    }
    for i in 0..eligible.len() {
        let Some(ta) = &eligible[i].triple else { continue };
        let pa = predicates::canonical(&ta.predicate);
        if !predicates::is_single(pa) {
            continue;
        }
        for b in &eligible[i + 1..] {
            let Some(tb) = &b.triple else { continue };
            if predicates::canonical(&tb.predicate) == pa
                && name_key(&ta.subject) == name_key(&tb.subject)
                && name_key(&ta.object) != name_key(&tb.object)
            {
                explicit_conflicts.push((eligible[i].rid, b.rid));
            }
        }
    }

    Ok(Some(Scoped {
        eligible,
        mem_nodes,
        direct,
        bridged,
        explicit_conflicts,
        partial_updates,
        said_by: SaidBy::of(txn, &mentions)?,
        settings: HashMap::new(),
        in_place: HashSet::new(),
    }))
}
