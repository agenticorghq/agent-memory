//! `about` (interfaces §8.3, recall §5): everything the agent knows about one entity, in one
//! bounded call.
//!
//! Resolve (ref, identity, exact name or alias; `self`); rules (target or `applies_to`, and the
//! conflict walk's targets; never dropped, outside the fence); facts (memories mentioning the
//! entity that are semantic or procedural, claims of the `attribute`, `structural`, `lineage` and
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
use crate::model::{node_to_wire, predicates};
use crate::read::entities::{ambiguous, resolve, Resolved};
use crate::read::recall::{pack, rank};
use crate::read::walk::{self, Key};
use crate::read::{about_sections, about_sources};
use crate::render::Text;
use crate::sanitize::for_render;
use crate::storage::*;
use crate::text::estimate_tokens;

pub const DEFAULT_MAX_TOKENS: u32 = 800;
pub const DEFAULT_PER_SECTION: u32 = 5;
/// Mentions read per entity for its sections.
const MENTIONS: u32 = 2_000;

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
    effects.push(Effect::Recalled {
        refs: shown.iter().take(20).map(|x| x.1.clone()).collect(),
        query_hash: blake3::hash(format!("about {}", node.r#ref).as_bytes()).to_hex()[..16].to_string(),
        session: ctx.session_id(),
        at: ctx.now,
    });
    ctx.engine.side_effects.push(ctx.agent()?, effects);
    Ok(())
}

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: AboutInput = decode_input(input)?;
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
    filter.own_trajectory = ctx.meta.trajectory.clone();
    let store = ctx.store()?.clone();
    let txn = store.read()?;
    let txn = txn.as_ref();
    let (node, by) = match resolve(txn, &input.entity)? {
        Resolved::One(n, by) => (*n, by),
        Resolved::Ambiguous(ns) => return Err(ambiguous(txn, &input.entity, &ns, "entity", ctx.now)?),
        Resolved::NotFound => {
            return Err(ApiError::not_found(format!("no entity \"{}\" in this memory", for_render(&input.entity))).field("entity"))
        }
    };

    // Rules: the entity as target or applies_to, and the walk's targets.
    let mut delivered = Vec::new();
    if want(AboutSection::Rules) {
        let rules = walk::rules_at(txn, t)?;
        let w = walk::walk(txn, &filter, &[(Key::Node(node.rid), node.name.clone())], &[], 3)?;
        delivered = walk::deliver(&rules, &[node.rid], &w);
    }

    // The entity's memories (every role), then the sections they fall in.
    let mentions = txn.mentions_of(node.rid, MentionOrder::Recent, &filter, MENTIONS)?;
    let mut seen = std::collections::HashSet::new();
    let rids: Vec<MemRid> = mentions.items.iter().map(|m| m.memory).filter(|r| seen.insert(*r)).collect();
    let mems: Vec<Memory> = txn
        .memories(&rids)?
        .into_iter()
        .filter(|m| !m.is_rule() && filter.admits(m))
        .collect();
    // C4a: a document's anchored memories show in its sources section, not in facts or episodes.
    let srcs = about_sources::build(txn, &node, &mems)?;
    let mems: Vec<Memory> = if about_sources::is_document(&node) {
        let own: Vec<SourceRid> = srcs.sources.iter().map(|s| s.rid).collect();
        mems.into_iter()
            .filter(|m| !m.source.as_ref().is_some_and(|s| own.contains(&s.source)))
            .collect()
    } else {
        mems
    };
    // SPEC: recall §5.1 step 4 puts "the other semantic memories" in facts and step 7 episodic
    // ones in episodes, which leaves lessons (procedural) in no section; E1b lists them in facts.
    let claim_rel = |m: &Memory| m.subject_rid.is_some() && m.triple.as_ref().is_some_and(|tr| relation_family(&tr.predicate));
    let mut facts: Vec<Memory> = rank::collapse(
        mems.iter()
            .filter(|m| !claim_rel(m) && !matches!(m.kind(), Kind::Event | Kind::Observation))
            .map(|m| (m.clone(), 0.0))
            .collect(),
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
    let other_nodes = txn.nodes(&others)?;
    let edge_mems = txn.memories(&edges.iter().map(|e| e.memory).collect::<Vec<_>>())?;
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
        let mut rids: Vec<MemRid> = page.items.iter().map(|m| m.memory).collect();
        rids.sort();
        rids.dedup();
        let mut v: Vec<Memory> = txn.memories(&rids)?.into_iter().filter(|m| !m.is_rule()).collect();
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
    for l in crate::read::reminders::lines(txn, &[node.rid], &[], &[])? {
        text.line("REMINDERS", l);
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
    let remaining = max_tokens.saturating_sub(rules_tokens).saturating_sub(fence);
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
        let line = format!("ABOUT {} ({}){aka}", for_render(&node.name), for_render(&node.kind));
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
            for l in about_sections::self_knowledge(txn)? {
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
        entity: Some(node_to_wire(&node)),
        resolved_by: by as i32,
        rules: delivered.iter().map(|d| d.to_wire()).collect(),
        sources: Some(Default::default()),
        ..Default::default()
    };
    let mut cursor_hint = None;
    // The memories the answer shows, for the read's side effects (ingestion §3.8).
    let mut shown: Vec<(MemRid, String)> = Vec::new();
    if want(AboutSection::Facts) {
        let lines: Vec<String> = facts.iter().map(fact_line).collect();
        let (s, n, next) = bud.page(&input, ("facts", "FACTS", 'f'), &lines, 20, &mut text)?;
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
        let (s, n, next) = bud.page(&input, ("relations", "RELATIONS", 'r'), &lines, 15, &mut text)?;
        cursor_hint = cursor_hint.or(next.clone().map(|c| ("relations", c)));
        out.relations = Some(AboutRelations {
            items: relations[s..s + n].iter().map(|r| r.0.clone()).collect(),
            total: relations.len() as u32,
            next_cursor: next,
        });
    }
    if want(AboutSection::Relationship) {
        match about_sections::relationship(txn, &node, &mems, &item)? {
            Some(rel) => {
                let (s, n, next) = bud.page(&input, ("relationship", "RELATIONSHIP (yours)", 'p'), &rel.lines, 15, &mut text)?;
                cursor_hint = cursor_hint.or(next.map(|c| ("relationship", c)));
                out.relationship = if s == 0 { rel.typed(n) } else { None };
            }
            // Not a person, agent, team or project, or never met: the share passes on.
            None => bud.carry += bud.remaining * 15 / 100,
        }
    }
    if want(AboutSection::Episodes) {
        let lines: Vec<String> = episodes.iter().map(episode_line).collect();
        let (s, n, next) = bud.page(&input, ("episodes", "EPISODES", 'e'), &lines, 25, &mut text)?;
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
            let (s, n, next) = bud.page(&input, ("sources", "SOURCES", 's'), &srcs.lines, 10, &mut text)?;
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
        match about_sections::appraisal(txn, &node, &mems, &item)? {
            Some(ap) => {
                let (s, n, next) = bud.page(&input, ("appraisal", "APPRAISAL", 'a'), &ap.lines, 5, &mut text)?;
                cursor_hint = cursor_hint.or(next.map(|c| ("appraisal", c)));
                out.appraisal = if s == 0 { ap.typed(n) } else { None };
            }
            None => bud.carry += bud.remaining * 5 / 100,
        }
    }
    if want(AboutSection::Timeline) {
        let lines: Vec<String> = timeline.iter().map(timeline_line).collect();
        let (s, n, next) = bud.page(&input, ("timeline", "TIMELINE", 't'), &lines, 0, &mut text)?;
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
            node.r#ref
        ));
    }
    side_effects(ctx, &input, &node, &shown)?;
    let rendered = text.render();
    if ctx.render_text() {
        out.text = rendered.clone();
    }
    let mut o = Output::new(&out);
    o.text = Some(rendered);
    o.truncated = bud.truncated;
    o.warnings = warnings;
    Ok(o)
}
