//! Stage link (ingestion §6, §11): resolves the memory's entities (the `about` names and kind
//! hints of `memory_link_hints`, and the triple's ends) exactly or by identity, creating nodes with
//! the hinted or predicate-implied kind; writes the claim edge, mention edges and mention spans;
//! merges a content duplicate (§3.7); applies cardinality-one supersession at the new
//! `valid_from` (storage §3.3, AM-ADR-57) or links `CONTRADICTS` when trust forbids it; clears the
//! link hints, all in the applying transaction.
//!
//! The stage computes inside its applying transaction (the writer lane's): its reads are indexed
//! and short, and they see the claims that earlier jobs of the same batch wrote, so two values of
//! one single-valued predicate linked in one batch still supersede each other. The `row_version`
//! check of ingestion §5 is then trivially met (the snapshot is the applying transaction).

use std::collections::HashMap;

use agent_memory_proto::v1::{EventKind, MentionRole};

use crate::error::ApiError;
use crate::model::enums::{RetiredReason, Stage, Status, StoredKind};
use crate::model::predicates;
use crate::model::{parse_ref, short_ref, RefInput, RefKind};
use crate::storage::*;
use crate::text::{find_spans, is_identity, name_key, node_similarity, normalize_gist, FUZZY_MIN, FUZZY_MIN_CHARS};

use super::{jobs, StageCtx};

/// A live status: what supersession, dedupe and the edge indexes consider.
fn live(s: Status) -> bool {
    matches!(s, Status::Active | Status::Probation | Status::Suspect)
}

/// Resolves names to nodes within one job, creating what is missing.
struct Resolver<'a> {
    ctx: &'a StageCtx,
    trust: crate::model::enums::Trust,
    hints: &'a LinkHints,
    cache: HashMap<String, NodeRid>,
}

impl Resolver<'_> {
    /// Identity, n- ref, then exact name or alias key; else a new node whose kind is the hint, the
    /// predicate-implied kind, or `concept` (ingestion §11). A hint upgrades an existing `concept`.
    fn resolve(&mut self, txn: &mut dyn WriteTxn, name: &str, implied: Option<&str>) -> Result<NodeRid, ApiError> {
        let name = name.trim();
        let hint = self.hints.kind_of(name).map(str::to_string);
        if is_identity(name) {
            if let Some(n) = txn.node_by_identity(name)? {
                return Ok(n.rid);
            }
        }
        if let Some(RefInput::Short(RefKind::Node, s)) = parse_ref(name) {
            let mut found = txn.node_by_ref(&s)?;
            found.sort_by_key(|n| n.rid);
            if let Some(n) = found.first() {
                return Ok(n.rid);
            }
        }
        let key = name_key(name);
        if let Some(rid) = self.cache.get(&key) {
            return Ok(*rid);
        }
        let mut found = txn.nodes_by_key(std::slice::from_ref(&key))?;
        // SPEC: ingestion §11 does not say which of several exact matches (two people with one
        // name, different `disambig`) the link stage picks; E1a prefers the node whose own name
        // has the key, then no disambiguation, then the oldest.
        found.sort_by_key(|n| (n.name_key != key, !n.disambig.is_empty(), n.rid));
        let rid = match found.first() {
            Some(n) => {
                if let Some(h) = &hint {
                    if n.kind == "concept" && h != "concept" {
                        txn.set_node_kind(n.rid, h, self.ctx.now)?;
                    }
                }
                n.rid
            }
            None => match self.fuzzy(txn, name, &key, hint.as_deref(), implied)? {
                Some(rid) => rid,
                None => {
                    let kind = hint.as_deref().or(implied).unwrap_or("concept").to_string();
                    let id = self.ctx.ids.uuid_v7(self.ctx.now);
                    let node = Node {
                        rid: NodeRid(0),
                        id,
                        r#ref: short_ref(RefKind::Node, &id),
                        name: name.chars().take(128).collect(),
                        name_key: key.clone(),
                        disambig: String::new(),
                        kind,
                        is_self: false,
                        aliases: vec![],
                        identities: vec![],
                        summary: None,
                        trust: self.trust,
                        created_at: self.ctx.now,
                        updated_at: self.ctx.now,
                    };
                    let (nid, nref) = (node.id, node.r#ref.clone());
                    let rid = txn.put_nodes(&[node])?[0];
                    txn.append_events(&[NewEvent {
                        at: self.ctx.now,
                        kind: EventKind::EntityCreated as i32,
                        subject: format!("n:{}", nid.hyphenated()),
                        session: None,
                        data: vec![("ref".into(), nref)],
                    }])?;
                    rid
                }
            },
        };
        self.cache.insert(key, rid);
        Ok(rid)
    }
}

