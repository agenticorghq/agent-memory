//! `relations` (interfaces §8.4, recall §6): the graph neighbourhood of one entity, for power users
//! and the UI. Claim edges (current or `as_of`) one or two hops out, in or both ways, filtered by
//! predicates or families, at most `limit_per_node` per node and `max_nodes` nodes (`truncated`);
//! `mention` edges bring the memories mentioning the frontier (H8), `link` edges their links
//! (H30). External-trust edges are included and labelled unless `include_untrusted` is false.

use std::collections::{HashMap, HashSet};

use agent_memory_proto::time::{format_day, ms_timestamp, timestamp_ms};
use agent_memory_proto::v1::{self as wire, EdgeType, GraphNode, RelationsInput, RelationsOutput};

use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::Trust;
use crate::model::predicates::{self, BUILTIN};
use crate::model::{memory_to_wire, node_to_wire};
use crate::read::entities::{ambiguous, resolve, Resolved};
use crate::render::Text;
use crate::sanitize::for_render;
use crate::storage::*;
use crate::write::intake::valid_predicate;

// SPEC: recall §6 fixes `limit_per_node` but not how it splits over `both` directions; E1b caps a
// node's claim edges at `limit_per_node` in all. Mention edges are typed `mention` with the memory
// ref as `from` and the role word as `predicate`; link edges carry the link type word.
const FAMILIES: &[&str] = &["structural", "lineage", "social", "work", "attribute", "custom"];

/// The predicate filter: names, with families expanded; `custom` keeps unregistered predicates.
struct Preds {
    names: HashSet<String>,
    custom: bool,
}

impl Preds {
    fn admits(&self, p: &str) -> bool {
        self.names.contains(p) || (self.custom && predicates::lookup(p).is_none())
    }
}

