//! Person-scoped hydration and bounded task evidence from the same authorized snapshot.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use agent_memory_proto::v1::{BriefEntry, ContextInput, MentionRole, ResolvedBy};

use crate::dispatch::Ctx;
use crate::error::ApiError;
use crate::model::enums::{Kind, Sensitivity, Stage, Status, Trust};
use crate::model::feedback::STOP;
use crate::model::identity::CoreStatus;
use crate::model::predicates;
use crate::read::about::{admitted_cores, admitted_memories};
use crate::read::entities::{resolve, Resolved};
use crate::read::{lexical, privacy::Privacy, recall::pack::cut_gist, said_by::SaidBy, trace};
use crate::storage::*;
use crate::text::fts;
use crate::write::entities::{is_user_selector, matches_user_binding};

const CANDIDATES: u32 = 32;
const PROFILE_LINES: usize = 6;
const TASK_LINES: usize = 6;
const TASK_TERMS: usize = 12;
const MAX_SOURCE_TURNS: usize = 8;

pub(super) struct Selection {
    pub status: String,
    pub entries: Vec<BriefEntry>,
    pub node: Option<Node>,
    pub omitted: u32,
    pub window_limited: bool,
}

pub(super) fn select(ctx: &Ctx, txn: &dyn ReadTxn, privacy: &Privacy, input: &ContextInput) -> Result<Selection, ApiError> {
    let node = bound_node(ctx, txn, privacy, input.bound_user.as_deref())?;
    let status = match (&node, input.bound_user.as_deref().map(str::trim)) {
        (Some(_), _) => "bound",
        (None, None | Some("")) => "unbound",
        _ => "unavailable",
    };
    let terms = input.task.as_deref().map(task_terms).unwrap_or_default();
    if node.is_none() && terms.is_empty() {
        return Ok(Selection {
            status: status.into(),
            entries: vec![],
            node: None,
            omitted: 0,
            window_limited: false,
        });
    }

    let mut filter = MemoryFilter::current(ctx.now);
    filter.statuses = BTreeSet::from([Status::Active]);
    let scope = EpisodeEvidenceScope {
        effective_at: ctx.now,
        knowledge_revision: txn.knowledge_revision()?,
        include_untrusted: false,
    };
    let owner = node.as_ref().map(|n| n.rid);
    let mut profile_ids = HashSet::new();
    let mut window_limited = false;
    if let Some(n) = owner {
        // Preserve a separate salience window for older preferences when a burst of
        // recent, unrelated mentions fills the chronological window.
        let recent = txn.mentions_of(n, MentionOrder::Recent, &filter, CANDIDATES * 2)?;
        profile_ids.extend(recent.items.into_iter().map(|m| m.memory));
        if recent.next_offset.is_some() {
            let salient = txn.mentions_of(n, MentionOrder::Salient, &filter, CANDIDATES)?;
            profile_ids.extend(salient.items.into_iter().map(|m| m.memory));
            window_limited = (profile_ids.len() as u64) < recent.total;
        }
    }
    let task = task_candidates(txn, &filter, &terms)?;
    let mut ids: Vec<_> = profile_ids.iter().copied().chain(task.iter().copied()).collect();
    ids.sort_unstable();
    ids.dedup();
    let mut rows = txn.memories(&ids)?;
    rows.retain(|m| {
        m.stage >= Stage::Linked
            && m.recorded_at <= ctx.now
            && m.trust != Trust::External
            && m.confidence >= 0.8
            && !m.stale
            && !matches!(m.origin, Origin::Admin | Origin::Reflection)
    });
    let rows = admitted_memories(txn, rows, &filter, scope, privacy)?;
    let mentions = mentions_by_memory(txn, &rows)?;
    let nodes = mentioned_nodes(txn, &rows, &mentions, privacy, ctx.now)?;
    let mut cited = Citations::load(txn, &rows)?;
    let said_by = SaidBy::of(txn, &mentions.values().flatten().cloned().collect::<Vec<_>>())?;
    let mut personalized = Vec::new();
    let mut topical = Vec::new();
    for m in &rows {
        let refs = mentions.get(&m.rid).map(Vec::as_slice).unwrap_or_default();
        let classification = owner
            .filter(|_| profile_ids.contains(&m.rid))
            .and_then(|owner| profile_section(m, owner, refs, &nodes));
        let overlap =
            if classification.is_none() && task.contains(&m.rid) && public_task(m) && !foreign_person(m, refs, &nodes, owner, None) {
                let words: HashSet<_> = fts::terms(&m.text).into_iter().collect();
                terms.iter().filter(|term| words.contains(&term.stem)).count()
            } else {
                0
            };
        if classification.is_none() && overlap == 0 {
            continue;
        }
        let Some((sources, support)) = cited.sources(txn, privacy, scope, m, owner)? else {
            continue;
        };
        if let Some((section, text)) = classification {
            personalized.push((m, entry(m, section, cut_gist(&text, &m.r#ref), sources, support)));
        } else {
            topical.push((
                overlap,
                m,
                entry(m, "task", said_by.sign(m.rid, cut_gist(&m.text, &m.r#ref)), sources, support),
            ));
        }
    }
    personalized.sort_by(|(a, x), (b, y)| x.section.cmp(&y.section).reverse().then_with(|| priority(a, b)));
    topical.sort_by(|(x, a, _), (y, b, _)| y.cmp(x).then_with(|| priority(a, b)));
    let mut entries = Vec::new();
    if let Some(n) = owner {
        if let Some(entry) = relationship(txn, n, &filter, scope, privacy)? {
            entries.push(entry);
        }
    }
    // Count only authorized, supported rows in the bounded candidate window. Never
    // expose the number of hidden or unverified matches through omission metadata.
    let omitted = personalized.len().saturating_sub(PROFILE_LINES) + topical.len().saturating_sub(TASK_LINES);
    entries.extend(personalized.into_iter().take(PROFILE_LINES).map(|(_, entry)| entry));
    entries.extend(topical.into_iter().take(TASK_LINES).map(|(_, _, entry)| entry));
    Ok(Selection {
        status: status.into(),
        entries,
        node,
        omitted: omitted as u32,
        window_limited,
    })
}

fn bound_node(ctx: &Ctx, txn: &dyn ReadTxn, privacy: &Privacy, selector: Option<&str>) -> Result<Option<Node>, ApiError> {
    let Some(s) = selector.map(str::trim).filter(|s| s.len() <= 161 && is_user_selector(s)) else {
        return Ok(None);
    };
    let Resolved::One(node, ResolvedBy::Ref | ResolvedBy::Identity) = resolve(txn, s)? else {
        return Ok(None);
    };
    if node.kind != "person" || node.is_self || node.updated_at > ctx.now || privacy.hides_node(node.rid) || privacy.hides_text(&node.name)
    {
        return Ok(None);
    }
    if ctx.is_admin() || matches_user_binding(txn, &ctx.caller.credential, &node.id)? {
        Ok(Some(*node))
    } else {
        Ok(None)
    }
}

fn task_terms(text: &str) -> Vec<lexical::Term> {
    let mut end = text.len().min(1024);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    lexical::query_terms(&text[..end])
        .into_iter()
        .filter(|t| t.token.len() > 1 && !STOP.contains(&t.token.as_str()) && !STOP.contains(&t.stem.as_str()))
        .take(TASK_TERMS)
        .collect()
}

fn task_candidates(txn: &dyn ReadTxn, filter: &MemoryFilter, terms: &[lexical::Term]) -> Result<HashSet<MemRid>, StoreError> {
    if terms.is_empty() {
        return Ok(HashSet::new());
    }
    let mut filter = filter.clone();
    filter.include_personal = false;
    let q = LexQuery {
        index: LexIndex::Memories,
        terms: terms.iter().map(|t| t.token.clone()).collect(),
        shape: LexShape::Ranked,
        exclude_rules: true,
    };
    Ok(txn.lexical(&filter, &q, CANDIDATES)?.into_iter().map(|hit| hit.rid).collect())
}

fn mentions_by_memory(txn: &dyn ReadTxn, rows: &[Memory]) -> Result<BTreeMap<MemRid, Vec<Mention>>, StoreError> {
    let ids: Vec<_> = rows.iter().map(|m| m.rid).collect();
    let mut out: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for mention in txn.mentions_in(&ids)? {
        out.entry(mention.memory).or_default().push(mention);
    }
    Ok(out)
}

fn mentioned_nodes(
    txn: &dyn ReadTxn,
    rows: &[Memory],
    mentions: &BTreeMap<MemRid, Vec<Mention>>,
    privacy: &Privacy,
    now: Millis,
) -> Result<BTreeMap<NodeRid, Node>, StoreError> {
    let endpoint_ids = rows.iter().flat_map(|m| [m.subject_rid, m.object_rid].into_iter().flatten());
    let mut ids: Vec<_> = mentions.values().flatten().map(|m| m.node).chain(endpoint_ids).collect();
    ids.sort_unstable();
    ids.dedup();
    Ok(txn
        .nodes(&ids)?
        .into_iter()
        .filter(|n| n.created_at <= now && n.updated_at <= now && !privacy.hides_node(n.rid) && !privacy.hides_text(&n.name))
        .map(|n| (n.rid, n))
        .collect())
}

/// Of `rows` those that a conversation with `person` may show: nothing that another person said, nothing about another
/// one, and what is personal only if it is theirs. `None` is somebody who could not be verified.
pub(super) fn for_person(
    txn: &dyn ReadTxn,
    mut rows: Vec<Memory>,
    person: Option<NodeRid>,
    privacy: &Privacy,
    now: Millis,
) -> Result<Vec<Memory>, StoreError> {
    let mentions = mentions_by_memory(txn, &rows)?;
    let nodes = mentioned_nodes(txn, &rows, &mentions, privacy, now)?;
    rows.retain(|m| {
        let refs = mentions.get(&m.rid).map(Vec::as_slice).unwrap_or_default();
        let theirs = refs
            .iter()
            .map(|r| Some(r.node))
            .chain([m.subject_rid])
            .any(|n| n.is_some() && n == person);
        let said_by_another = refs.iter().any(|r| r.role == MentionRole::Author as i32 && Some(r.node) != person);
        !said_by_another && !foreign_person(m, refs, &nodes, person, None) && (theirs || m.sensitivity != Sensitivity::Personal)
    });
    Ok(rows)
}

/// Whether it is about another person whom somebody has identified. Who is known only by name is no other user: they
/// are a person since they spoke, and the notes about them must not go with that.
fn foreign_person(m: &Memory, refs: &[Mention], nodes: &BTreeMap<NodeRid, Node>, owner: Option<NodeRid>, contact: Option<NodeRid>) -> bool {
    refs.iter()
        .map(|r| r.node)
        .chain([m.subject_rid, m.object_rid].into_iter().flatten())
        .any(|n| {
            nodes
                .get(&n)
                .is_none_or(|node| node.kind == "person" && !node.identities.is_empty() && Some(n) != owner && Some(n) != contact)
        })
}

fn user_predicate(predicate: &str) -> bool {
    matches!(
        predicate,
        "PREFERS" | "PREFERS_COMMUNICATION" | "COMMUNICATION_STYLE" | "HAS_GOAL" | "HAS_ACTIVE_GOAL" | "ACTIVE_GOAL" | "WORKS_TOWARD"
    )
}

fn goal_tag(m: &Memory) -> bool {
    m.tags.iter().any(|t| matches!(t.as_str(), "goal" | "goal:active"))
}

fn profile_section(m: &Memory, owner: NodeRid, refs: &[Mention], nodes: &BTreeMap<NodeRid, Node>) -> Option<(&'static str, String)> {
    if m.trust.rank() < Trust::Person.rank() || m.is_rule() {
        return None;
    }
    if let (Some(t), Some(subject), Some(object)) = (&m.triple, m.subject_rid, m.object_rid) {
        if subject != owner {
            return None;
        }
        if m.kind() == Kind::Fact && predicates::lookup(&t.predicate).is_some_and(|p| p.family == "social") {
            if foreign_person(m, refs, nodes, Some(owner), Some(object)) {
                return None;
            }
            // Only the relation is authorized here. The original gist may describe the contact.
            let (user, contact) = (nodes.get(&owner)?, nodes.get(&object)?);
            return Some(("relationship", format!("{} {} {}", user.name, t.predicate, contact.name)));
        }
    }
    let attributed = m.subject_rid == Some(owner) || (m.triple.is_none() && refs.iter().any(|r| r.node == owner));
    let preference = m.kind() == Kind::Preference
        || m.kind() == Kind::Fact && (m.triple.as_ref().is_some_and(|t| user_predicate(&t.predicate)) || goal_tag(m));
    if attributed && preference && !foreign_person(m, refs, nodes, Some(owner), None) {
        Some(("user", m.text.clone()))
    } else {
        None
    }
}

fn public_task(m: &Memory) -> bool {
    m.sensitivity == Sensitivity::Normal
        && matches!(m.kind(), Kind::Fact | Kind::Event | Kind::Lesson | Kind::Observation)
        && !goal_tag(m)
        && m.triple
            .as_ref()
            .is_none_or(|t| !user_predicate(&t.predicate) && !predicates::lookup(&t.predicate).is_some_and(|p| p.family == "social"))
}

fn priority(a: &Memory, b: &Memory) -> std::cmp::Ordering {
    b.trust
        .rank()
        .cmp(&a.trust.rank())
        .then(b.valid_from.cmp(&a.valid_from))
        .then(a.r#ref.cmp(&b.r#ref))
        .then(a.id.0.cmp(&b.id.0))
}

type EpisodeCitations = (String, BTreeMap<u32, bool>);

/// Retain references only for current evidence. Bind a personal message's author independently of
/// the candidate's text or attributed subject. The shared M2 gate also verifies every cited turn.
#[derive(Default)]
struct Citations {
    evidence: BTreeMap<MemRid, BTreeSet<Evidence>>,
    episodes: BTreeMap<EpisodeRid, Option<EpisodeCitations>>,
}

impl Citations {
    fn load(txn: &dyn ReadTxn, rows: &[Memory]) -> Result<Self, StoreError> {
        let ids: Vec<_> = rows.iter().map(|m| m.rid).collect();
        let mut citations = Self::default();
        for e in txn.evidence_of(&ids)?.into_iter().chain(txn.linked_messages_of(&ids)?) {
            citations.evidence.entry(e.memory).or_default().insert(e);
        }
        Ok(citations)
    }

    fn sources(
        &mut self,
        txn: &dyn ReadTxn,
        privacy: &Privacy,
        scope: EpisodeEvidenceScope,
        m: &Memory,
        owner: Option<NodeRid>,
    ) -> Result<Option<(Vec<String>, &'static str)>, StoreError> {
        let mut refs = vec![m.r#ref.clone()];
        // The agent said it itself. A turn of an unidentified user then loses its citation, not
        // the memory, which would stand if it had named no source at all.
        let asserted = !matches!(m.origin, Origin::Extracted | Origin::Capture);
        let Some(evidence) = self.evidence.get(&m.rid) else {
            return Ok(asserted.then_some((refs, "asserted")));
        };
        let mut support = "grounded";
        if evidence.len() > MAX_SOURCE_TURNS {
            return Ok(None);
        }
        for e in evidence {
            let data = match self.episodes.entry(e.episode) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(episode_citations(txn, privacy, scope, e.episode, owner)?)
                }
            };
            let Some((episode, eligible)) = data else { return Ok(None) };
            match eligible.get(&e.seq) {
                Some(true) => {}
                Some(false) if asserted => {
                    support = "asserted";
                    continue;
                }
                _ => return Ok(None),
            }
            refs.push(episode.clone());
        }
        refs.sort_unstable();
        refs.dedup();
        Ok(Some((refs, support)))
    }
}

/// The turns of an episode that may be read now, without those of a person who is not `owner`.
/// The value tells whether the turn may be cited: a user nobody identified may not, also if they gave a name.
fn episode_citations(
    txn: &dyn ReadTxn,
    privacy: &Privacy,
    scope: EpisodeEvidenceScope,
    rid: EpisodeRid,
    owner: Option<NodeRid>,
) -> Result<Option<EpisodeCitations>, StoreError> {
    let Some((ep, messages)) = trace::eligible_episode(txn, rid, scope)? else {
        return Ok(None);
    };
    let hidden = privacy.hidden_episode_messages(txn, rid, &messages)?;
    let authors: BTreeMap<_, _> = txn.message_authors(rid)?.into_iter().collect();
    let unidentified: BTreeSet<_> = txn
        .nodes(&authors.values().copied().collect::<Vec<_>>())?
        .into_iter()
        .filter(|n| (n.kind != "person" || n.identities.is_empty()) && n.updated_at <= scope.effective_at && !privacy.hides_node(n.rid))
        .map(|n| n.rid)
        .collect();
    let eligible = messages
        .iter()
        .filter(|m| scope.admits_message(m) && !hidden.contains(&m.seq))
        .filter_map(|m| match authors.get(&m.seq) {
            Some(n) if owner == Some(*n) => Some((m.seq, true)),
            Some(n) => unidentified.contains(n).then_some((m.seq, m.role != "user")),
            None => Some((m.seq, m.role != "user")),
        })
        .collect();
    Ok(Some((ep.r#ref, eligible)))
}

fn relationship(
    txn: &dyn ReadTxn,
    owner: NodeRid,
    filter: &MemoryFilter,
    scope: EpisodeEvidenceScope,
    privacy: &Privacy,
) -> Result<Option<BriefEntry>, StoreError> {
    let Some(core) = txn
        .relationship(owner)?
        .filter(|c| c.status == CoreStatus::Active && c.counterpart == Some(owner))
    else {
        return Ok(None);
    };
    if admitted_cores(txn, vec![core.clone()], filter, scope, privacy)?.is_empty() {
        return Ok(None);
    }
    let Some(m) = txn.memories(&[core.memory])?.pop() else {
        return Ok(None);
    };
    if m.origin != Origin::Admin || m.trust != Trust::Admin || m.recorded_at > scope.effective_at {
        return Ok(None);
    }
    Ok(Some(entry(
        &m,
        "relationship",
        cut_gist(&m.text, &m.r#ref),
        vec![m.r#ref.clone()],
        "approved",
    )))
}

fn entry(m: &Memory, section: &str, text: String, sources: Vec<String>, support: &str) -> BriefEntry {
    let mut hash = blake3::Hasher::new_derive_key("agent-memory M3 brief entry version");
    hash.update(&m.id.0);
    hash.update(&m.valid_from.to_be_bytes());
    for field in [section, support, &text].into_iter().chain(sources.iter().map(String::as_str)) {
        hash.update(&(field.len() as u64).to_be_bytes());
        hash.update(field.as_bytes());
    }
    BriefEntry {
        section: section.into(),
        r#ref: m.r#ref.clone(),
        text,
        version: hash.finalize().to_hex()[..16].to_string(),
        sources,
        support: support.into(),
        ..Default::default()
    }
}
