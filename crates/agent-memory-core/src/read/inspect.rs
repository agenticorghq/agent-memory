//! The inspector's view of one store: what a person looking at an agent's memory needs beside the
//! agent's own reads. Each memory comes with its neighbours (what it replaced, what replaced it,
//! what it contradicts), its entities, its thread and how useful it has been; the entity graph is
//! drawn from the newest current memories. Rust-only, for the server's inspector door: nothing
//! here is on the wire, writes, or leaves a use event behind.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use agent_memory_proto::v1 as wire;

use crate::error::ApiError;
use crate::model::enums::{Kind, Status};
use crate::model::memory_to_wire;
use crate::model::thread::SessionInfo;
use crate::read::privacy::Privacy;
use crate::storage::*;
use crate::text::name_key;
use crate::write::intake::resolve;

/// The most memories one page holds.
pub const MAX_PAGE: u32 = 200;
/// The memories the graph is drawn from, newest first.
pub const GRAPH_SAMPLE: u32 = 2_000;
/// The most entities of one graph.
pub const MAX_NODES: u32 = 500;
/// Neighbours read per memory, and the longest chain a lineage follows.
const NEIGHBOURS: u32 = 16;
const CHAIN: usize = 64;
/// Entities of one memory that pair up as mentioned together.
const PAIRED: usize = 8;

/// Which memories a listing shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Show {
    /// Believed now, or at `as_of`.
    #[default]
    Current,
    /// Replaced by a newer memory since.
    Superseded,
    /// In an open contradiction.
    Conflicts,
    Retired,
    /// Every version, whatever its status and validity.
    All,
}

impl Show {
    pub fn from_word(w: &str) -> Option<Show> {
        Some(match w {
            "" | "current" | "active" => Show::Current,
            "superseded" => Show::Superseded,
            "conflicts" | "conflict" => Show::Conflicts,
            "retired" => Show::Retired,
            "all" | "any" => Show::All,
            _ => return None,
        })
    }
}

/// One page of a listing.
#[derive(Debug, Clone, Default)]
pub struct Listing {
    pub show: Show,
    pub kinds: Vec<Kind>,
    pub text: Option<String>,
    /// Only memories that mention this entity (its name).
    pub entity: Option<String>,
    /// The memories valid at this time instead of now.
    pub as_of: Option<Millis>,
    pub limit: u32,
    pub offset: u32,
}

/// A memory another one replaced or contradicts.
#[derive(Debug, Clone, PartialEq)]
pub struct Neighbour {
    pub r#ref: String,
    pub text: String,
    pub valid_from: Millis,
    pub valid_to: Option<Millis>,
    pub recorded_at: Millis,
    /// Only a part of the older of the two is over: both still hold.
    pub partial: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entity {
    pub r#ref: String,
    pub name: String,
    pub kind: String,
    pub role: i32,
}

/// A memory as the inspector shows it.
#[derive(Debug, Clone)]
pub struct View {
    pub memory: wire::Memory,
    pub pinned: bool,
    pub supersedes: Vec<Neighbour>,
    pub superseded_by: Vec<Neighbour>,
    pub contradicts: Vec<Neighbour>,
    pub entities: Vec<Entity>,
    pub session: Option<SessionInfo>,
    /// Rated kinds only (lessons and preferences): how often it helped when used.
    pub utility: Option<Utility>,
    /// Open "misled" and "not relevant" marks.
    pub marks: Vec<FeedbackMark>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Counts {
    pub current: u64,
    pub rules: u64,
    pub superseded: u64,
    pub conflicts: u64,
    pub retired: u64,
    pub episodes: u64,
}

/// A memory's belief chain, oldest first, and what stands against it.
#[derive(Debug, Clone, Default)]
pub struct Lineage {
    pub chain: Vec<View>,
    pub conflicts: Vec<View>,
}

#[derive(Debug, Clone)]
pub struct GraphNode {
    pub node: Node,
    pub memories: u32,
    pub conflicts: u32,
    /// The entity's summary, else the agent's stated relationship with it.
    pub summary: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EdgeKind {
    /// A claim: `label` is its predicate.
    RelatesTo,
    /// Mentioned together; `weight` counts the memories.
    Mentions,
    /// `from` replaced `to` as the answer to one question.
    Supersedes,
    /// `from` and `to` are rival answers to one question.
    Contradicts,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GraphEdge {
    pub from: NodeRid,
    pub to: NodeRid,
    pub kind: EdgeKind,
    pub label: String,
    pub weight: u32,
    /// One memory that carries the edge.
    pub memory: MemRid,
}

#[derive(Debug, Clone, Default)]
pub struct Graph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    /// Refs of the memories the edges name.
    pub refs: HashMap<MemRid, String>,
    pub sampled: u64,
    pub total: u64,
}

/// One open store at one time.
pub struct Inspector {
    store: Arc<dyn Store>,
    now: Millis,
}

impl crate::Engine {
    /// The inspector of an agent's store. The caller has checked that it may read this agent.
    pub fn inspect(&self, agent: &str) -> Result<Inspector, ApiError> {
        let store = self.store(agent)?.ok_or_else(|| ApiError::not_found("no such agent"))?;
        Ok(Inspector { store, now: self.now() })
    }