fn link_word(t: LinkType) -> &'static str {
    match t {
        LinkType::DerivedFrom => "DERIVED_FROM",
        LinkType::Supports => "SUPPORTS",
        LinkType::Contradicts => "CONTRADICTS",
        LinkType::Supersedes => "SUPERSEDES",
        LinkType::SameEvent => "SAME_EVENT",
        LinkType::FollowedBy => "FOLLOWED_BY",
        LinkType::Exemplifies => "EXEMPLIFIES",
        LinkType::Related => "RELATED",
    }
}

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: RelationsInput = decode_input(input)?;
    let depth = input.depth.unwrap_or(1);
    if !(1..=2).contains(&depth) {
        return Err(ApiError::invalid("depth", "depth is 1 or 2"));
    }
    let per = input.limit_per_node.unwrap_or(20);
    if per == 0 || per > 50 {
        return Err(ApiError::invalid("limit_per_node", "limit_per_node is 1 to 50"));
    }
    let max_nodes = input.max_nodes.unwrap_or(100);
    if max_nodes == 0 || max_nodes > 500 {
        return Err(ApiError::invalid("max_nodes", "max_nodes is 1 to 500"));
    }
    let dir = match input.direction.map(wire::Direction::try_from) {
        None | Some(Ok(wire::Direction::Both)) => Direction::Both,
        Some(Ok(wire::Direction::Out)) => Direction::Out,
        Some(Ok(wire::Direction::In)) => Direction::In,
        _ => return Err(ApiError::invalid("direction", "out, in or both")),
    };
    let mut preds = Preds {
        names: HashSet::new(),
        custom: false,
    };
    for (i, p) in input.predicates.iter().enumerate() {
        if FAMILIES.contains(&p.as_str()) {
            preds.custom |= p == "custom";
            preds
                .names
                .extend(BUILTIN.iter().filter(|b| b.family == p).map(|b| b.name.to_string()));
        } else if valid_predicate(p) {
            preds.names.insert(p.clone());
        } else {
            return Err(ApiError::invalid(format!("predicates[{i}]"), "a predicate name or a family"));
        }
    }
    let filter_preds = !input.predicates.is_empty();
    let mut types = HashSet::new();
    for (i, t) in input.edge_types.iter().enumerate() {
        match EdgeType::try_from(*t) {
            Ok(EdgeType::Unspecified) | Err(_) => return Err(ApiError::invalid(format!("edge_types[{i}]"), "claim, mention or link")),
            Ok(t) => {
                types.insert(t);
            }
        }
    }
    if types.is_empty() {
        types.insert(EdgeType::Claim);
    }
    let include_untrusted = input.include_untrusted.unwrap_or(true);
    let mut filter = MemoryFilter::current(ctx.now);
    if let Some(t) = &input.as_of {
        filter.at = TimeSel::AsOf(timestamp_ms(t));
    }
    if !include_untrusted {
        filter.min_trust = Some(Trust::Agent);
    }
    let store = ctx.store()?.clone();
    let txn = store.read()?;
    let txn = txn.as_ref();
    let root = match resolve(txn, &input.entity)? {
        Resolved::One(n, _) => *n,
        Resolved::Ambiguous(ns) => return Err(ambiguous(txn, &input.entity, &ns, "entity", ctx.now)?),
        Resolved::NotFound => {
            return Err(ApiError::not_found(format!("no entity \"{}\" in this memory", for_render(&input.entity))).field("entity"))
        }
    };
    let mut depth_of: HashMap<NodeRid, u32> = HashMap::from([(root.rid, 0)]);
    let mut order: Vec<NodeRid> = vec![root.rid];
    let mut frontier = vec![root.rid];
    let mut claims: Vec<Edge> = Vec::new();
    let mut seen_claims: HashSet<MemRid> = HashSet::new();
    let mut mentioned: Vec<(MemRid, NodeRid, i32)> = Vec::new();
    let mut truncated = false;
    'hops: for d in 1..=depth {
        let mut next = Vec::new();
        for &n in &frontier {
            if types.contains(&EdgeType::Claim) {
                let p: Option<Vec<String>> = (filter_preds && !preds.custom).then(|| preds.names.iter().cloned().collect());
                let mut edges = txn.edges(&filter, &[n], p.as_deref(), dir, Some(per))?;
                edges.retain(|e| (!filter_preds || preds.admits(&e.predicate)) && (include_untrusted || e.trust != Trust::External));
                edges.truncate(per as usize);
                for e in edges {
                    let other = if e.subject == n { e.object } else { e.subject };
                    if seen_claims.insert(e.memory) {
                        claims.push(e);
                    }
                    if let std::collections::hash_map::Entry::Vacant(slot) = depth_of.entry(other) {
                        if order.len() >= max_nodes as usize {
                            truncated = true;
                            break 'hops;
                        }
                        slot.insert(d);
                        order.push(other);
                        next.push(other);
                    }
                }
            }
            if types.contains(&EdgeType::Mention) || types.contains(&EdgeType::Link) {
                for m in txn.mentions_of(n, MentionOrder::Recent, &filter, per)?.items {
                    mentioned.push((m.memory, m.node, m.role));
                }
            }
        }
        frontier = next;
    }
    let nodes = txn.nodes(&order)?;
    let name = |r: NodeRid| nodes.iter().find(|n| n.rid == r).map(|n| n.name.clone()).unwrap_or_default();
    let node_ref = |r: NodeRid| nodes.iter().find(|n| n.rid == r).map(|n| n.r#ref.clone()).unwrap_or_default();
    let claim_mems = txn.memories(&claims.iter().map(|e| e.memory).collect::<Vec<_>>())?;
    let mut out = RelationsOutput {
        truncated,
        ..Default::default()
    };
    for r in &order {
        if let Some(n) = nodes.iter().find(|n| n.rid == *r) {
            out.nodes.push(GraphNode {
                node: Some(node_to_wire(n)),
                depth: depth_of[r],
            });
        }
    }
    let mut text = Text::new();
    for e in &claims {
        let Some(m) = claim_mems.iter().find(|m| m.rid == e.memory) else {
            continue;
        };
        let since = match e.valid_to {
            Some(to) => format!("{}..{}", format_day(e.valid_from), format_day(to)),
            None => format!("since {}", format_day(e.valid_from)),
        };
        let ext = if e.trust == Trust::External { " [external]" } else { "" };
        text.line(
            "_GRAPH",
            format!(
                "{} -{}-> {} ({since}) {}{ext}",
                for_render(&name(e.subject)),
                e.predicate,
                for_render(&name(e.object)),
                m.r#ref
            ),
        );
        out.edges.push(wire::Edge {
            r#ref: m.r#ref.clone(),
            from: node_ref(e.subject),
            predicate: e.predicate.clone(),
            to: node_ref(e.object),
            r#type: EdgeType::Claim as i32,
            trust: e.trust.to_wire(),
            valid_from: Some(ms_timestamp(e.valid_from)),
            valid_to: e.valid_to.map(ms_timestamp),
        });
    }
    if !mentioned.is_empty() {
        let mut rids: Vec<MemRid> = mentioned.iter().map(|m| m.0).collect();
        rids.sort();
        rids.dedup();
        let mems: Vec<Memory> = txn.memories(&rids)?.into_iter().filter(|m| !m.is_rule()).collect();
        if types.contains(&EdgeType::Mention) {
            for (mr, nr, role) in &mentioned {
                let Some(m) = mems.iter().find(|m| m.rid == *mr) else { continue };
                let role = wire::MentionRole::try_from(*role)
                    .map(|r| r.as_str_name().trim_start_matches("MENTION_ROLE_").to_string())
                    .unwrap_or_default();
                text.line("_GRAPH", format!("{} -{role}-> {}", m.r#ref, for_render(&name(*nr))));
                out.edges.push(wire::Edge {
                    r#ref: m.r#ref.clone(),
                    from: m.r#ref.clone(),
                    predicate: role,
                    to: node_ref(*nr),
                    r#type: EdgeType::Mention as i32,
                    trust: m.trust.to_wire(),
                    valid_from: Some(ms_timestamp(m.valid_from)),
                    valid_to: m.valid_to.map(ms_timestamp),
                });
            }
        }
        if types.contains(&EdgeType::Link) {
            let links = txn.links(&rids, Direction::Both, None, 8)?;
            let mut ends: Vec<MemRid> = links.iter().flat_map(|l| [l.from, l.to]).collect();
            ends.sort();
            ends.dedup();
            let ends = txn.memories(&ends)?;
            let r = |x: MemRid| ends.iter().find(|m| m.rid == x).map(|m| m.r#ref.clone()).unwrap_or_default();
            for l in links {
                text.line("_GRAPH", format!("{} -{}-> {}", r(l.from), link_word(l.kind), r(l.to)));
                out.edges.push(wire::Edge {
                    r#ref: r(l.from),
                    from: r(l.from),
                    predicate: link_word(l.kind).to_string(),
                    to: r(l.to),
                    r#type: EdgeType::Link as i32,
                    trust: Trust::Agent.to_wire(),
                    valid_from: Some(ms_timestamp(l.created_at)),
                    valid_to: None,
                });
            }
        }
        for m in &mems {
            out.memories.push(memory_to_wire(m, txn, None)?);
        }
    }
    let rendered = text.render();
    if ctx.render_text() {
        out.text = rendered.clone();
    }
    let mut o = Output::new(&out);
    o.text = Some(rendered);
    o.truncated = truncated;
    Ok(o)
}
