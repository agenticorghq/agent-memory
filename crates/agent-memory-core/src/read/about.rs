//! `about` (interfaces §8.3, recall §5): everything the agent knows about one entity, in one
//! bounded call.
//!
//! Resolve (ref, identity, exact name or alias; `self`; a name that no entity bears answers with the
//! memories whose text has it); rules (target or `applies_to`, and the
//! conflict walk's targets; never dropped, outside the fence); facts (memories linked to the
//! entity, or naming it in their text, that are semantic or procedural, claims of the `attribute`, `structural`, `lineage` and
//! custom families; collapsed by cardinality; by trust, salience, recency); relations (claims of
//! the `social` and `work` families, one hop, with direction); episodes (episodic memories
//! mentioning it, by `0.5 · recency + 0.5 · salience`); timeline on request (every version, oldest
//! first); relationship (the agent's relationship core memory and the entity's stats) and appraisal
//! (emotions, valence trend, most salient memories) for people, agents, teams and projects
//! (`read/about_sections.rs`); sources (C4a, `read/about_sources.rs`): a document's projection
//! by anchor, or the documents an entity's memories came from. Sections share
//! the budget left after the rules (profile 10 %, facts 20 %, relations 15 %, relationship 15 %,
//! episodes 25 %, sources 10 %, appraisal 5 %; unused shares pass on), whole lines only, at most
//! `per_section` items each, with a `MORE` line and a cursor per cut section.

use agent_memory_proto::time::{format_day, timestamp_ms};
use agent_memory_proto::v1::{self as wire, AboutInput, AboutItem, AboutOutput, AboutPage, AboutRelation, AboutRelations, AboutSection};

use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::{Kind, Trust};
use crate::model::identity::{CoreStatus, LineageRole};
use crate::model::{node_to_wire, predicates};
use crate::read::entities::{ambiguous, resolve, Resolved};
use crate::read::recall::{pack, rank};
use crate::read::walk::{self, Key};
use crate::read::{about_sections, about_sources, privacy::Privacy, said_by::SaidBy, trace};
use crate::render::Text;
use crate::sanitize::for_render;
use crate::storage::*;
use crate::text::estimate_tokens;

pub const DEFAULT_MAX_TOKENS: u32 = 800;
pub const DEFAULT_PER_SECTION: u32 = 5;
/// Mentions read per entity for its sections.
const MENTIONS: u32 = 2_000;

pub(super) fn admitted_memories(
    txn: &dyn ReadTxn,
    mut memories: Vec<Memory>,
    filter: &MemoryFilter,
    scope: EpisodeEvidenceScope,
    privacy: &Privacy,
) -> Result<Vec<Memory>, StoreError> {
    memories.retain(|m| !m.is_rule() && filter.admits(m) && m.valid_from <= scope.effective_at);
    let rids: Vec<MemRid> = memories.iter().map(|m| m.rid).collect();
    let private = privacy.hidden_memories(txn, &rids)?;
    let unsupported = trace::unsupported_memories(txn, &memories, scope, privacy)?;
    let mut sources: Vec<SourceRid> = memories.iter().filter_map(|m| m.source.as_ref().map(|s| s.source)).collect();
    sources.sort_unstable();
    sources.dedup();
    let available: std::collections::HashSet<SourceRid> = txn
        .sources(&sources)?
        .into_iter()
        .filter(|s| s.first_read_at <= scope.effective_at && s.state != 2 && !privacy.hides_node(s.node) && !privacy.hides_text(&s.uri))
        .map(|s| s.rid)
        .collect();
    memories.retain(|m| {
        !private.contains(&m.rid) && !unsupported.contains(&m.rid) && m.source.as_ref().is_none_or(|s| available.contains(&s.source))
    });
    Ok(memories)
}