    /// Pins a memory (it stays warm and keeps its detail) or lets it fade again.
    pub fn pin(&self, agent: &str, r: &str, on: bool) -> Result<(), ApiError> {
        let store = self.store(agent)?.ok_or_else(|| ApiError::not_found("no such agent"))?;
        let (r, now, agent) = (r.to_string(), self.now(), agent.to_string());
        let (moved, _) = self
            .lanes()
            .submit(&agent, store, crate::runtime::lanes::Priority::Foreground, move |txn| {
                let mut m = resolve(txn, &r, "ref")?;
                if Privacy::load(txn)?
                    .for_explicit_inspection()
                    .hidden_memories(txn, &[m.rid])?
                    .contains(&m.rid)
                {
                    return Err(ApiError::not_found("no memory with this ref").field("ref"));
                }
                m.tags.retain(|t| t != PINNED_TAG);
                if on {
                    m.tags.push(PINNED_TAG.into());
                }
                txn.update_memories(&[MemoryChange {
                    rid: m.rid,
                    tags: Some(m.tags.clone()),
                    ..Default::default()
                }])?;
                let act = txn.activations(&[m.rid])?.into_iter().next().map(|a| a.1);
                let pinned = txn.pinned(&[m.rid], now)?.contains(&m.rid);
                match act.filter(|a| !a.events.is_empty()) {
                    Some(act) => crate::pipeline::decay::settle(txn, &m, act, pinned, now).map(|moved| moved.then_some(m.rid)),
                    None => Ok(None),
                }
            })?;
        self.codes().changed(&agent, moved.as_slice());
        Ok(())
    }
}

impl Inspector {
    fn fence(txn: &dyn ReadTxn) -> Result<Privacy, StoreError> {
        Ok(Privacy::load(txn)?.for_explicit_inspection())
    }

    fn filter(&self, show: Show, as_of: Option<Millis>) -> MemoryFilter {
        let mut f = MemoryFilter::current(self.now);
        match show {
            Show::Current | Show::Conflicts => {}
            Show::Superseded | Show::All => f.at = TimeSel::Any,
            Show::Retired => {
                f.at = TimeSel::Any;
                f.statuses.clear();
            }
        }
        if matches!(show, Show::Retired | Show::All) {
            f.statuses.insert(Status::Retired);
        }
        if show == Show::All {
            f.statuses.insert(Status::Staged);
        }
        if let Some(t) = as_of {
            f.at = TimeSel::AsOf(t);
        }
        f
    }

    fn query(&self, l: &Listing) -> MemoryQuery {
        let mut q = MemoryQuery::new(self.filter(l.show, l.as_of));
        q.kinds.clone_from(&l.kinds);
        q.text = l.text.clone().filter(|t| !t.trim().is_empty());
        q.about = l.entity.as_deref().map(name_key);
        q.standing = match l.show {
            Show::Superseded => Some(Standing::Superseded),
            Show::Conflicts => Some(Standing::Contested),
            _ => None,
        };
        q.limit = l.limit.clamp(1, MAX_PAGE);
        q.offset = l.offset;
        q
    }