impl Resolver<'_> {
    /// Ingestion §11 step 3 (C6): the best unmerged node within shingle Jaccard 0.82 of the name
    /// (keys of 6 characters or more), whose kind agrees with the wanted one (the hint, else the
    /// predicate's; or either is `concept`); the name becomes its alias and a hint upgrades a
    /// `concept`, as on an exact match. Never for `person` or `agent`, wanted or found: a near name
    /// there is a new node, and `review` lists the pair for the admin. A name longer than a stored
    /// alias (128 characters) is not fuzzed.
    fn fuzzy(
        &mut self,
        txn: &mut dyn WriteTxn,
        name: &str,
        key: &str,
        hint: Option<&str>,
        implied: Option<&str>,
    ) -> Result<Option<NodeRid>, ApiError> {
        let wanted = hint.or(implied);
        let never = |k: &str| crate::read::review::GUARDED.contains(&k);
        if key.chars().count() < FUZZY_MIN_CHARS || name.chars().count() > 128 || wanted.is_some_and(never) {
            return Ok(None);
        }
        let agrees = |k: &str| wanted.is_none_or(|w| w == k || w == "concept" || k == "concept");
        let mut best: Option<(f32, Node)> = None;
        for n in txn.nodes_fuzzy(name, &[], &crate::read::review::GUARDED, FUZZY_CANDIDATES)? {
            if n.is_self || never(&n.kind) || !agrees(&n.kind) {
                continue;
            }
            let sim = node_similarity(key, &n);
            if sim >= FUZZY_MIN && best.as_ref().is_none_or(|(b, bn)| sim > *b || (sim == *b && n.rid < bn.rid)) {
                best = Some((sim, n));
            }
        }
        let Some((_, n)) = best else { return Ok(None) };
        if let Some(w) = hint {
            if n.kind == "concept" && w != "concept" {
                txn.set_node_kind(n.rid, w, self.ctx.now)?;
            }
        }
        txn.put_aliases(&[crate::model::identity::AliasWrite {
            node: n.rid,
            alias: name.to_string(),
        }])?;
        Ok(Some(n.rid))
    }
}

/// Fuzzy candidates read per name (ingestion §11: top 50).
const FUZZY_CANDIDATES: u32 = 50;

/// Event time of a mention: `valid_from` for episodic memories, else `recorded_at`.
pub(crate) fn mention_at(m: &Memory) -> Millis {
    match m.stored_kind {
        StoredKind::Experience | StoredKind::Observation if !m.is_rule() => m.valid_from,
        _ => m.recorded_at,
    }
}

