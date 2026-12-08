//! The relationship and appraisal sections of `about` (recall §5.1 steps 6 and 10, P1b B6) and the
//! self-knowledge lines of `about self` (§5.2).

use std::collections::BTreeMap;

use agent_memory_proto::time::{format_day, ms_timestamp};
use agent_memory_proto::v1::{self as wire, AboutAppraisal, AboutItem, AboutRelationship, MonthValence};

use crate::identity::stats;
use crate::identity::wire::core_to_wire;
use crate::model::emotion_word;
use crate::model::identity::{CoreStatus, EntityStats, Facet};
use crate::sanitize::for_render;
use crate::storage::*;

/// The kinds of entity that have a relationship with the agent (people, agents, teams, projects).
pub fn has_relationship(kind: &str) -> bool {
    matches!(kind, "person" | "agent" | "team" | "project" | "org" | "organization")
}

fn day(ms: Millis) -> String {
    format_day(ms)
}

fn stats_wire(s: &EntityStats) -> wire::EntityStats {
    let mut emotions = BTreeMap::new();
    for (i, n) in s.emotions.iter().enumerate() {
        if *n > 0 {
            emotions.insert(emotion_word(i as i32 + 1).to_string(), *n);
        }
    }
    wire::EntityStats {
        mentions: s.mentions,
        interactions: s.interactions,
        first_at: s.first_at.map(ms_timestamp),
        last_at: s.last_at.map(ms_timestamp),
        valence_mean: s.valence_mean(),
        salience_max: s.salience_max,
        emotions: emotions.into_iter().collect(),
        feedback_positive: s.feedback_pos,
        feedback_negative: s.feedback_neg,
    }
}

fn emotion_line(s: &EntityStats) -> String {
    let parts: Vec<String> = s
        .emotions
        .iter()
        .enumerate()
        .filter(|(_, n)| **n > 0)
        .map(|(i, n)| format!("{} {n}", emotion_word(i as i32 + 1)))
        .collect();
    if parts.is_empty() {
        "no emotions yet".to_string()
    } else {
        parts.join(", ")
    }
}

/// The entity's stats: its `entity_stats` row, else what its memories add up to.
pub fn stats_of(txn: &dyn ReadTxn, node: &Node, mems: &[Memory]) -> Result<EntityStats, StoreError> {
    if let Some(s) = txn.entity_stats(node.rid)? {
        return Ok(s);
    }
    Ok(stats::of_memories(&mems.iter().filter(|m| !m.is_rule()).collect::<Vec<_>>()))
}

/// The relationship section: its lines (whole lines, packed by the caller) and a function that
/// builds the typed result from the lines the budget kept.
pub struct Relationship {
    pub lines: Vec<String>,
    core: Option<wire::CoreMemory>,
    stats: wire::EntityStats,
    last_feedback: Option<AboutItem>,
}

impl Relationship {
    /// The typed section for the first `taken` lines.
    pub fn typed(&self, taken: usize) -> Option<AboutRelationship> {
        if taken == 0 {
            return None;
        }
        let core_shown = self.core.is_some();
        Some(AboutRelationship {
            core: if core_shown { self.core.clone() } else { None },
            stats: Some(if taken > usize::from(core_shown) {
                self.stats.clone()
            } else {
                wire::EntityStats::default()
            }),
            last_feedback: self.last_feedback.clone(),
        })
    }
}

