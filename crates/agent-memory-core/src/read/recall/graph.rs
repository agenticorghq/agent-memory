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

use crate::model::{
    enums::{Kind, Status, Trust},
    feedback,
    memory::Origin,
};
use crate::read::privacy::Privacy;
use crate::read::trace::unsupported_memories;
use crate::storage::*;
use crate::text::fts;

use super::rank;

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

/// Spreads activation from `seeds`; returns memories by activation, highest first, each with the
/// weight (at most 1) of the strongest entity that reached it.
pub(super) fn spread(
    txn: &dyn ReadTxn,
    f: &MemoryFilter,
    seeds: &[Seed],
    limit: usize,
    scope: &Privacy,
) -> Result<Vec<(MemRid, f64)>, StoreError> {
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
        let hidden = if scope.is_empty() {
            HashSet::new()
        } else {
            scope.hidden_memories(txn, &edges.iter().map(|edge| edge.memory).collect::<Vec<_>>())?
        };
        let mut seen = HashSet::new();
        for e in edges {
            let other = if e.subject == s.node { e.object } else { e.subject };
            if other != s.node && !scope.hides_node(other) && !hidden.contains(&e.memory) && seen.insert(other) && seen.len() <= NEIGHBOURS
            {
                add(other, 0.5 * s.weight, &mut weights);
            }
        }
    }
    weights.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    // The activation of each memory, and the strongest weight behind it.
    let mut activation: HashMap<MemRid, (f64, f64)> = HashMap::new();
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
            let (sum, strongest) = activation.entry(m.memory).or_default();
            *sum += w * role_weight(m.role) / (std::f64::consts::E + fan).ln();
            *strongest = strongest.max(w.min(1.0));
            if visited >= MAX_MENTIONS {
                break 'nodes;
            }
        }
    }
    let mut out: Vec<_> = activation.into_iter().collect();
    out.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0).then(a.0.cmp(&b.0)));
    out.truncate(limit);
    Ok(out.into_iter().map(|(rid, (_, strongest))| (rid, strongest)).collect())
}

/// Only inspect the lexical head for relationships involving an explicitly resolved or spotted
/// entity. Bound both the paths leaving an assertion and the work shared across the recall.
const SUPPORT_ANCHORS: usize = 5;
const SUPPORT_PER_ANCHOR: usize = 2;
const SUPPORT_BRIDGES: usize = 8;

/// A path from the queried entity through two separate assertions about a shared entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SupportPath {
    pub seed: NodeRid,
    pub anchor: MemRid,
    pub bridge: NodeRid,
    pub evidence: MemRid,
    /// False for a structurally related candidate without independent lexical support.
    pub lexical_coverage: bool,
}

/// A small, ordered set of paths. Their assertions retain their original source refs.
#[derive(Debug, Default)]
pub struct Support {
    paths: Vec<SupportPath>,
    evidence: Vec<Memory>,
}

impl Support {
    pub fn paths(&self) -> &[SupportPath] {
        &self.paths
    }

    /// Add new evidence at the tail of the graph channel. Existing candidates keep their original
    /// RRF score and every new candidate goes through the usual row factors and feedback.
    pub fn add_candidates(
        &mut self,
        rows: &mut HashMap<MemRid, Memory>,
        fused: &mut HashMap<MemRid, f64>,
        graph_len: usize,
        cfg: &rank::FusionConfig,
    ) {
        if cfg.w_graph <= 0.0 {
            *self = Self::default();
            return;
        }
        for (i, m) in self.evidence.iter().enumerate() {
            fused
                .entry(m.rid)
                .or_insert_with(|| cfg.w_graph / (cfg.k + (graph_len + i + 1) as f64));
            rows.entry(m.rid).or_insert_with(|| m.clone());
        }
    }

    /// Give one complementary assertion the slot immediately after a surviving head anchor.
    /// Other candidates retain their relative order.
    pub fn prioritize(&self, ranked: &mut Vec<(Memory, f64)>, k: usize, marked: &HashMap<MemRid, feedback::FeedbackMark>) {
        let head = ranked.len().min(k);
        if head < 2 || self.paths.is_empty() {
            return;
        }
        let positions: HashMap<MemRid, usize> = ranked.iter().enumerate().map(|(i, (m, _))| (m.rid, i)).collect();
        let mut groups: HashMap<(usize, NodeRid), Vec<(bool, usize)>> = HashMap::new();
        for path in &self.paths {
            let (Some(&a), Some(&b)) = (positions.get(&path.anchor), positions.get(&path.evidence)) else {
                continue;
            };
            if a >= SUPPORT_ANCHORS.min(head - 1) || marked.contains_key(&path.anchor) || marked.contains_key(&path.evidence) {
                continue;
            }
            groups.entry((a, path.bridge)).or_default().push((!path.lexical_coverage, b));
        }
        // Keep alternative continuations together. If the head is too small to
        // represent them all, do not manufacture a winner by picking just one.
        let Some(((a, _), mut group)) = groups
            .into_iter()
            .filter(|((a, _), g)| a + g.len() < head)
            .min_by_key(|((a, n), g)| (*a, g.iter().all(|(weak, _)| *weak), *n))
        else {
            return;
        };
        group.sort_unstable_by_key(|(_, b)| *b);
        let scores: Vec<_> = ranked.iter().map(|(_, s)| *s).collect();
        let mut slot = a + 1;
        for (_, b) in group {
            if b > slot {
                let evidence = ranked.remove(b);
                ranked.insert(slot, evidence);
            }
            if b >= slot {
                slot += 1;
            }
        }
        // Wire scores are display ranks.
        for ((_, s), score) in ranked.iter_mut().zip(scores) {
            *s = score;
        }
    }
}