    /// The bank's totals.
    pub fn counts(&self) -> Result<Counts, ApiError> {
        let txn = self.store.read()?;
        let total = |show, kinds: &[Kind]| {
            let q = self.query(&Listing {
                show,
                kinds: kinds.to_vec(),
                limit: 1,
                ..Default::default()
            });
            txn.query(&q).map(|p| p.total)
        };
        let rules = total(Show::Current, &[Kind::Rule])?;
        Ok(Counts {
            current: total(Show::Current, &[])?.saturating_sub(rules),
            rules,
            superseded: total(Show::Superseded, &[])?,
            conflicts: total(Show::Conflicts, &[])?,
            retired: total(Show::Retired, &[])?,
            episodes: txn.export_rids(ExportTable::Episode, 0, u32::MAX)?.len() as u64,
        })
    }

    /// A page of memories, newest first, with the total and the next offset. What a person asked
    /// the agent to forget is left out of the page.
    pub fn list(&self, l: &Listing) -> Result<(Vec<View>, u64, Option<u32>), ApiError> {
        let txn = self.store.read()?;
        let page = txn.query(&self.query(l))?;
        // While somebody is being forgotten, a total would tell that their name still matches.
        let total = match Self::fence(&*txn)?.is_empty() {
            true => Some(page.total),
            false => None,
        };
        let rows = self.views(&*txn, page.items)?;
        let total = total.unwrap_or(u64::from(l.offset) + rows.len() as u64);
        Ok((rows, total, page.next_offset))
    }

    /// The versions of a belief, oldest first, and the memories that contradict it.
    pub fn lineage(&self, r: &str) -> Result<Lineage, ApiError> {
        let txn = self.store.read()?;
        let start = resolve(&*txn, r, "ref")?;
        if Self::fence(&*txn)?.hidden_memories(&*txn, &[start.rid])?.contains(&start.rid) {
            return Err(ApiError::not_found("no memory with this ref").field("ref"));
        }
        let mut seen = BTreeSet::from([start.rid]);
        for forward in [true, false] {
            let mut frontier = vec![start.clone()];
            while !frontier.is_empty() && seen.len() < CHAIN {
                let next: Vec<MemRid> = self
                    .replacements(&*txn, &frontier)?
                    .into_keys()
                    .filter(|(newer, older)| frontier.iter().any(|m| m.rid == if forward { *older } else { *newer }))
                    .map(|(newer, older)| if forward { newer } else { older })
                    .filter(|rid| seen.insert(*rid))
                    .collect();
                frontier = txn.memories(&next)?;
            }
        }
        let rivals: BTreeSet<MemRid> = txn
            .links(&[start.rid], Direction::Both, Some(&[LinkType::Contradicts]), NEIGHBOURS)?
            .into_iter()
            .map(|l| if l.from == start.rid { l.to } else { l.from })
            .collect();
        let view = |rids: BTreeSet<MemRid>| -> Result<Vec<View>, ApiError> {
            let mut rows = txn.memories(&rids.into_iter().collect::<Vec<_>>())?;
            rows.sort_by_key(|m| (m.valid_from, m.recorded_at, m.rid));
            self.views(&*txn, rows)
        };
        Ok(Lineage {
            chain: view(seen)?,
            conflicts: view(rivals)?,
        })
    }

