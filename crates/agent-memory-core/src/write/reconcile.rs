//! Self-maintaining write-time memory reconciliation (`ports::MemoryCurator`).
//!
//! Executes structured curator actions (`Add`, `Supersede`, `FlagConflict`, `UpdateRelationship`,
//! `ProposeIdentity`, `UpsertProcedure`) inside one ACID write transaction while deterministically
//! enforcing hard system invariants:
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
use crate::write::intake::{search_extra, GIST_MAX};

const WEEK_MS: i64 = 7 * 86_400_000;

/// Summary of reconciled changes applied in one transaction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    pub added: u32,
    pub superseded: u32,
    pub conflicts_flagged: u32,
    pub relationships_updated: u32,
    pub identity_proposed: u32,
    pub procedures_upserted: u32,
    pub rejected: u32,
    pub refs: Vec<String>,
    /// Memories this wrote, so the caller can cite what they were learned from.
    pub created: Vec<MemRid>,
}

/// Who the actions are applied for, and the session they were learned in.
#[derive(Debug, Clone, Copy)]
pub struct Author<'a> {
    pub name: &'a str,
    pub session: Option<&'a str>,
}

impl<'a> From<&'a str> for Author<'a> {
    fn from(name: &'a str) -> Self {
        Self { name, session: None }
    }
}

fn is_new_alias(r: &str) -> bool {
    let t = r.trim();
    t.eq_ignore_ascii_case("NEW") || t.eq_ignore_ascii_case("OBSERVATION")
}

fn high_term_overlap(a: &str, b: &str) -> bool {
    use std::collections::HashSet;
    let ta: HashSet<String> = crate::text::fts::terms(a).into_iter().collect();
    let tb: HashSet<String> = crate::text::fts::terms(b).into_iter().collect();
    if ta.is_empty() || tb.is_empty() {
        return false;
    }
    let shared = ta.intersection(&tb).count();
    let min_len = ta.len().min(tb.len());
    shared * 5 >= min_len * 3
}

fn resolve_active_or_source(txn: &dyn ReadTxn, r: &str, source: Option<&Memory>) -> Result<Option<Memory>, StoreError> {
    if is_new_alias(r) {
        return Ok(source.filter(|m| m.status == Status::Active).cloned());
    }
    if let Some(src) = source {
        if src.r#ref == r.trim() && src.status == Status::Active {
            return Ok(Some(src.clone()));
        }
    }
    resolve_active_ref(txn, r)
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