pub(super) fn relational_mention(m: &Mention) -> bool {
    matches!(
        MentionRole::try_from(m.role),
        Ok(MentionRole::Subject | MentionRole::Object | MentionRole::Mention)
    )
}

fn evidence_terms(memory: &Memory) -> Vec<u64> {
    let mut terms = feedback::query_terms(&memory.text);
    if let Some(t) = &memory.triple {
        terms.extend(feedback::query_terms(&t.subject));
        terms.extend(feedback::query_terms(&t.predicate.replace('_', " ")));
        terms.extend(feedback::query_terms(&t.object));
        terms.sort_unstable();
        terms.dedup();
    }
    terms
}

fn eligible(m: &Memory, filter: &MemoryFilter, kinds: &[Kind]) -> bool {
    !m.is_rule() && filter.admits(m) && (kinds.is_empty() || kinds.contains(&m.kind()))
}

struct BridgeEvidence {
    exhaustive: bool,
    items: Vec<Memory>,
}

fn bridge_evidence(
    txn: &dyn ReadTxn,
    filter: &MemoryFilter,
    bridge: NodeRid,
    privacy: &Privacy,
    scope: EpisodeEvidenceScope,
) -> Result<BridgeEvidence, StoreError> {
    let recent = txn.mentions_of(bridge, MentionOrder::Recent, filter, PER_NODE)?;
    let exhaustive = recent.next_offset.is_none() && recent.items.len() < PER_NODE as usize;
    let salient = if recent.total > u64::from(PER_NODE) {
        txn.mentions_of(bridge, MentionOrder::Salient, filter, PER_NODE)?.items
    } else {
        vec![]
    };
    let mut seen = HashSet::new();
    let rids: Vec<_> = recent
        .items
        .into_iter()
        .chain(salient)
        .filter(relational_mention)
        .filter_map(|m| seen.insert(m.memory).then_some(m.memory))
        .collect();
    let hidden = privacy.hidden_memories(txn, &rids)?;
    let mut items = txn.memories(&rids)?;
    let unsupported = unsupported_memories(txn, &items, scope, privacy)?;
    items.retain(|m| !hidden.contains(&m.rid) && !unsupported.contains(&m.rid));
    Ok(BridgeEvidence { exhaustive, items })
}

/// Coordinated English questions may ask about another fact using the answer to the first
/// clause. Require a second question word or a reference to the first clause after "and".
fn compound_question(query: &str) -> bool {
    if query.matches(|c| matches!(c, '?' | '？')).count() >= 2 {
        return true;
    }
    let tokens = fts::unicode61(query);
    let Some(i) = tokens.iter().position(|t| t.text == "and") else {
        return false;
    };
    let tail = &tokens[i + 1..];
    i > 0
        && (tail.iter().any(|t| {
            matches!(
                t.text.as_str(),
                "what" | "which" | "who" | "where" | "when" | "how" | "whose" | "its" | "their" | "they" | "he" | "she"
            )
        }) || tail.windows(2).any(|p| {
            matches!(
                (p[0].text.as_str(), p[1].text.as_str()),
                ("that" | "this", "person" | "entity") | ("the", "same")
            )
        }))
}