    /// `(newer, older)` for every replacement one of the memories takes part in, and whether it ends
    /// only a part of the older one.
    fn replacements(&self, txn: &dyn ReadTxn, rows: &[Memory]) -> Result<BTreeMap<(MemRid, MemRid), bool>, StoreError> {
        let rids: Vec<MemRid> = rows.iter().map(|m| m.rid).collect();
        let links = txn.links(&rids, Direction::Both, Some(&[LinkType::Supersedes]), NEIGHBOURS)?;
        // A link to a memory that is still open ends only a part of it.
        let open: BTreeSet<MemRid> = txn
            .memories(&links.iter().map(|l| l.to).collect::<Vec<_>>())?
            .into_iter()
            .filter(|m| m.valid_to.is_none())
            .map(|m| m.rid)
            .collect();
        let mut out: BTreeMap<_, _> = links.into_iter().map(|l| ((l.from, l.to), open.contains(&l.to))).collect();
        out.extend(rows.iter().filter_map(|m| Some(((m.rid, m.supersedes?), false))));
        for old in rids {
            let mut q = MemoryQuery::new(self.filter(Show::All, None));
            q.standing = Some(Standing::Replaces(old));
            q.limit = NEIGHBOURS;
            out.extend(txn.query(&q)?.items.into_iter().map(|m| ((m.rid, old), false)));
        }
        Ok(out)
    }

    /// The memories with everything around them, fenced.
    fn views(&self, txn: &dyn ReadTxn, mut rows: Vec<Memory>) -> Result<Vec<View>, ApiError> {
        let fence = Self::fence(txn)?;
        let rids = |rows: &[Memory]| rows.iter().map(|m| m.rid).collect::<Vec<_>>();
        let hidden = fence.hidden_memories(txn, &rids(&rows))?;
        rows.retain(|m| !hidden.contains(&m.rid));
        let ids = rids(&rows);

        let replaced = self.replacements(txn, &rows)?;
        let mut rivals = BTreeMap::new();
        for l in txn.links(&ids, Direction::Both, Some(&[LinkType::Contradicts]), NEIGHBOURS)? {
            rivals.extend([((l.from, l.to), false), ((l.to, l.from), false)]);
        }
        let mut around: Vec<MemRid> = replaced.keys().chain(rivals.keys()).flat_map(|(a, b)| [*a, *b]).collect();
        around.sort_unstable();
        around.dedup();
        let hidden = fence.hidden_memories(txn, &around)?;
        around.retain(|r| !hidden.contains(r));
        let near: BTreeMap<MemRid, Neighbour> = txn
            .memories(&around)?
            .into_iter()
            .map(|m| {
                let n = Neighbour {
                    r#ref: m.r#ref,
                    text: m.text,
                    valid_from: m.valid_from,
                    valid_to: m.valid_to,
                    recorded_at: m.recorded_at,
                    partial: false,
                };
                (m.rid, n)
            })
            .collect();
        let pick = |pairs: &BTreeMap<(MemRid, MemRid), bool>, rid: MemRid, newer: bool| -> Vec<Neighbour> {
            pairs
                .iter()
                .filter_map(|((a, b), partial)| {
                    let other = match newer {
                        true => (*b == rid).then_some(a),
                        false => (*a == rid).then_some(b),
                    };
                    let near = near.get(other?)?.clone();
                    Some(Neighbour { partial: *partial, ..near })
                })
                .collect()
        };

        let mentions = txn.mentions_in(&ids)?;
        let nodes = self.nodes(txn, &fence, mentions.iter().map(|m| m.node))?;
        let sessions: BTreeSet<String> = rows.iter().filter_map(|m| m.session.clone()).collect();
        let sessions: HashMap<String, SessionInfo> = txn
            .session_infos(&sessions.into_iter().collect::<Vec<_>>())?
            .into_iter()
            .filter(|s| !hides_session(&fence, s))
            .map(|s| (s.id.clone(), s))
            .collect();
        let pinned: HashSet<MemRid> = rows
            .iter()
            .filter(|m| m.tags.iter().any(|t| t == PINNED_TAG))
            .map(|m| m.rid)
            .collect();
        let utilities: HashMap<MemRid, Utility> = txn.utilities(&ids)?.into_iter().collect();
        let marks = txn.feedback_marks(&ids)?;
        rows.iter()
            .map(|m| {
                let mut memory = memory_to_wire(m, txn, None)?;
                if m.supersedes.is_some_and(|old| !near.contains_key(&old)) {
                    memory.supersedes = None;
                }
                let session = m.session.as_ref().and_then(|s| sessions.get(s)).cloned();
                if session.is_none() {
                    memory.session = None;
                }
                Ok(View {
                    memory,
                    pinned: pinned.contains(&m.rid),
                    supersedes: pick(&replaced, m.rid, false),
                    superseded_by: pick(&replaced, m.rid, true),
                    contradicts: pick(&rivals, m.rid, false),
                    entities: mentions
                        .iter()
                        .filter(|x| x.memory == m.rid)
                        .filter_map(|x| {
                            nodes.get(&x.node).map(|n| Entity {
                                r#ref: n.r#ref.clone(),
                                name: n.name.clone(),
                                kind: n.kind.clone(),
                                role: x.role,
                            })
                        })
                        .collect(),
                    session,
                    utility: utilities.get(&m.rid).filter(|_| crate::model::utility::applies(m.kind())).copied(),
                    marks: marks.iter().filter(|x| x.memory == m.rid).cloned().collect(),
                })
            })
            .collect()
    }