#[allow(clippy::too_many_arguments)]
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
    by: Author<'_>,
) -> Result<NewMemory, ApiError> {
    let id = ids.uuid_v7(now);
    let (authority, stored_kind) = kind.authority_and_stored();
    let names: Vec<&str> = about
        .iter()
        .map(String::as_str)
        .chain(triple.iter().flat_map(|t| [t.subject.as_str(), t.object.as_str()]))
        .collect();
    let epoch = crate::write::epochs::current(txn)?;
    // The store takes no longer ones, and the text here can be a whole conversation.
    let text: String = text.chars().take(GIST_MAX).collect();
    let memory = Memory {
        rid: MemRid(0),
        id,
        r#ref: short_ref(RefKind::Memory, &id),
        authority,
        stored_kind,
        origin: Origin::Remember,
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
        session: by.session.map(Into::into),
        trajectory: None,
        supersedes,
        valid_from,
        valid_to: None,
        recorded_at: now,
        retired_at: None,
        appraisal: Appraisal::default(),
        tags: vec![],
        created_by: by.name.to_string(),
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
    if let Some(node) = txn.nodes_by_key(std::slice::from_ref(&key))?.into_iter().next() {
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
    by: Author<'_>,
) -> Result<ReconcileReport, ApiError> {
    apply_actions_for_source(txn, actions, ids, now, by, None)
}

/// Applies [`CuratorAction`]s for a raw unstored `observation`. If any action references `"NEW"`
/// (e.g., `FlagConflict`, `UpdateRelationship`, `ProposeIdentity`), persists a real auditable
/// `Kind::Observation` anchor memory inside the same ACID transaction so every link and core
/// lineage row points to a verified stored record.
pub fn apply_observation_actions(
    txn: &mut dyn WriteTxn,
    observation: &str,
    actions: &[CuratorAction],
    ids: &Arc<dyn IdSource>,
    now: Millis,
    by: Author<'_>,
) -> Result<ReconcileReport, ApiError> {
    let needs_anchor = !observation.trim().is_empty()
        && actions.iter().any(|a| match a {
            CuratorAction::FlagConflict { ref_a, ref_b, .. } => is_new_alias(ref_a) || is_new_alias(ref_b),
            CuratorAction::UpdateRelationship { lineage_refs, .. } | CuratorAction::ProposeIdentity { lineage_refs, .. } => {
                lineage_refs.iter().any(|r| is_new_alias(r))
            }
            _ => false,
        });
    let anchor = if needs_anchor {
        let mut nm = build_memory(
            txn,
            ids,
            now,
            Kind::Observation,
            observation.trim().to_string(),
            &[],
            None,
            now,
            None,
            by,
        )?;
        let rid = txn.insert_memories(std::slice::from_ref(&nm))?[0];
        nm.memory.rid = rid;
        txn.enqueue(&[jobs::intake_job(JobKind::Encode, rid, Trust::Agent, now)])?;
        Some(nm.memory)
    } else {
        None
    };
    let mut report = apply_actions_for_source(txn, actions, ids, now, by, anchor.as_ref())?;
    report.created.extend(anchor.map(|m| m.rid));
    Ok(report)
}

/// Validates and applies [`CuratorAction`]s, optionally anchored to an already-stored active
/// `source_memory` (background consolidation mode):
/// - `Supersede` directly retires `target_ref` and links `source_memory --Supersedes--> old`
///   without inserting a duplicate third record.
/// - `"NEW"` in `FlagConflict` or `lineage_refs` resolves to `source_memory`.
/// - `Add` duplicating `source_memory.text` is skipped cleanly.
pub fn apply_actions_for_source(
    txn: &mut dyn WriteTxn,
    actions: &[CuratorAction],
    ids: &Arc<dyn IdSource>,
    now: Millis,
    by: Author<'_>,
    source_memory: Option<&Memory>,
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
                if let Some(src) = source_memory {
                    // During post-write consolidation `src` is already stored; avoid inserting a
                    // near-duplicate restatement of `src`.
                    if src.text.trim().eq_ignore_ascii_case(text.trim()) || high_term_overlap(&src.text, text) {
                        continue;
                    }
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
                    by,
                )?;
                let r#ref = nm.memory.r#ref.clone();
                let rid = txn.insert_memories(&[nm])?[0];
                txn.enqueue(&[jobs::intake_job(JobKind::Encode, rid, Trust::Agent, now)])?;
                report.created.push(rid);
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
                if let Some(src) = source_memory {
                    if src.rid == old.rid || !src.trust.may_supersede(old.trust) {
                        report.rejected += 1;
                        continue;
                    }
                    // True bi-temporal supersession (matching `intake::supersede_change`): close
                    // `old.valid_to` at `src.valid_from` WITHOUT setting `Status::Retired`, so
                    // historical `as_of` queries remain 100% intact while `current(now)` returns
                    // only the updated memory.
                    if old.valid_from > src.valid_from {
                        report.rejected += 1;
                        continue;
                    }
                    let close_at = old.valid_to.map_or(src.valid_from, |t| t.min(src.valid_from));
                    txn.update_memories(&[
                        MemoryChange {
                            rid: old.rid,
                            valid_to: Some(Some(close_at)),
                            ..Default::default()
                        },
                        MemoryChange {
                            rid: src.rid,
                            supersedes: Some(Some(old.rid)),
                            ..Default::default()
                        },
                    ])?;
                    txn.put_links(&[Link {
                        from: src.rid,
                        kind: LinkType::Supersedes,
                        to: old.rid,
                        weight: 1.0,
                        created_at: now,
                    }])?;
                    report.superseded += 1;
                    report.refs.push(src.r#ref.clone());
                } else {
                    if old.valid_from > now {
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
                        by,
                    )?;
                    let r#ref = nm.memory.r#ref.clone();
                    let new_rid = txn.insert_memories(&[nm])?[0];
                    let close_at = old.valid_to.map_or(now, |t| t.min(now));
                    let ch = MemoryChange {
                        rid: old.rid,
                        valid_to: Some(Some(close_at)),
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
                    report.created.push(new_rid);
                    report.superseded += 1;
                    report.refs.push(r#ref);
                }
            }

            CuratorAction::FlagConflict { ref_a, ref_b, .. } => {
                let (Some(a), Some(b)) = (
                    resolve_active_or_source(txn, ref_a, source_memory)?,
                    resolve_active_or_source(txn, ref_b, source_memory)?,
                ) else {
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

            CuratorAction::UpsertProcedure {
                title,
                trigger,
                steps,
                about,
                supersedes_ref,
            } => {
                let clean_steps: Vec<&str> = steps.iter().map(String::as_str).map(str::trim).filter(|s| !s.is_empty()).collect();
                if title.trim().is_empty() || clean_steps.is_empty() {
                    report.rejected += 1;
                    continue;
                }
                let old_proc = match supersedes_ref.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(r) => {
                        let Some(old) = resolve_active_ref(txn, r)? else {
                            report.rejected += 1;
                            continue;
                        };
                        if old.is_rule() || !Trust::Agent.may_supersede(old.trust) {
                            report.rejected += 1;
                            continue;
                        }
                        Some(old)
                    }
                    None => None,
                };
                let formatted_steps: Vec<String> = clean_steps.iter().enumerate().map(|(i, s)| format!("{}. {}", i + 1, s)).collect();
                let proc_text = if trigger.trim().is_empty() {
                    format!("Procedure: {}. Steps: {}", title.trim(), formatted_steps.join(" "))
                } else {
                    format!(
                        "Procedure: {}. When: {}. Steps: {}",
                        title.trim(),
                        trigger.trim(),
                        formatted_steps.join(" ")
                    )
                };
                let nm = build_memory(
                    txn,
                    ids,
                    now,
                    Kind::Lesson,
                    proc_text,
                    about,
                    None,
                    now,
                    old_proc.as_ref().map(|m| m.rid),
                    by,
                )?;
                let r#ref = nm.memory.r#ref.clone();
                let new_rid = txn.insert_memories(&[nm])?[0];
                if let Some(old) = old_proc {
                    let close_at = old.valid_to.map_or(now, |t| t.min(now));
                    txn.update_memories(&[MemoryChange {
                        rid: old.rid,
                        valid_to: Some(Some(close_at)),
                        ..Default::default()
                    }])?;
                    txn.put_links(&[Link {
                        from: new_rid,
                        kind: LinkType::Supersedes,
                        to: old.rid,
                        weight: 1.0,
                        created_at: now,
                    }])?;
                }
                txn.enqueue(&[jobs::intake_job(JobKind::Encode, new_rid, Trust::Agent, now)])?;
                report.created.push(new_rid);
                report.procedures_upserted += 1;
                report.refs.push(r#ref);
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
                let lineage = resolve_lineage(txn, lineage_refs, source_memory)?;
                if lineage.is_empty() {
                    report.rejected += 1;
                    continue;
                }
                let cp_rid = find_or_create_counterpart(txn, ids, counterpart, now)?;
                let proposed = propose_core(
                    txn,
                    ids,
                    now,
                    by.name,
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
                let lineage = resolve_lineage(txn, lineage_refs, source_memory)?;
                if lineage.is_empty() {
                    report.rejected += 1;
                    continue;
                }
                let proposed = propose_core(
                    txn,
                    ids,
                    now,
                    by.name,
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

fn resolve_lineage(txn: &dyn ReadTxn, refs: &[String], source: Option<&Memory>) -> Result<Vec<Memory>, StoreError> {
    let mut out = Vec::new();
    for r in refs {
        if let Some(m) = resolve_active_or_source(txn, r, source)? {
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
    let nm = build_memory(txn, ids, now, Kind::Fact, text.to_string(), about, None, now, None, actor.into())?;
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

/// RPC handler for `Reconcile`: consciously reconciles an observation, runbook, or relationship
/// update against active memories using the configured [`MemoryCurator`] outside any write txn,
/// then commits all validated actions atomically with full idempotency support.
pub fn handle(ctx: &mut crate::dispatch::Ctx, raw: &[u8]) -> Result<crate::dispatch::Output, ApiError> {
    use agent_memory_proto::v1::{ReconcileInput, ReconcileOutput};
    use prost::Message;

    let inp: ReconcileInput = crate::dispatch::decode_input(raw)?;
    ctx.set_input(&inp);
    let text = inp.text.trim();
    if text.is_empty() || text.len() > 32 * 1024 {
        return Err(ApiError::invalid("text", "text must be 1 to 32768 bytes"));
    }
    let Some(curator) = ctx.engine.curator().filter(|c| c.ready()) else {
        return Err(ApiError::unsupported(
            "no memory curator is configured on this server (set [curator] mode = \"local\" or \"command\")",
        ));
    };
    let max_existing = inp.max_neighbors.unwrap_or(24).clamp(1, 64) as usize;
    let agent = ctx.agent()?.clone();
    let store = ctx.store()?.clone();
    let now = ctx.now;
    // A caller that stopped waiting asks again with the same key.
    let actions = if crate::dispatch::idempotency::answered(ctx)? {
        vec![]
    } else {
        let existing = crate::read::curator_context::gather(ctx.engine, &agent, store.as_ref(), now, text, max_existing)?;
        curator
            .reconcile(text, &existing)
            .map_err(|e| ApiError::internal(format!("curator: {e}")))?
    };

    if ctx.meta.dry_run {
        let mut preview = ReconcileOutput::default();
        for a in &actions {
            match a {
                CuratorAction::Add { .. } => preview.added += 1,
                CuratorAction::Supersede { .. } => preview.superseded += 1,
                CuratorAction::FlagConflict { .. } => preview.conflicts_flagged += 1,
                CuratorAction::UpdateRelationship { .. } => preview.relationships_updated += 1,
                CuratorAction::ProposeIdentity { .. } => preview.identity_proposed += 1,
                CuratorAction::UpsertProcedure { .. } => preview.procedures_upserted += 1,
            }
        }
        preview.text = format_reconcile_text(&preview, true);
        let mut out = crate::dispatch::Output::new(&preview);
        out.text = Some(preview.text);
        return Ok(out);
    }

    let ids = ctx.engine.ids().clone();
    let obs_owned = text.to_string();
    let actor = format!("curator:{}", ctx.caller.credential);
    let session = ctx.session_write()?;
    let recorded = Arc::new(std::sync::Mutex::new((0u64, 0u64)));
    let recorded_inner = recorded.clone();
    let (applied, revision) = crate::dispatch::idempotency::write(ctx, crate::runtime::lanes::Priority::Foreground, move |txn| {
        if let Some(s) = &session {
            crate::write::threads::upsert(txn, s)?;
        }
        let by = Author {
            name: &actor,
            session: session.as_ref().map(|s| s.id.as_str()),
        };
        let rep = apply_observation_actions(txn, &obs_owned, &actions, &ids, now, by)?;
        if let Ok(mut g) = recorded_inner.lock() {
            *g = (u64::from(rep.conflicts_flagged), u64::from(rep.superseded));
        }
        let mut out = ReconcileOutput {
            added: rep.added,
            superseded: rep.superseded,
            conflicts_flagged: rep.conflicts_flagged,
            relationships_updated: rep.relationships_updated,
            identity_proposed: rep.identity_proposed,
            procedures_upserted: rep.procedures_upserted,
            rejected: rep.rejected,
            refs: rep.refs.clone(),
            text: String::new(),
        };
        out.text = format_reconcile_text(&out, false);
        Ok(crate::dispatch::idempotency::Done {
            data: out.encode_to_vec(),
            affected: rep.refs,
        })
    })?;
    if let Ok(g) = recorded.lock() {
        if g.0 > 0 || g.1 > 0 {
            ctx.engine.telemetry().record_curation(&agent, g.0, g.1);
        }
    }
    let mut out = applied.output(revision);
    if let Ok(decoded) = ReconcileOutput::decode(out.data.as_slice()) {
        out.text = Some(decoded.text);
    }
    Ok(out)
}

fn format_reconcile_text(o: &agent_memory_proto::v1::ReconcileOutput, dry_run: bool) -> String {
    let prefix = if dry_run { "dry-run" } else { "ok" };
    let refs = if o.refs.is_empty() {
        String::new()
    } else {
        format!(" refs=[{}]", o.refs.join(", "))
    };
    format!(
        "{prefix} added={} superseded={} conflicts={} procedures={} relationships={} identity={} rejected={}{refs}\n",
        o.added, o.superseded, o.conflicts_flagged, o.procedures_upserted, o.relationships_updated, o.identity_proposed, o.rejected,
    )
}
