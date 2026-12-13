//! The self-model (model §8.1, recall §9): the active core memories rendered deterministically,
//! facet order then strength then ref, within 1,200 estimated tokens, with a stable etag. A core
//! memory whose claim conflicts with an active rule is suppressed (rules outrank identity, model
//! §8.5); the caller turns that into a warning.

use crate::model::enums::Status;
use crate::model::identity::{CoreMemory, CoreStatus, Facet};
use crate::read::privacy::Privacy;
use crate::read::walk::{self, Key, Proposed};
use crate::sanitize::for_render;
use crate::storage::*;
use crate::text::estimate_tokens;

/// The self-model's budget in estimated tokens.
pub const SELF_MAX_TOKENS: u32 = 1_200;

/// One rendered core memory.
#[derive(Debug, Clone)]
pub struct Entry {
    pub core: CoreMemory,
    pub memory: Memory,
    pub line: String,
}

/// The self-model of a store at an instant.
#[derive(Debug, Clone, Default)]
pub struct SelfModel {
    /// The lines of the model, in render order.
    pub lines: Vec<String>,
    /// `lines` joined, one per line.
    pub text: String,
    /// The first 16 hex digits of blake3 of `text`.
    pub etag: String,
    pub entries: Vec<Entry>,
    /// Core memories left out because their claim conflicts with an active rule: `(core ref, rule ref)`.
    pub suppressed: Vec<(String, String)>,
    /// Core memories left out because the model is over its budget.
    pub cut: usize,
}

/// The pinned etag function of `context`, shared so that the model's etag and the pinned etag agree.
pub fn etag_of(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex()[..16].to_string()
}

/// A core memory's line: `- c-… purpose: text`, `- c-… relationship with Ana: text`, `(new)` in probation.
fn line_of(core: &CoreMemory, memory: &Memory, counterpart: Option<&str>) -> String {
    let facet = match (core.facet, counterpart) {
        (Facet::Relationship, Some(n)) => format!("relationship with {}", for_render(n)),
        (f, _) => f.word().to_string(),
    };
    let new = if core.status == CoreStatus::Probation { " (new)" } else { "" };
    format!("- {} {facet}: {}{new}", core.r#ref, for_render(&memory.text))
}

/// The rule that blocks a core memory's claim, by ref: the memory's own triple walked as a
/// proposed edge against the active rules (recall §7). A core memory without a resolved claim, as
/// the admin's statements are, conflicts with nothing.
pub(crate) fn blocking_rule(
    txn: &dyn ReadTxn,
    memory: &Memory,
    rules: &[walk::RuleNodes],
    now: Millis,
    privacy: &Privacy,
) -> Result<Option<String>, StoreError> {
    let (Some(tr), Some(s), Some(o)) = (&memory.triple, memory.subject_rid, memory.object_rid) else {
        return Ok(None);
    };
    if rules.is_empty() {
        return Ok(None);
    }
    let names: Vec<String> = txn.nodes(&[s])?.into_iter().map(|n| n.name).collect();
    let start = (Key::Node(s), names.first().cloned().unwrap_or_default());
    let proposed = [Proposed {
        subject: Key::Node(s),
        predicate: tr.predicate.clone(),
        object: Key::Node(o),
    }];
    let filter = MemoryFilter::current(now);
    let w = walk::walk_scoped(txn, &filter, &[start], &proposed, 3, privacy)?;
    Ok(walk::conflicts(rules, &w)
        .into_iter()
        .find(|c| c.severity == agent_memory_proto::v1::Severity::Block as i32)
        .map(|c| c.rule))
}

/// Builds the self-model from the store's active and probationary core memories.
pub fn build(txn: &dyn ReadTxn, now: Millis) -> Result<SelfModel, StoreError> {
    build_scoped(txn, now, &Privacy::default())
}

pub fn build_scoped(txn: &dyn ReadTxn, now: Millis, privacy: &Privacy) -> Result<SelfModel, StoreError> {
    let cores = txn.core_memories(&[CoreStatus::Active, CoreStatus::Probation])?;
    let rids: Vec<MemRid> = cores.iter().map(|c| c.memory).collect();
    let memories = txn.memories(&rids)?;
    let mut hidden = privacy.hidden_memories(txn, &rids)?;
    hidden.extend(crate::read::insight::unsupported_insights(txn, &memories, now)?);
    let counterparts: Vec<NodeRid> = cores.iter().filter_map(|c| c.counterpart).collect();
    let nodes = txn.nodes(&counterparts)?;
    let rules = privacy.filter_rules(txn, walk::rules_at(txn, now)?)?;
    let mut model = SelfModel::default();
    let mut tokens = 0u32;
    let mut over = false;
    for core in cores {
        if hidden.contains(&core.memory) || core.counterpart.is_some_and(|node| privacy.hides_node(node)) {
            continue;
        }
        let Some(memory) = memories.iter().find(|m| m.rid == core.memory) else {
            continue;
        };
        if !matches!(memory.status, Status::Active | Status::Probation) {
            continue;
        }
        if let Some(rule) = blocking_rule(txn, memory, &rules, now, privacy)? {
            model.suppressed.push((core.r#ref.clone(), rule));
            continue;
        }
        let who = core
            .counterpart
            .and_then(|n| nodes.iter().find(|x| x.rid == n))
            .map(|n| n.name.as_str());
        let line = line_of(&core, memory, who);
        let cost = estimate_tokens(&line) + 1;
        if over || tokens + cost > SELF_MAX_TOKENS {
            over = true;
            model.cut += 1;
            continue;
        }
        tokens += cost;
        model.lines.push(line.clone());
        model.entries.push(Entry {
            core,
            memory: memory.clone(),
            line,
        });
    }
    model.text = model.lines.iter().map(|l| format!("{l}\n")).collect();
    model.etag = etag_of(&model.text);
    Ok(model)
}