    fn nodes(
        &self,
        txn: &dyn ReadTxn,
        fence: &Privacy,
        rids: impl Iterator<Item = NodeRid>,
    ) -> Result<BTreeMap<NodeRid, Node>, StoreError> {
        let rids: BTreeSet<NodeRid> = rids.filter(|n| !fence.hides_node(*n)).collect();
        Ok(txn
            .nodes(&rids.into_iter().collect::<Vec<_>>())?
            .into_iter()
            .filter(|n| !fence.hides_text(&n.name))
            .map(|n| (n.rid, n))
            .collect())
    }

    /// The `limit` entities the newest current memories mention most, and what ties them.
    pub fn graph(&self, limit: u32) -> Result<Graph, ApiError> {
        let txn = self.store.read()?;
        let txn = &*txn;
        let fence = Self::fence(txn)?;
        let filter = self.filter(Show::Current, None);
        let mut q = MemoryQuery::new(filter.clone());
        q.limit = GRAPH_SAMPLE;
        let page = txn.query(&q)?;
        let mut rows: BTreeMap<MemRid, Memory> = page.items.into_iter().map(|m| (m.rid, m)).collect();
        let ids: Vec<MemRid> = rows.keys().copied().collect();
        let hidden = fence.hidden_memories(txn, &ids)?;
        rows.retain(|rid, _| !hidden.contains(rid));
        let ids: Vec<MemRid> = rows.keys().copied().collect();
        let mut graph = Graph {
            sampled: ids.len() as u64,
            total: page.total,
            ..Default::default()
        };

        let mut entities: BTreeMap<MemRid, BTreeSet<NodeRid>> = BTreeMap::new();
        let mut mentioned: BTreeMap<NodeRid, BTreeSet<MemRid>> = BTreeMap::new();
        for m in txn.mentions_in(&ids)? {
            entities.entry(m.memory).or_default().insert(m.node);
            mentioned.entry(m.node).or_default().insert(m.memory);
        }
        let nodes = self.nodes(txn, &fence, mentioned.keys().copied())?;
        mentioned.retain(|n, _| nodes.contains_key(n));
        let mut top: Vec<NodeRid> = mentioned.keys().copied().collect();
        top.sort_by_key(|n| (std::cmp::Reverse(mentioned[n].len()), *n));
        top.truncate(limit.clamp(1, MAX_NODES) as usize);
        let shown: HashSet<NodeRid> = top.iter().copied().collect();

        let mut edges: BTreeMap<(EdgeKind, NodeRid, NodeRid, String), (u32, MemRid)> = BTreeMap::new();
        let mut join = |kind, from: NodeRid, to: NodeRid, label: &str, memory| {
            if from != to && shown.contains(&from) && shown.contains(&to) {
                edges.entry((kind, from, to, label.to_string())).or_insert((0, memory)).0 += 1;
            }
        };
        for e in txn.edges(&filter, &top, None, Direction::Out, Some(64))? {
            if rows.contains_key(&e.memory) {
                join(EdgeKind::RelatesTo, e.subject, e.object, &e.predicate, e.memory);
            }
        }
        for (memory, nodes) in &entities {
            let nodes: Vec<NodeRid> = nodes.iter().filter(|n| shown.contains(n)).take(PAIRED).copied().collect();
            for (i, a) in nodes.iter().enumerate() {
                for b in &nodes[i + 1..] {
                    join(EdgeKind::Mentions, *a, *b, "", *memory);
                }
            }
        }

        // Two claims about one subject that disagree, now or over time, tie their objects.
        let kinds = [LinkType::Contradicts, LinkType::Supersedes];
        let mut pairs: BTreeSet<(EdgeKind, MemRid, MemRid)> = rows
            .values()
            .filter_map(|m| Some((EdgeKind::Supersedes, m.rid, m.supersedes?)))
            .collect();
        for l in txn.links(&ids, Direction::Out, Some(&kinds), NEIGHBOURS)? {
            match l.kind {
                // Said once however it is linked, and settled when either side has ended.
                LinkType::Contradicts if rows.contains_key(&l.to) => {
                    pairs.insert((EdgeKind::Contradicts, l.from.min(l.to), l.from.max(l.to)));
                }
                LinkType::Supersedes => {
                    pairs.insert((EdgeKind::Supersedes, l.from, l.to));
                }
                _ => {}
            }
        }
        let older: Vec<MemRid> = pairs.iter().map(|p| p.2).filter(|r| !rows.contains_key(r)).collect();
        let hidden = fence.hidden_memories(txn, &older)?;
        let older: HashMap<MemRid, Memory> = txn
            .memories(&older)?
            .into_iter()
            .filter(|m| !hidden.contains(&m.rid))
            .map(|m| (m.rid, m))
            .collect();
        let mut contested = BTreeSet::new();
        for (kind, a, b) in pairs {
            let Some((a, b)) = rows.get(&a).zip(rows.get(&b).or_else(|| older.get(&b))) else {
                continue;
            };
            // A memory ended only in part is not replaced.
            if kind == EdgeKind::Supersedes && b.valid_to.is_none() {
                continue;
            }
            if kind == EdgeKind::Contradicts {
                contested.extend([a.rid, b.rid]);
            }
            if let (Some(x), Some(y), true) = (a.object_rid, b.object_rid, a.subject_rid == b.subject_rid) {
                let predicate = a.triple.as_ref().map_or("", |t| t.predicate.as_str());
                join(kind, x, y, predicate, a.rid);
            }
        }

        for rid in &top {
            let node = nodes[rid].clone();
            let summary = match node.summary.clone() {
                Some(s) => Some(s),
                None => match txn.relationship(*rid)? {
                    Some(core) => txn.memories(&[core.memory])?.into_iter().next().map(|m| m.text),
                    None => None,
                },
            };
            graph.nodes.push(GraphNode {
                memories: mentioned[rid].len() as u32,
                conflicts: mentioned[rid].intersection(&contested).count() as u32,
                summary: summary.filter(|s| !fence.hides_text(s)),
                node,
            });
        }
        graph.edges = edges
            .into_iter()
            .map(|((kind, from, to, label), (weight, memory))| GraphEdge {
                from,
                to,
                kind,
                label,
                weight,
                memory,
            })
            .collect();
        graph.refs = graph
            .edges
            .iter()
            .filter_map(|e| rows.get(&e.memory).map(|m| (m.rid, m.r#ref.clone())))
            .collect();
        Ok(graph)
    }
}

fn hides_session(fence: &Privacy, s: &SessionInfo) -> bool {
    let t = &s.thread;
    [
        Some(s.id.as_str()),
        s.parent.as_deref(),
        s.label.as_deref(),
        t.title.as_deref(),
        t.link.as_deref(),
        t.fork_of.as_ref().map(|f| f.session.as_str()),
    ]
    .into_iter()
    .flatten()
    .any(|text| fence.hides_text(text))
}
