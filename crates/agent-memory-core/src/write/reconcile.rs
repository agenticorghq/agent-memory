//! Self-maintaining write-time memory reconciliation (`ports::MemoryCurator`).
//!
//! Executes structured curator actions (`Add`, `Supersede`, `FlagConflict`, `UpdateRelationship`,
//! `ProposeIdentity`) inside one ACID write transaction while deterministically enforcing hard
//! system invariants:
//! - Subconscious curation NEVER creates `Kind::Rule` records (admin-only).
//! - Subconscious curation NEVER promotes `Trust::External` content or supersedes higher-trust rows.
//! - Emergent identity & relationship updates require verified active lineage refs, respect active
//!   admin rules (`self_model::blocking_rule`), enter `CoreStatus::Probation` (7-day window), and
//!   stay within the weekly drift budget (`max(2, floor(0.2 * active_core_count))`).

use std::sync::Arc;

use crate::error::ApiError;
use crate::identity::self_model;
use crate::model::enums::*;
use crate::model::identity::{CoreMemory, CoreStatus, Facet, IdentityChangeKind, LineageRole};
use crate::model::{short_ref, RefKind};
use crate::pipeline::jobs;
use crate::ports::{CuratorAction, IdSource};
use crate::read::privacy::Privacy;
use crate::read::walk;
use crate::storage::*;
use crate::text::{name_key, text_hash};
use crate::write::intake::search_extra;

const WEEK_MS: i64 = 7 * 86_400_000;

/// Summary of reconciled changes applied in one transaction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    pub added: u32,
    pub superseded: u32,
    pub conflicts_flagged: u32,
    pub relationships_updated: u32,
    pub identity_proposed: u32,
    pub rejected: u32,
    pub refs: Vec<String>,
}

fn resolve_active_ref(txn: &dyn ReadTxn, r: &str) -> Result<Option<Memory>, StoreError> {
    let rids = txn.by_ref(r)?;
    if rids.len() != 1 {
        return Ok(None);
    }
    let Some(m) = txn.memories(&rids)?.into_iter().next() else {
        return Ok(None);
    };
    Ok((m.status == Status::Active).then_some(m))
}

fn build_memory(
    txn: &dyn ReadTxn,
    ids: &Arc<dyn IdSource>,
    now: Millis,
    kind: Kind,
    text: String,
    about: &[String],
    triple: Option<RawTriple>,
    valid_from: Millis,
    supersedes: Option<MemRid>,
    actor: &str,
) -> Result<NewMemory, ApiError> {
    let id = ids.uuid_v7(now);
    let (authority, stored_kind) = kind.authority_and_stored();
    let names: Vec<&str> = about
        .iter()
        .map(String::as_str)
        .chain(triple.iter().flat_map(|t| [t.subject.as_str(), t.object.as_str()]))
        .collect();
    let epoch = crate::write::epochs::current(txn)?;
    let memory = Memory {
        rid: MemRid(0),
        id,
        r#ref: short_ref(RefKind::Memory, &id),
        authority,
        stored_kind,
        origin: Origin::Extracted,
        trust: Trust::Agent,
        status: Status::Active,
        retired_reason: None,
        stage: Stage::Received,
        tier: Tier::Hot,
        sensitivity: Sensitivity::Normal,
        polarity: None,
        rule_scope: None,
        rule_key: None,
        text_hash: text_hash(&text),
        search_extra: search_extra(&names, &[]),
        text,
        triple,
        subject_rid: None,
        object_rid: None,
        confidence: 0.85,
        stack: None,
        epoch,
        session: None,
        trajectory: None,
        supersedes,
        valid_from,
        valid_to: None,
        recorded_at: now,
        retired_at: None,
        appraisal: Appraisal::default(),
        tags: vec![],
        created_by: actor.to_string(),
        has_detail: false,
        source: None,
        stale: false,
        row_version: 0,
    };
    let link_hints = LinkHints {
        about: about.to_vec(),
        entity_kinds: vec![],
    };
    Ok(NewMemory { memory, link_hints })
}

fn weekly_drift_remaining(txn: &dyn ReadTxn, now: Millis) -> Result<usize, StoreError> {
    let active = txn.core_memories(&[CoreStatus::Active, CoreStatus::Probation])?;
    let budget = (active.len() / 5).max(2);
    let recent = active
        .iter()
        .filter(|c| c.status == CoreStatus::Probation && now - c.proposed_at <= WEEK_MS)
        .count();
    Ok(budget.saturating_sub(recent))
}