/// Look for complementary evidence behind a strong direct match. Each path is two hops from
/// a query seed: its first assertion introduces a bridge and its second assertion contributes
/// additional query terms. For a compound question a complete small set of possible continuations can contribute
/// context when there is exactly one bridge and sufficient room. Weak seeds never start paths.
#[allow(clippy::too_many_arguments)]
pub fn support(
    txn: &dyn ReadTxn,
    filter: &MemoryFilter,
    seeds: &[NodeRid],
    query: &str,
    lexical_head: &[(Memory, f64)],
    kinds: &[Kind],
    privacy: &Privacy,
    scope: EpisodeEvidenceScope,
) -> Result<Support, StoreError> {
    let mut support = Support::default();
    if seeds.is_empty() || lexical_head.is_empty() || query.trim().is_empty() {
        return Ok(support);
    }
    let mut anchors: Vec<_> = lexical_head
        .iter()
        .filter(|(m, _)| eligible(m, filter, kinds))
        .take(SUPPORT_ANCHORS)
        .map(|(m, _)| m.rid)
        .collect();
    let hidden = privacy.hidden_memories(txn, &anchors)?;
    anchors.retain(|rid| !hidden.contains(rid));
    let extracted: Vec<_> = lexical_head
        .iter()
        .map(|(m, _)| m)
        .filter(|m| matches!(m.origin, Origin::Extracted | Origin::Capture | Origin::Reflection) && anchors.contains(&m.rid))
        .cloned()
        .collect();
    let unsupported = unsupported_memories(txn, &extracted, scope, privacy)?;
    anchors.retain(|rid| !unsupported.contains(rid));
    if anchors.is_empty() {
        return Ok(support);
    }
    let mut mentions = txn.mentions_in(&anchors)?;
    mentions.retain(|m| relational_mention(m) && !privacy.hides_node(m.node));
    let name_terms: HashSet<_> = txn
        .nodes(seeds)?
        .into_iter()
        .flat_map(|node| feedback::name_terms(&[vec![node.name], node.aliases].concat()))
        .collect();
    let query_terms: Vec<_> = feedback::query_terms(query)
        .into_iter()
        .filter(|term| !name_terms.contains(term))
        .collect();
    let t = match filter.at {
        TimeSel::Current(t) | TimeSel::AsOf(t) => t,
        TimeSel::Any => return Ok(support),
    };
    let compound = compound_question(query);
    let mut visits: HashMap<NodeRid, BridgeEvidence> = HashMap::new();
    let mut visited_evidence: HashSet<MemRid> = HashSet::new();
    for (anchor, _) in lexical_head.iter().filter(|(m, _)| anchors.contains(&m.rid)) {
        let Some(seed) = mentions
            .iter()
            .find(|m| m.memory == anchor.rid && seeds.contains(&m.node))
            .map(|m| m.node)
        else {
            continue;
        };
        let known = evidence_terms(anchor);
        let missing: Vec<_> = query_terms
            .iter()
            .filter(|term| known.binary_search(term).is_err())
            .copied()
            .collect();
        if missing.is_empty() || missing.len() == query_terms.len() {
            continue;
        }
        let mut bridges: Vec<_> = mentions
            .iter()
            .filter(|m| m.memory == anchor.rid && !seeds.contains(&m.node))
            .map(|m| (m.node, m.role))
            .collect();
        bridges.sort_by_key(|&(node, role)| (role, node));
        let mut seen = HashSet::new();
        bridges.retain(|&(node, _)| seen.insert(node));
        let unique_bridge = bridges.len() == 1;
        for (bridge, _) in bridges.into_iter().take(SUPPORT_PER_ANCHOR) {
            if !visits.contains_key(&bridge) && visits.len() >= SUPPORT_BRIDGES {
                continue;
            }
            let visit = match visits.entry(bridge) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => e.insert(bridge_evidence(txn, filter, bridge, privacy, scope)?),
            };
            let candidates = visit.items.iter().filter(|m| {
                m.rid != anchor.rid && eligible(m, filter, kinds) && (m.text_hash != anchor.text_hash || distinct_claims(m, anchor))
            });
            let best = candidates
                .clone()
                .filter_map(|m| {
                    let terms = evidence_terms(m);
                    let extra = missing.iter().filter(|term| terms.binary_search(term).is_ok()).count();
                    (extra > 0).then(|| (m, extra as f64 * rank::factors(m, t)))
                })
                .max_by(|a, b| {
                    a.1.total_cmp(&b.1)
                        .then(a.0.trust.rank().cmp(&b.0.trust.rank()))
                        .then(a.0.valid_from.cmp(&b.0.valid_from))
                        .then(b.0.rid.cmp(&a.0.rid))
                })
                .map(|(m, _)| (m, true));
            let mut expansion: Vec<_> = best.into_iter().collect();
            if expansion.is_empty() && compound && unique_bridge && visit.exhaustive {
                let facts: Vec<_> = candidates.filter(|m| m.kind() == Kind::Fact).collect();
                if facts.len() <= 3
                    && facts.iter().all(|m| {
                        anchor.trust == m.trust
                            && m.trust != Trust::External
                            && m.status == Status::Active
                            && !m.stale
                            && m.confidence >= 0.8
                    })
                {
                    expansion.extend(facts.into_iter().map(|m| (m, false)));
                }
            }
            for (m, lexical_coverage) in expansion {
                support.paths.push(SupportPath {
                    seed,
                    anchor: anchor.rid,
                    bridge,
                    evidence: m.rid,
                    lexical_coverage,
                });
                if visited_evidence.insert(m.rid) {
                    support.evidence.push(m.clone());
                }
            }
        }
    }
    Ok(support)
}

/// Different structured claims can have the same supplied display text.
pub(super) fn distinct_claims(a: &Memory, b: &Memory) -> bool {
    matches!((&a.triple, &b.triple), (Some(a), Some(b)) if a != b)
}