pub(super) fn admitted_cores(
    txn: &dyn ReadTxn,
    mut cores: Vec<CoreMemory>,
    filter: &MemoryFilter,
    scope: EpisodeEvidenceScope,
    privacy: &Privacy,
) -> Result<Vec<CoreMemory>, StoreError> {
    cores.retain(|c| {
        c.status.in_self_model()
            && c.proposed_at <= scope.effective_at
            && c.activated_at.is_none_or(|t| t <= scope.effective_at)
            && c.counterpart.is_none_or(|n| !privacy.hides_node(n))
    });
    let mut admitted = Vec::new();
    for c in cores {
        let mut rids = vec![c.memory];
        if let Some(seq) = c.last_change {
            if txn.identity_change(seq)?.is_some_and(|change| change.at > scope.effective_at) {
                continue;
            }
            let support: Vec<_> = txn
                .identity_lineage(seq)?
                .into_iter()
                .filter(|l| l.role == LineageRole::Support)
                .collect();
            for l in &support {
                rids.extend(txn.by_id(&l.memory_id)?);
            }
            if rids.len() != 1 + support.len() {
                continue;
            }
        }
        let rows = admitted_memories(txn, txn.memories(&rids)?, filter, scope, privacy)?;
        if rids.iter().all(|rid| rows.iter().any(|m| m.rid == *rid)) {
            admitted.push(c);
        }
    }
    Ok(admitted)
}

fn redact_node_view(node: &mut Node, at: Millis, privacy: &Privacy) {
    if node.updated_at > at {
        node.aliases.clear();
        node.identities.clear();
        node.summary = None;
    } else {
        node.aliases.retain(|s| !privacy.hides_text(s));
        node.identities.retain(|s| !privacy.hides_text(s));
        if node.summary.as_ref().is_some_and(|s| privacy.hides_text(s)) {
            node.summary = None;
        }
    }
}

/// A section's family (claims in `social` and `work` are relations only).
fn relation_family(pred: &str) -> bool {
    predicates::lookup(pred).is_some_and(|p| p.family == "social" || p.family == "work")
}

fn item(m: &Memory) -> AboutItem {
    AboutItem {
        r#ref: m.r#ref.clone(),
        text: m.text.clone(),
        trust: m.trust.to_wire(),
        at: Some(agent_memory_proto::time::ms_timestamp(m.valid_from)),
        salience: Some(m.appraisal.salience),
        emotion: (m.appraisal.emotion != 0).then_some(m.appraisal.emotion),
        stale: m.stale,
    }
}

fn label(t: Trust) -> String {
    if t == Trust::Agent {
        String::new()
    } else {
        format!(" [{}]", t.word())
    }
}