fn find_or_create_counterpart(txn: &mut dyn WriteTxn, ids: &Arc<dyn IdSource>, name: &str, now: Millis) -> Result<NodeRid, ApiError> {
    let key = name_key(name);
    if let Some(node) = txn.nodes_by_key(&[key.clone()])?.into_iter().next() {
        return Ok(node.rid);
    }
    let id = ids.uuid_v7(now);
    let node = NewNode {
        rid: NodeRid(0),
        id,
        r#ref: short_ref(RefKind::Node, &id),
        name: name.trim().to_string(),
        name_key: key,
        disambig: String::new(),
        kind: "person".into(),
        is_self: false,
        aliases: vec![],
        identities: vec![],
        summary: None,
        trust: Trust::Agent,
        created_at: now,
        updated_at: now,
    };
    Ok(txn.put_nodes(&[node])?[0])
}

/// Validates and applies a batch of [`CuratorAction`]s in one write transaction.
pub fn apply_actions(
    txn: &mut dyn WriteTxn,
    actions: &[CuratorAction],
    ids: &Arc<dyn IdSource>,
    now: Millis,
    actor: &str,
) -> Result<ReconcileReport, ApiError> {
    let mut report = ReconcileReport::default();
    let mut drift_left = weekly_drift_remaining(txn, now)?;
    let privacy = Privacy::load(txn)?;
    let active_rules = privacy.filter_rules(txn, walk::rules_at(txn, now)?)?;

    for action in actions {
        match action {
            CuratorAction::Add {
                kind,
                text,
                about,
                triple,
                valid_from_ms,
                ..
            } => {
                if *kind == Kind::Rule || text.trim().is_empty() {
                    report.rejected += 1;
                    continue;
                }
                let nm = build_memory(
                    txn,
                    ids,
                    now,
                    *kind,
                    text.trim().to_string(),
                    about,
                    triple.clone(),
                    valid_from_ms.unwrap_or(now),
                    None,
                    actor,
                )?;
                let r#ref = nm.memory.r#ref.clone();
                let rid = txn.insert_memories(&[nm])?[0];
                txn.enqueue(&[jobs::intake_job(JobKind::Encode, rid, Trust::Agent, now)])?;
                report.added += 1;
                report.refs.push(r#ref);
            }

            CuratorAction::Supersede {
                target_ref,
                new_text,
                triple,
                ..
            } => {
                let Some(old) = resolve_active_ref(txn, target_ref)? else {
                    report.rejected += 1;
                    continue;
                };
                if old.is_rule() || !Trust::Agent.may_supersede(old.trust) || new_text.trim().is_empty() {
                    report.rejected += 1;
                    continue;
                }
                let nm = build_memory(
                    txn,
                    ids,
                    now,
                    old.kind(),
                    new_text.trim().to_string(),
                    &[],
                    triple.clone(),
                    now,
                    Some(old.rid),
                    actor,
                )?;
                let r#ref = nm.memory.r#ref.clone();
                let new_rid = txn.insert_memories(&[nm])?[0];
                let ch = MemoryChange {
                    rid: old.rid,
                    status: Some((Status::Retired, Some(RetiredReason::Rewritten), Some(now))),
                    valid_to: Some(Some(now)),
                    ..Default::default()
                };
                txn.update_memories(&[ch])?;
                txn.put_links(&[Link {
                    from: new_rid,
                    kind: LinkType::Supersedes,
                    to: old.rid,
                    weight: 1.0,
                    created_at: now,
                }])?;
                txn.enqueue(&[jobs::intake_job(JobKind::Encode, new_rid, Trust::Agent, now)])?;
                report.superseded += 1;
                report.refs.push(r#ref);
            }

            CuratorAction::FlagConflict { ref_a, ref_b, .. } => {
                let (Some(a), Some(b)) = (resolve_active_ref(txn, ref_a)?, resolve_active_ref(txn, ref_b)?) else {
                    report.rejected += 1;
                    continue;
                };
                if a.rid == b.rid {
                    report.rejected += 1;
                    continue;
                }
                txn.put_links(&[
                    Link {
                        from: a.rid,
                        kind: LinkType::Contradicts,
                        to: b.rid,
                        weight: 1.0,
                        created_at: now,
                    },
                    Link {
                        from: b.rid,
                        kind: LinkType::Contradicts,
                        to: a.rid,
                        weight: 1.0,
                        created_at: now,
                    },
                ])?;
                report.conflicts_flagged += 1;
            }

            CuratorAction::UpdateRelationship {
                counterpart,
                summary,
                lineage_refs,
            } => {
                if counterpart.trim().is_empty() || summary.trim().is_empty() || drift_left == 0 {
                    report.rejected += 1;
                    continue;
                }
                let lineage = resolve_lineage(txn, lineage_refs)?;
                if lineage.is_empty() {
                    report.rejected += 1;
                    continue;
                }
                let cp_rid = find_or_create_counterpart(txn, ids, counterpart, now)?;
                let proposed = propose_core(
                    txn,
                    ids,
                    now,
                    actor,
                    Facet::Relationship,
                    Some(cp_rid),
                    summary.trim(),
                    &[counterpart.trim().to_string()],
                    &lineage,
                    &active_rules,
                    &privacy,
                )?;
                if let Some(cref) = proposed {
                    drift_left -= 1;
                    report.relationships_updated += 1;
                    report.refs.push(cref);
                } else {
                    report.rejected += 1;
                }
            }

            CuratorAction::ProposeIdentity { facet, text, lineage_refs } => {
                if *facet == Facet::Relationship || text.trim().is_empty() || drift_left == 0 {
                    report.rejected += 1;
                    continue;
                }
                let lineage = resolve_lineage(txn, lineage_refs)?;
                if lineage.is_empty() {
                    report.rejected += 1;
                    continue;
                }
                let proposed = propose_core(
                    txn,
                    ids,
                    now,
                    actor,
                    *facet,
                    None,
                    text.trim(),
                    &[],
                    &lineage,
                    &active_rules,
                    &privacy,
                )?;
                if let Some(cref) = proposed {
                    drift_left -= 1;
                    report.identity_proposed += 1;
                    report.refs.push(cref);
                } else {
                    report.rejected += 1;
                }
            }
        }
    }

    Ok(report)
}

fn resolve_lineage(txn: &dyn ReadTxn, refs: &[String]) -> Result<Vec<Memory>, StoreError> {
    let mut out = Vec::new();
    for r in refs {
        if let Some(m) = resolve_active_ref(txn, r)? {
            if m.trust != Trust::External {
                out.push(m);
            }
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn propose_core(
    txn: &mut dyn WriteTxn,
    ids: &Arc<dyn IdSource>,
    now: Millis,
    actor: &str,
    facet: Facet,
    counterpart: Option<NodeRid>,
    text: &str,
    about: &[String],
    lineage: &[Memory],
    active_rules: &[walk::RuleNodes],
    privacy: &Privacy,
) -> Result<Option<String>, ApiError> {
    let before = self_model::build_scoped(txn, now, privacy)?;
    let nm = build_memory(txn, ids, now, Kind::Fact, text.to_string(), about, None, now, None, actor)?;
    if self_model::blocking_rule(txn, &nm.memory, active_rules, now, privacy)?.is_some() {
        return Ok(None);
    }
    let mem_rid = txn.insert_memories(&[nm])?[0];
    let links: Vec<Link> = lineage
        .iter()
        .map(|src| Link {
            from: mem_rid,
            kind: LinkType::DerivedFrom,
            to: src.rid,
            weight: 1.0,
            created_at: now,
        })
        .collect();
    txn.put_links(&links)?;

    let core_id = ids.uuid_v7(now);
    let cref = short_ref(RefKind::Core, &core_id);
    let mut row = CoreMemory {
        rid: CoreRid(0),
        id: core_id,
        r#ref: cref.clone(),
        memory: mem_rid,
        facet,
        counterpart,
        status: CoreStatus::Probation,
        strength: 0.6,
        evidence_count: lineage.len() as u32,
        supersedes: None,
        last_change: None,
        proposed_at: now,
        activated_at: None,
        probation_until: Some(now + WEEK_MS),
        ended_at: None,
    };
    row.rid = txn.put_core(&row)?;
    let after = self_model::build_scoped(txn, now, privacy)?;
    let lrows: Vec<LineageRow> = lineage
        .iter()
        .map(|m| LineageRow {
            memory_id: m.id,
            role: LineageRole::Support,
            weight: 1.0 / (lineage.len() as f32),
            raw: 1.0,
            trust: m.trust,
            trigger: false,
        })
        .collect();
    let seq = txn.log_identity(
        &NewIdentityLog {
            seq: 0,
            at: now,
            change: IdentityChangeKind::Form,
            core: Some(row.rid),
            facet,
            actor: actor.to_string(),
            reason: "subconscious curator consolidation".into(),
            text_before: None,
            text_after: Some(mem_rid),
            etag_before: before.etag,
            etag_after: after.etag,
        },
        &lrows,
    )?;
    let mut ch = CoreChange::of(row.rid);
    ch.last_change = Some(seq);
    txn.update_cores(&[ch])?;
    Ok(Some(cref))
}