pub fn run(txn: &mut dyn WriteTxn, lease: &Lease, ctx: &StageCtx) -> Result<(), ApiError> {
    let Some(m) = jobs::target_memory(txn, lease)? else { return Ok(()) };
    if m.stage >= Stage::Linked {
        return Ok(());
    }
    let now = ctx.now;
    let hints = txn.link_hints(&[m.rid])?.into_iter().next().map(|(_, h)| h).unwrap_or_default();
    let mut r = Resolver {
        ctx,
        trust: m.trust,
        hints: &hints,
        cache: HashMap::new(),
    };
    let at = mention_at(&m);
    let mut mentions: Vec<Mention> = Vec::new();
    let mention = |node, role: MentionRole| Mention {
        node,
        memory: m.rid,
        role: role as i32,
        at,
    };
    let mut claim = None;
    if let (Some(t), None) = (&m.triple, m.subject_rid) {
        let s = r.resolve(txn, &t.subject, predicates::implied_kind(&t.predicate, true))?;
        let o = r.resolve(txn, &t.object, predicates::implied_kind(&t.predicate, false))?;
        mentions.push(mention(s, MentionRole::Subject));
        mentions.push(mention(o, MentionRole::Object));
        claim = Some(Claim {
            subject: s,
            predicate: t.predicate.clone(),
            object: o,
        });
    }
    for a in &hints.about {
        let n = r.resolve(txn, a, None)?;
        mentions.push(mention(n, MentionRole::Mention));
    }
    if let Some(c) = &claim {
        txn.update_memories(&[MemoryChange {
            rid: m.rid,
            claim: Some(Some(c.clone())),
            ..Default::default()
        }])?;
        txn.append_events(&[NewEvent {
            at: now,
            kind: EventKind::RelationAdded as i32,
            subject: format!("m:{}", m.id.hyphenated()),
            session: m.session.clone(),
            data: vec![("predicate".into(), c.predicate.clone()), ("ref".into(), m.r#ref.clone())],
        }])?;
    }
    let merged = live(m.status) && dedupe(txn, &m, claim.as_ref(), now)?;
    if !merged {
        txn.put_mentions(&mentions)?;
        // Every mention edge of the memory: the spotted ones encode wrote, and these.
        let all = txn.mentions_in(&[m.rid])?;
        spans(txn, &m, &all)?;
        social(txn, &m, &all, now)?;
        crate::identity::stats::on_linked(txn, &m)?;
        if let Some(c) = &claim {
            if live(m.status) && predicates::is_single(&c.predicate) && (ctx.supersede_extracted || m.origin != Origin::Extracted) {
                supersede(txn, &m, c, now)?;
            }
        }
    }
    txn.clear_link_hints(&[m.rid])?;
    let m = txn.memories(&[m.rid])?.into_iter().next().unwrap_or(m);
    jobs::advance(txn, &m, Stage::Linked, now)
}

/// The `social` channel (model §4.2): a person is involved. The signal takes the memory's trust and
/// queues the re-appraisal (ingestion §6: "enqueue `reappraise` if link added signals").
fn social(txn: &mut dyn WriteTxn, m: &Memory, mentions: &[Mention], now: Millis) -> Result<(), ApiError> {
    let mut nodes: Vec<NodeRid> = mentions.iter().map(|x| x.node).collect();
    nodes.sort();
    nodes.dedup();
    if !txn.nodes(&nodes)?.iter().any(|n| n.kind == "person" && !n.is_self) {
        return Ok(());
    }
    txn.put_signals(&[SignalWrite {
        memory: m.rid,
        channel: "social".into(),
        value: 1.0,
        valence: None,
        tags: vec![],
        source_kind: "engine".into(),
        source_trust: m.trust,
        at: now,
    }])?;
    super::appraise::request(txn, &[m.rid], now)
}

/// Writes the spans of every mentioned node's name and aliases in the gist and the detail.
fn spans(txn: &mut dyn WriteTxn, m: &Memory, mentions: &[Mention]) -> Result<(), ApiError> {
    let mut nodes: Vec<NodeRid> = mentions.iter().map(|x| x.node).collect();
    nodes.sort();
    nodes.dedup();
    let nodes = txn.nodes(&nodes)?;
    let detail = txn.details(&[m.rid])?.into_iter().next().map(|(_, d)| d);
    let mut writes = Vec::new();
    for (target, text) in [(SpanTarget::Gist, Some(m.text.clone())), (SpanTarget::Detail, detail)] {
        let Some(text) = text else { continue };
        let mut spans = Vec::new();
        for n in &nodes {
            let names: Vec<&str> = std::iter::once(n.name.as_str())
                .chain(n.aliases.iter().map(String::as_str))
                .collect();
            spans.extend(find_spans(&text, &names).into_iter().map(|(s, l)| (n.rid, s, l)));
        }
        writes.push(SpanWrite {
            target,
            target_rid: m.rid.0,
            spans,
        });
    }
    txn.put_spans(&writes)?;
    Ok(())
}

/// Content duplicates (ingestion §3.7): equal normalized gists, the same kind, trust and claim
/// (or neither has one), and no detail or the same detail. The newer memory is retired as
/// `merged` with a `SAME_EVENT` link to the existing one, which gets a repetition signal.
fn dedupe(txn: &mut dyn WriteTxn, m: &Memory, claim: Option<&Claim>, now: Millis) -> Result<bool, ApiError> {
    let rids: Vec<MemRid> = txn.by_text_hash(m.text_hash)?.into_iter().filter(|r| *r < m.rid).collect();
    if rids.is_empty() {
        return Ok(false);
    }
    let gist = normalize_gist(&m.text);
    let detail = txn.details(&[m.rid])?.into_iter().next().map(|(_, d)| d);
    let mut candidates = txn.memories(&rids)?;
    candidates.sort_by_key(|c| c.rid);
    for c in candidates {
        // SPEC: ingestion §3.7 compares content, not validity; E1a merges only into a memory that
        // is linked, live, valid now and bounded like the new one, so a restated value never
        // disappears into a superseded or expired twin.
        let same_claim = match (claim, c.subject_rid, c.object_rid, &c.triple) {
            (None, None, None, None) => true,
            (Some(k), Some(s), Some(o), Some(t)) => k.subject == s && k.object == o && k.predicate == t.predicate,
            _ => false,
        };
        if !(live(c.status)
            && c.stage >= Stage::Linked
            && c.kind() == m.kind()
            && c.trust == m.trust
            && c.valid_at(now)
            && c.valid_to == m.valid_to
            && same_claim
            && normalize_gist(&c.text) == gist)
        {
            continue;
        }
        let other = txn.details(&[c.rid])?.into_iter().next().map(|(_, d)| d);
        if other.as_deref().map(normalize_gist) != detail.as_deref().map(normalize_gist) {
            continue;
        }
        txn.update_memories(&[MemoryChange {
            rid: m.rid,
            status: Some((Status::Retired, Some(RetiredReason::Merged), Some(now))),
            ..Default::default()
        }])?;
        txn.put_links(&[Link {
            from: m.rid,
            kind: LinkType::SameEvent,
            to: c.rid,
            weight: 1.0,
            created_at: now,
        }])?;
        txn.put_signals(&[SignalWrite {
            memory: c.rid,
            channel: "repetition".into(),
            value: 1.0,
            valence: None,
            tags: vec![],
            source_kind: "engine".into(),
            source_trust: m.trust,
            at: now,
        }])?;
        // The survivor gains support, a re-encounter use event and a re-appraisal (ingestion §3.7).
        txn.update_memories(&[MemoryChange {
            rid: c.rid,
            support_add: Some(1),
            ..Default::default()
        }])?;
        super::decay::use_memory(txn, &c, crate::model::activation::Use::Reencounter, now, now)?;
        super::appraise::request(txn, &[c.rid], now)?;
        txn.append_events(&[NewEvent {
            at: now,
            kind: EventKind::StatusChanged as i32,
            subject: format!("m:{}", m.id.hyphenated()),
            session: m.session.clone(),
            data: vec![
                ("to".into(), "retired".into()),
                ("reason".into(), "merged".into()),
                ("into".into(), c.r#ref.clone()),
            ],
        }])?;
        return Ok(true);
    }
    Ok(false)
}

/// A later assertion wins the overlap, subject to trust. A continuation inherits the
/// assertion's precedence and only competes over the part of its interval it covers.
fn supersede(txn: &mut dyn WriteTxn, m: &Memory, c: &Claim, now: Millis) -> Result<(), ApiError> {
    let mut f = MemoryFilter::current(now);
    f.at = TimeSel::Any;
    let edges = txn.edges(&f, &[c.subject], Some(std::slice::from_ref(&c.predicate)), Direction::Out, None)?;
    // SPEC: storage §3.3 speaks of "a new current value"; E1a treats a claim with the same object
    // as the same value (no supersession: content dedupe and recall's collapse handle twins).
    let others: Vec<MemRid> = edges
        .iter()
        .filter(|e| e.memory != m.rid && e.object != c.object)
        .map(|e| e.memory)
        .collect();
    let me = txn.memories(&[m.rid])?.pop().unwrap_or_else(|| m.clone());
    let mut existing = Vec::new();
    for row in txn.memories(&others)?.into_iter().filter(|row| overlaps(&me, row)) {
        existing.push((crate::write::interval::precedence(txn, &row)?, row));
    }
    // Clip the incoming assertion against higher-precedence segments first. Its surviving
    // segments then mask lower-precedence assertions only where they actually overlap.
    existing.sort_by_key(|(key, _)| std::cmp::Reverse(*key));
    let priority = crate::write::interval::precedence(txn, &me)?;
    let mut incoming = vec![me];
    for (key, mut other) in existing {
        let wins = priority > key;
        let (winner_trust, loser_trust) = if wins { (m.trust, other.trust) } else { (other.trust, m.trust) };
        if !winner_trust.may_supersede(loser_trust) {
            if !incoming.iter().any(|piece| overlaps(piece, &other)) {
                continue;
            }
            txn.put_links(&[Link {
                from: m.rid,
                kind: LinkType::Contradicts,
                to: other.rid,
                weight: 1.0,
                created_at: now,
            }])?;
            txn.put_signals(&[SignalWrite {
                memory: m.rid,
                channel: "surprise".into(),
                value: 1.0,
                valence: None,
                tags: vec![],
                source_kind: "engine".into(),
                source_trust: m.trust,
                at: now,
            }])?;
            continue;
        }
        // Right-to-left subtraction retains the original ref on the left interval. Any
        // right fragment of an existing assertion cannot overlap an earlier incoming piece.
        incoming.sort_by_key(|piece| std::cmp::Reverse(piece.valid_from));
        let mut tails = Vec::new();
        for piece in &mut incoming {
            if !overlaps(piece, &other) {
                continue;
            }
            if wins {
                trim_overlap(txn, piece, &mut other, true, now)?;
            } else {
                tails.extend(trim_overlap(txn, &mut other, piece, false, now)?);
            }
        }
        incoming.extend(tails);
    }
    Ok(())
}

fn overlaps(a: &Memory, b: &Memory) -> bool {
    let start = a.valid_from.max(b.valid_from);
    a.valid_at(start) && b.valid_at(start)
}

fn trim_overlap(
    txn: &mut dyn WriteTxn,
    winner: &mut Memory,
    loser: &mut Memory,
    record_winner: bool,
    now: Millis,
) -> Result<Option<Memory>, ApiError> {
    let tail = crate::write::interval::preserve_tail(txn, loser, winner.valid_to, now)?;
    loser.valid_to = Some(winner.valid_from.max(loser.valid_from));
    let mut changes = vec![MemoryChange {
        rid: loser.rid,
        valid_to: Some(loser.valid_to),
        ..Default::default()
    }];
    if record_winner && winner.supersedes.is_none() {
        winner.supersedes = Some(loser.rid);
        changes.push(MemoryChange {
            rid: winner.rid,
            supersedes: Some(winner.supersedes),
            ..Default::default()
        });
    }
    txn.update_memories(&changes)?;
    txn.put_links(&[Link {
        from: winner.rid,
        kind: LinkType::Supersedes,
        to: loser.rid,
        weight: 1.0,
        created_at: now,
    }])?;
    txn.append_events(&[NewEvent {
        at: now,
        kind: EventKind::Superseded as i32,
        subject: format!("m:{}", loser.id.hyphenated()),
        session: None,
        data: vec![("by".into(), winner.r#ref.clone())],
    }])?;
    Ok(tail)
}