/// The relationship core memory of the entity and its stats, for people, agents, teams and
/// projects; `None` for any other entity or an entity the agent has never met.
pub fn relationship(
    txn: &dyn ReadTxn,
    node: &Node,
    mems: &[Memory],
    item: &dyn Fn(&Memory) -> AboutItem,
) -> Result<Option<Relationship>, StoreError> {
    if !has_relationship(&node.kind) {
        return Ok(None);
    }
    let core = txn.relationship(node.rid)?;
    let s = stats_of(txn, node, mems)?;
    if core.is_none() && s.mentions == 0 {
        return Ok(None);
    }
    let mut lines = Vec::new();
    let mut core_wire = None;
    if let Some(c) = &core {
        let w = core_to_wire(txn, c)?;
        let new = if c.status == CoreStatus::Probation { " (new)" } else { "" };
        lines.push(format!("- {} {}{new}", c.r#ref, for_render(&w.text)));
        core_wire = Some(w);
    }
    let span = match (s.first_at, s.last_at) {
        (Some(a), Some(b)) => format!(", {}..{}", day(a), day(b)),
        _ => String::new(),
    };
    lines.push(format!(
        "- {} mentions, {} interactions{span}, valence {:+.2}, feedback +{} -{}; {}",
        s.mentions,
        s.interactions,
        s.valence_mean(),
        s.feedback_pos,
        s.feedback_neg,
        emotion_line(&s)
    ));
    // The latest captured feedback this entity authored (the mention role `author`).
    let feedback: Vec<&Memory> = mems.iter().filter(|m| m.tags.iter().any(|t| t.starts_with("feedback:"))).collect();
    let rids: Vec<MemRid> = feedback.iter().map(|m| m.rid).collect();
    let authored: Vec<MemRid> = txn
        .mentions_in(&rids)?
        .into_iter()
        .filter(|x| x.node == node.rid && x.role == wire::MentionRole::Author as i32)
        .map(|x| x.memory)
        .collect();
    let last_feedback = feedback
        .into_iter()
        .filter(|m| authored.contains(&m.rid))
        .max_by_key(|m| (m.valid_from, m.rid))
        .map(item);
    Ok(Some(Relationship {
        lines,
        last_feedback,
        core: core_wire,
        stats: stats_wire(&s),
    }))
}

/// The appraisal section (recall §5.1 step 10): emotion counts, mean valence and its monthly
/// trend (at most 12 months) and the three most salient memories involving the entity.
pub struct Appraisal {
    pub lines: Vec<String>,
    typed: AboutAppraisal,
}

impl Appraisal {
    /// The typed section, with as many of the most salient items as the lines kept (the first line
    /// is the summary).
    pub fn typed(&self, taken: usize) -> Option<AboutAppraisal> {
        if taken == 0 {
            return None;
        }
        let mut t = self.typed.clone();
        t.most_salient.truncate(taken - 1);
        Some(t)
    }
}

pub fn appraisal(
    txn: &dyn ReadTxn,
    node: &Node,
    mems: &[Memory],
    item: &dyn Fn(&Memory) -> AboutItem,
) -> Result<Option<Appraisal>, StoreError> {
    let s = stats_of(txn, node, mems)?;
    let own: Vec<&Memory> = mems.iter().filter(|m| !m.is_rule()).collect();
    if s.mentions == 0 || own.is_empty() {
        return Ok(None);
    }
    let mut months: BTreeMap<String, (f32, u32)> = BTreeMap::new();
    for m in &own {
        let e = months.entry(day(m.valid_from)[..7].to_string()).or_default();
        e.0 += m.appraisal.valence;
        e.1 += 1;
    }
    let mut trend: Vec<MonthValence> = months
        .into_iter()
        .map(|(month, (sum, n))| MonthValence {
            month,
            valence_mean: sum / n as f32,
            count: n,
        })
        .collect();
    if trend.len() > 12 {
        trend.drain(..trend.len() - 12);
    }
    let mut salient: Vec<&Memory> = own.clone();
    salient.sort_by(|a, b| b.appraisal.salience.total_cmp(&a.appraisal.salience).then(b.rid.cmp(&a.rid)));
    salient.truncate(3);
    let typed = AboutAppraisal {
        emotions: stats_wire(&s).emotions,
        valence_mean: s.valence_mean(),
        trend: trend.clone(),
        most_salient: salient.iter().map(|m| item(m)).collect(),
    };
    let mut lines = vec![format!(
        "- {}; valence {:+.2}; trend {}",
        emotion_line(&s),
        s.valence_mean(),
        trend
            .iter()
            .map(|t| format!("{} {:+.2} ({})", t.month, t.valence_mean, t.count))
            .collect::<Vec<_>>()
            .join(", ")
    )];
    for m in &salient {
        lines.push(format!(
            "- {} S {:.2} {}",
            m.r#ref,
            m.appraisal.salience,
            for_render(&crate::read::recall::pack::cut_gist(&m.text, &m.r#ref))
        ));
    }
    Ok(Some(Appraisal { lines, typed }))
}

/// `about self`: the self-knowledge core memories, as lines (recall §5.2).
pub fn self_knowledge(txn: &dyn ReadTxn) -> Result<Vec<String>, StoreError> {
    let mut out = Vec::new();
    for c in txn.core_memories(&[CoreStatus::Active, CoreStatus::Probation])? {
        if c.facet == Facet::SelfKnowledge {
            let w = core_to_wire(txn, &c)?;
            out.push(format!("- {} self_knowledge: {}", c.r#ref, for_render(&w.text)));
        }
    }
    Ok(out)
}