fn fact_line(m: &Memory) -> String {
    format!(
        "- {} {} (since {}){}",
        m.r#ref,
        for_render(&pack::cut_gist(&m.text, &m.r#ref)),
        format_day(m.valid_from),
        label(m.trust)
    )
}

fn episode_line(m: &Memory) -> String {
    format!(
        "- {} {} {}{}",
        m.r#ref,
        format_day(m.valid_from),
        for_render(&pack::cut_gist(&m.text, &m.r#ref)),
        label(m.trust)
    )
}

fn timeline_line(m: &Memory) -> String {
    let to = m.valid_to.map(format_day).unwrap_or_default();
    format!(
        "- {} {}..{} {}{}",
        m.r#ref,
        format_day(m.valid_from),
        to,
        for_render(&pack::cut_gist(&m.text, &m.r#ref)),
        label(m.trust)
    )
}

/// The offset of a section's cursor (`f:5`), or 0.
fn offset(input: &AboutInput, section: &str, letter: char) -> Result<usize, ApiError> {
    match input.cursors.get(section) {
        None => Ok(0),
        Some(c) => c
            .strip_prefix(letter)
            .and_then(|r| r.strip_prefix(':'))
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| ApiError::invalid(format!("cursors.{section}"), "not a cursor of this section")),
    }
}

/// A section's lines packed within its share: `(taken, next offset when cut)`.
struct Cut {
    taken: usize,
    next: Option<usize>,
}

/// Takes whole lines from `start` within `per` items and `budget` tokens.
fn take(lines: &[String], start: usize, per: usize, header: &str, budget: &mut u32) -> Cut {
    let mut used = 0u32;
    let mut taken = 0;
    for l in lines.iter().skip(start).take(per) {
        let c = estimate_tokens(l) + 1 + if taken == 0 { estimate_tokens(header) + 1 } else { 0 };
        if used + c > *budget {
            break;
        }
        used += c;
        taken += 1;
    }
    *budget -= used;
    let next = (start + taken < lines.len()).then_some(start + taken);
    Cut { taken, next }
}

/// The section budget: shares of what the rules leave, unused shares passing on.
struct Budget {
    remaining: u32,
    carry: u32,
    per: usize,
    more: Vec<String>,
    truncated: bool,
}

impl Budget {
    fn share(&mut self, pct: u32) -> u32 {
        let b = self.remaining * pct / 100 + self.carry;
        self.carry = 0;
        b
    }

    /// Packs one section's lines from its cursor; returns `(start, taken, next cursor)`.
    // SPEC: interfaces §8.3 sets `meta.truncated` without saying whether a `per_section` cut counts;
    // E1b sets it whenever a section returns a next cursor (cut by `per_section` or the budget),
    // which is also when the `MORE` line appears.
    fn page(
        &mut self,
        input: &AboutInput,
        (name, header, letter): (&'static str, &'static str, char),
        lines: &[String],
        pct: u32,
        text: &mut Text,
    ) -> Result<(usize, usize, Option<String>), ApiError> {
        let start = offset(input, name, letter)?.min(lines.len());
        let mut b = self.share(pct);
        let cut = take(lines, start, self.per, header, &mut b);
        self.carry = b;
        for l in &lines[start..start + cut.taken] {
            text.line(header, l.clone());
        }
        let next = cut.next.map(|n| format!("{letter}:{n}"));
        if next.is_some() {
            self.truncated = true;
            self.more.push(format!("{name} {}", lines.len() - start - cut.taken));
        }
        Ok((start, cut.taken, next))
    }
}

/// What `about` leaves behind, like `recall` (ingestion §3.8): the shown memories' exposures, a
/// `recalled` event, and, for a drill-down (a section or a cursor asked for), an `opened` use
/// event for each shown memory.
fn side_effects(ctx: &Ctx, input: &AboutInput, node: &Node, shown: &[(MemRid, String)]) -> Result<(), ApiError> {
    use crate::runtime::side_effects::Effect;
    let scope = match (ctx.meta.trajectory.as_deref().filter(|t| !t.is_empty()), ctx.session_id()) {
        (Some(t), _) => Some(format!("t:{t}")),
        (None, Some(s)) => Some(format!("s:{s}")),
        (None, None) => None,
    };
    let drill = !input.sections.is_empty() || !input.cursors.is_empty();
    let mut effects = Vec::new();
    for (i, (rid, _)) in shown.iter().enumerate() {
        if let Some(scope) = &scope {
            effects.push(Effect::Exposure {
                scope: scope.clone(),
                rid: *rid,
                rank: i as u32 + 1,
            });
        }
        if drill {
            effects.push(Effect::Use {
                rid: *rid,
                kind: crate::model::activation::Use::Opened,
                at: ctx.now,
            });
        }
    }
    let asked = if node.r#ref.is_empty() { &node.name } else { &node.r#ref };
    effects.push(Effect::Recalled {
        refs: shown.iter().take(20).map(|x| x.1.clone()).collect(),
        query_hash: blake3::hash(format!("about {asked}").as_bytes()).to_hex()[..16].to_string(),
        session: ctx.session_id(),
        at: ctx.now,
    });
    ctx.engine.side_effects.push(ctx.agent()?, effects);
    Ok(())
}

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: AboutInput = decode_input(input)?;
    for _ in 0..2 {
        if let Some(output) = read(ctx, &input)? {
            return Ok(output);
        }
    }
    Err(ApiError::busy_because("privacy state changed during read", 100))
}

fn read(ctx: &mut Ctx, input: &AboutInput) -> Result<Option<Output>, ApiError> {
    let max_tokens = input.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS);
    if max_tokens == 0 || max_tokens > 8_000 {
        return Err(ApiError::invalid("max_tokens", "max_tokens is 1 to 8,000"));
    }
    let per = input.per_section.unwrap_or(DEFAULT_PER_SECTION);
    if per == 0 || per > 50 {
        return Err(ApiError::invalid("per_section", "per_section is 1 to 50"));
    }
    let per = per as usize;
    let mut sections: Vec<AboutSection> = Vec::new();
    for (i, s) in input.sections.iter().enumerate() {
        match AboutSection::try_from(*s) {
            Ok(AboutSection::Unspecified) | Err(_) => return Err(ApiError::invalid(format!("sections[{i}]"), "unknown section")),
            Ok(s) => sections.push(s),
        }
    }
    if sections.is_empty() {
        sections = vec![
            AboutSection::Profile,
            AboutSection::Rules,
            AboutSection::Facts,
            AboutSection::Relations,
            AboutSection::Relationship,
            AboutSection::Episodes,
            AboutSection::Sources,
            AboutSection::Appraisal,
        ];
    }
    let want = |s: AboutSection| sections.contains(&s);
    let t = input.as_of.as_ref().map(timestamp_ms).unwrap_or(ctx.now);
    let mut filter = MemoryFilter::current(ctx.now);
    if input.as_of.is_some() {
        filter.at = TimeSel::AsOf(t);
    }
    filter.min_trust = Some(Trust::Agent);
    filter.own_trajectory = ctx.meta.trajectory.clone();
    let store = ctx.store()?.clone();
    let indexing = crate::dispatch::indexing_line(ctx)?;
    let snapshot = store.read()?;
    let txn = snapshot.as_ref();
    let privacy = Privacy::load(txn)?;
    let episode_scope = EpisodeEvidenceScope {
        effective_at: t,
        knowledge_revision: txn.knowledge_revision()?,
        include_untrusted: false,
    };
    let not_found = || ApiError::not_found(format!("no entity \"{}\" in this memory", for_render(&input.entity))).field("entity");
    let available_node =
        |n: &Node| n.created_at <= t && n.trust != Trust::External && !privacy.hides_node(n.rid) && !privacy.hides_text(&n.name);
    let (mut node, by, inspecting_placeholder) = match resolve(txn, &input.entity)? {
        Resolved::One(n, by) => {
            let inspecting = input.as_of.is_none()
                && matches!(by, wire::ResolvedBy::Name | wire::ResolvedBy::Ref)
                && privacy.is_completed_placeholder(n.rid);
            let uncertain_alias = n.updated_at > t && matches!(by, wire::ResolvedBy::Alias | wire::ResolvedBy::Identity);
            if !(available_node(&n) || inspecting) || uncertain_alias {
                return Err(not_found());
            }
            (*n, by, inspecting)
        }
        Resolved::Ambiguous(mut ns) => {
            ns.retain(|n| available_node(n) && n.updated_at <= t);
            match ns.len() {
                0 => return Err(not_found()),
                1 => {
                    let n = ns.remove(0);
                    let by = if input.entity.trim() == n.r#ref {
                        wire::ResolvedBy::Ref
                    } else if crate::text::name_key(&input.entity) == n.name_key {
                        wire::ResolvedBy::Name
                    } else {
                        wire::ResolvedBy::Alias
                    };
                    (n, by, false)
                }
                _ => {
                    for n in &mut ns {
                        n.summary = Some(String::new());
                    }
                    let error = ambiguous(txn, &input.entity, &ns, "entity", t)?;
                    drop(snapshot);
                    return if privacy.is_current(store.read()?.as_ref())? {
                        Err(error)
                    } else {
                        Ok(None)
                    };
                }
            }
        }
        // Agents often save a fact without saying whom it is about: what names it is still known.
        Resolved::NotFound if about_sections::is_name(&input.entity) && !privacy.hides_text(&input.entity) => {
            (about_sections::unlinked(&input.entity), wire::ResolvedBy::Unspecified, false)
        }
        Resolved::NotFound => return Err(not_found()),
    };
    let unlinked = by == wire::ResolvedBy::Unspecified;
    let inspection_privacy = inspecting_placeholder.then(|| privacy.for_placeholder_inspection(node.rid));
    let visible = inspection_privacy.as_ref().unwrap_or(&privacy);
    redact_node_view(&mut node, t, visible);

    // Rules: the entity as target or applies_to, and the walk's targets.
    let mut delivered = Vec::new();
    if want(AboutSection::Rules) {
        let rules = visible.filter_rules(txn, walk::rules_at(txn, ctx.now)?)?;
        let depth = if input.as_of.is_some() { 0 } else { 3 };
        let key = if unlinked {
            Key::Virtual(node.name.clone())
        } else {
            Key::Node(node.rid)
        };
        let w = walk::walk_scoped(txn, &filter, &[(key, node.name.clone())], &[], depth, visible)?;
        delivered = walk::deliver(&rules, &[node.rid], &w);
        for rule in &rules {
            if rule.rule.rule_scope == Some(crate::model::enums::RuleScope::Always)
                && rule.rule.status == crate::model::enums::Status::Active
                && !delivered.iter().any(|d| d.rule.rule.rid == rule.rule.rid)
            {
                delivered.push(walk::Delivery {
                    rule: rule.clone(),
                    via: wire::RuleVia::Always,
                    path: vec![],
                });
            }
        }
    }

    // The entity's memories (every role, or named in their text), then the sections they fall in.
    let mentions = txn.mentions_of(node.rid, MentionOrder::Recent, &filter, MENTIONS)?;
    let mut candidates_exhausted = mentions.next_offset.is_some();
    let mut seen = std::collections::HashSet::new();
    let mut rids: Vec<MemRid> = mentions.items.iter().map(|m| m.memory).filter(|r| seen.insert(*r)).collect();
    let linked = rids.len();
    let lex = ctx.engine.lexical_config();
    rids.extend(
        about_sections::naming(txn, &node, &filter, &lex)?
            .into_iter()
            .filter(|r| seen.insert(*r)),
    );
    let mut mems = admitted_memories(txn, txn.memories(&rids)?, &filter, episode_scope, visible)?;
    if unlinked && mems.is_empty() {
        return Err(not_found());
    }
    if rids.len() > linked {
        mems.sort_by(|a, b| b.valid_from.cmp(&a.valid_from).then(b.rid.cmp(&a.rid)));
    }
    let scoped_stats = input.as_of.is_some() || !visible.is_empty() || rids.len() > linked || linked != mems.len();
    let stats = if want(AboutSection::Relationship) || want(AboutSection::Appraisal) {
        about_sections::stats_of(txn, &node, &mems, scoped_stats)?
    } else {
        Default::default()
    };
    // C4a: a document's anchored memories show in its sources section, not in facts or episodes.
    let srcs = about_sources::build(txn, &node, &mems, t, visible)?;
    let mems: Vec<Memory> = if about_sources::is_document(&node) {
        mems.into_iter()
            .filter(|m| !m.source.as_ref().is_some_and(|s| srcs.own.contains(&s.source)))
            .collect()
    } else {
        mems
    };
    // SPEC: recall §5.1 step 4 puts "the other semantic memories" in facts and step 7 episodic
    // ones in episodes, which leaves lessons (procedural) in no section; E1b lists them in facts.
    let claim_rel = |m: &Memory| m.subject_rid.is_some() && m.triple.as_ref().is_some_and(|tr| relation_family(&tr.predicate));
    let same_words = SaidBy::load(txn, &rank::same_words(mems.iter()))?;
    let mut facts: Vec<Memory> = rank::collapse(
        mems.iter()
            .filter(|m| !claim_rel(m) && !matches!(m.kind(), Kind::Event | Kind::Observation))
            .map(|m| (m.clone(), 0.0))
            .collect(),
        &same_words,
    )
    .into_iter()
    .map(|x| x.0)
    .collect();
    facts.sort_by(|a, b| {
        b.trust
            .rank()
            .cmp(&a.trust.rank())
            .then(b.appraisal.salience.total_cmp(&a.appraisal.salience))
            .then(b.valid_from.cmp(&a.valid_from))
            .then(b.rid.cmp(&a.rid))
    });
    let episodic: Vec<&Memory> = mems
        .iter()
        .filter(|m| matches!(m.kind(), Kind::Event | Kind::Observation))
        .collect();
    let n = episodic.len().max(1) as f64;
    let mut episodes: Vec<(f64, &Memory)> = episodic
        .iter()
        .enumerate()
        .map(|(i, m)| (0.5 * (1.0 - i as f64 / n) + 0.5 * f64::from(m.appraisal.salience), *m))
        .collect();
    episodes.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.rid.cmp(&a.1.rid)));
    let episodes: Vec<Memory> = episodes.into_iter().map(|x| x.1.clone()).collect();
    let edges: Vec<Edge> = txn
        .edges(&filter, &[node.rid], None, Direction::Both, None)?
        .into_iter()
        .filter(|e| relation_family(&e.predicate))
        .collect();
    let mut others: Vec<NodeRid> = edges
        .iter()
        .map(|e| if e.subject == node.rid { e.object } else { e.subject })
        .collect();
    others.sort();
    others.dedup();
    let mut other_nodes = txn.nodes(&others)?;
    other_nodes.retain(|n| n.created_at <= t && n.trust != Trust::External && !visible.hides_node(n.rid) && !visible.hides_text(&n.name));
    for n in &mut other_nodes {
        redact_node_view(n, t, visible);
    }
    let edge_mems = admitted_memories(
        txn,
        txn.memories(&edges.iter().map(|e| e.memory).collect::<Vec<_>>())?,
        &filter,
        episode_scope,
        visible,
    )?;
    let mut relations: Vec<(AboutRelation, String)> = Vec::new();
    for e in &edges {
        let out = e.subject == node.rid;
        let other = if out { e.object } else { e.subject };
        let (Some(o), Some(m)) = (
            other_nodes.iter().find(|x| x.rid == other),
            edge_mems.iter().find(|x| x.rid == e.memory),
        ) else {
            continue;
        };
        let shown = if out {
            e.predicate.clone()
        } else {
            predicates::lookup(&e.predicate)
                .and_then(|p| p.inverse.map(str::to_string))
                .unwrap_or_else(|| format!("<-{}", e.predicate))
        };
        let line = format!(
            "- {shown} {} (since {}) {}{}",
            for_render(&o.name),
            format_day(e.valid_from),
            m.r#ref,
            label(e.trust)
        );
        relations.push((
            AboutRelation {
                r#ref: m.r#ref.clone(),
                predicate: e.predicate.clone(),
                direction: if out { wire::Direction::Out } else { wire::Direction::In } as i32,
                other: Some(node_to_wire(o)),
                valid_from: Some(agent_memory_proto::time::ms_timestamp(e.valid_from)),
                valid_to: e.valid_to.map(agent_memory_proto::time::ms_timestamp),
                trust: e.trust.to_wire(),
            },
            line,
        ));
    }
    let timeline: Vec<Memory> = if want(AboutSection::Timeline) {
        let mut any = filter.clone();
        any.at = TimeSel::Any;
        let page = txn.mentions_of(node.rid, MentionOrder::Recent, &any, MENTIONS)?;
        candidates_exhausted |= page.next_offset.is_some();
        let mut rids: Vec<MemRid> = page.items.iter().map(|m| m.memory).collect();
        rids.extend(about_sections::naming(txn, &node, &any, &lex)?);
        rids.sort();
        rids.dedup();
        let mut v = admitted_memories(txn, txn.memories(&rids)?, &any, episode_scope, visible)?;
        v.sort_by(|a, b| {
            a.valid_from
                .cmp(&b.valid_from)
                .then(a.recorded_at.cmp(&b.recorded_at))
                .then(a.rid.cmp(&b.rid))
        });
        v
    } else {
        vec![]
    };

    // Pack: rules first (never dropped), then the sections in order with their shares.
    let mut text = Text::new();
    for d in &delivered {
        text.rule(pack::delivered_line(d));
    }
    if input.as_of.is_none() {
        for l in crate::read::reminders::lines(txn, &[node.rid], &[], &[])? {
            if !visible.hides_text(&l) {
                text.line("REMINDERS", l);
            }
        }
    }
    let rules_tokens = estimate_tokens(&text.render());
    let mut warnings = Vec::new();
    if walk::contradiction(&delivered) {
        warnings.push("rule_contradiction".to_string());
    }
    if rules_tokens > max_tokens {
        warnings.push("rules_over_budget".to_string());
    }
    let fence = estimate_tokens(crate::sanitize::FENCE_OPEN) + estimate_tokens(crate::sanitize::FENCE_CLOSE) + 2;
    let remaining = max_tokens
        .saturating_sub(rules_tokens)
        .saturating_sub(fence)
        .saturating_sub(estimate_tokens(indexing));
    let mut bud = Budget {
        remaining,
        carry: 0,
        per,
        more: vec![],
        truncated: false,
    };
    // Profile.
    if want(AboutSection::Profile) {
        let mut b = bud.share(10);
        let aka = if node.aliases.is_empty() {
            String::new()
        } else {
            format!(" aka {}", node.aliases.iter().map(|a| for_render(a)).collect::<Vec<_>>().join(", "))
        };
        let kind = if unlinked { "named in" } else { node.kind.as_str() };
        let line = format!("ABOUT {} ({}){aka}", for_render(&node.name), for_render(kind));
        let c = estimate_tokens(&line) + 1;
        if c <= b {
            text.line("_PROFILE", line);
            b -= c;
        } else {
            bud.truncated = true;
        }
        // `about self` adds what the agent knows about itself: its self-knowledge core memories
        // (recall §5.2), whole lines within the profile's share.
        if node.is_self {
            let cores = admitted_cores(
                txn,
                txn.core_memories(&[CoreStatus::Active, CoreStatus::Probation])?,
                &filter,
                episode_scope,
                visible,
            )?;
            for l in about_sections::self_knowledge(txn, &cores)? {
                let c = estimate_tokens(&l) + 1;
                if c > b {
                    bud.truncated = true;
                    break;
                }
                text.line("SELF", l);
                b -= c;
            }
        }
        bud.carry = b;
    }
    let mut out = AboutOutput {
        entity: (!unlinked).then(|| node_to_wire(&node)),
        resolved_by: by as i32,
        rules: delivered.iter().map(|d| d.to_wire()).collect(),
        sources: Some(Default::default()),
        ..Default::default()
    };
    let mut cursor_hint = None;
    // The lines of a section, those of the page asked for with who said it.
    let signed = |rows: &[Memory], line: fn(&Memory) -> String, start: usize| -> Result<Vec<String>, StoreError> {
        let page: Vec<MemRid> = rows.iter().skip(start).take(per).map(|m| m.rid).collect();
        let said_by = SaidBy::load(txn, &page)?;
        Ok(rows.iter().map(|m| said_by.sign(m.rid, line(m))).collect())
    };
    // The memories the answer shows, for the read's side effects (ingestion §3.8).
    let mut shown: Vec<(MemRid, String)> = Vec::new();
    if want(AboutSection::Facts) {
        let lines = signed(&facts, fact_line, offset(input, "facts", 'f')?)?;
        let (s, n, next) = bud.page(input, ("facts", "FACTS", 'f'), &lines, 20, &mut text)?;
        cursor_hint = cursor_hint.or(next.clone().map(|c| ("facts", c)));
        shown.extend(facts[s..s + n].iter().map(|m| (m.rid, m.r#ref.clone())));
        out.facts = Some(AboutPage {
            items: facts[s..s + n].iter().map(item).collect(),
            total: facts.len() as u32,
            next_cursor: next,
        });
    }
    if want(AboutSection::Relations) {
        let lines: Vec<String> = relations.iter().map(|r| r.1.clone()).collect();
        let (s, n, next) = bud.page(input, ("relations", "RELATIONS", 'r'), &lines, 15, &mut text)?;
        cursor_hint = cursor_hint.or(next.clone().map(|c| ("relations", c)));
        out.relations = Some(AboutRelations {
            items: relations[s..s + n].iter().map(|r| r.0.clone()).collect(),
            total: relations.len() as u32,
            next_cursor: next,
        });
    }
    if want(AboutSection::Relationship) {
        let core = admitted_cores(
            txn,
            txn.relationship(node.rid)?.into_iter().collect(),
            &filter,
            episode_scope,
            visible,
        )?
        .pop();
        match about_sections::relationship(txn, &node, &mems, &stats, core, &item)? {
            Some(rel) => {
                let (s, n, next) = bud.page(input, ("relationship", "RELATIONSHIP (yours)", 'p'), &rel.lines, 15, &mut text)?;
                cursor_hint = cursor_hint.or(next.map(|c| ("relationship", c)));
                out.relationship = if s == 0 { rel.typed(n) } else { None };
            }
            // Not a person, agent, team or project, or never met: the share passes on.
            None => bud.carry += bud.remaining * 15 / 100,
        }
    }
    if want(AboutSection::Episodes) {
        let lines = signed(&episodes, episode_line, offset(input, "episodes", 'e')?)?;
        let (s, n, next) = bud.page(input, ("episodes", "EPISODES", 'e'), &lines, 25, &mut text)?;
        cursor_hint = cursor_hint.or(next.clone().map(|c| ("episodes", c)));
        shown.extend(episodes[s..s + n].iter().map(|m| (m.rid, m.r#ref.clone())));
        out.episodes = Some(AboutPage {
            items: episodes[s..s + n].iter().map(item).collect(),
            total: episodes.len() as u32,
            next_cursor: next,
        });
    }
    if want(AboutSection::Sources) {
        if srcs.lines.is_empty() {
            bud.carry += bud.remaining * 10 / 100;
            out.sources = Some(Default::default());
        } else {
            let (s, n, next) = bud.page(input, ("sources", "SOURCES", 's'), &srcs.lines, 10, &mut text)?;
            cursor_hint = cursor_hint.or(next.clone().map(|c| ("sources", c)));
            shown.extend(
                srcs.rows[s..s + n]
                    .iter()
                    .filter_map(|r| r.1.as_ref().map(|m| (m.rid, m.r#ref.clone()))),
            );
            out.sources = Some(about_sources::typed(txn, &srcs, s, n, next, &item)?);
        }
    }
    if want(AboutSection::Appraisal) {
        match about_sections::appraisal(&mems, &stats, &item) {
            Some(ap) => {
                let (s, n, next) = bud.page(input, ("appraisal", "APPRAISAL", 'a'), &ap.lines, 5, &mut text)?;
                cursor_hint = cursor_hint.or(next.map(|c| ("appraisal", c)));
                out.appraisal = if s == 0 { ap.typed(n) } else { None };
            }
            None => bud.carry += bud.remaining * 5 / 100,
        }
    }
    if want(AboutSection::Timeline) {
        let lines = signed(&timeline, timeline_line, offset(input, "timeline", 't')?)?;
        let (s, n, next) = bud.page(input, ("timeline", "TIMELINE", 't'), &lines, 0, &mut text)?;
        cursor_hint = cursor_hint.or(next.clone().map(|c| ("timeline", c)));
        out.timeline = Some(AboutPage {
            items: timeline[s..s + n].iter().map(item).collect(),
            total: timeline.len() as u32,
            next_cursor: next,
        });
    }
    if let Some((section, c)) = cursor_hint {
        text.after(format!(
            "MORE {}: about {} --section {section} --cursor {c}",
            bud.more.join(", "),
            if unlinked {
                format!("{:?}", for_render(&node.name))
            } else {
                node.r#ref.clone()
            }
        ));
    }
    drop(snapshot);
    if !privacy.is_current(store.read()?.as_ref())? {
        return Ok(None);
    }
    if !ctx.meta.dry_run {
        side_effects(ctx, input, &node, &shown)?;
    }
    let mut rendered = text.render();
    // The line stays within `max_tokens` too.
    if estimate_tokens(&format!("{rendered}{indexing}")) <= max_tokens {
        rendered.push_str(indexing);
    }
    if ctx.render_text() {
        out.text = rendered.clone();
    }
    let mut o = Output::new(&out);
    o.text = Some(rendered);
    o.truncated = bud.truncated;
    o.warnings = warnings;
    if candidates_exhausted {
        o.degraded.push("about_candidates_exhausted".into());
    }
    Ok(Some(o))
}
