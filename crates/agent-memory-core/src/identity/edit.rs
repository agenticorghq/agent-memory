//! `identity edit` and `identity revert` (interfaces §8.15, model §8.5): the admin creates,
//! re-words or removes a facet entry. The admin's statement is stored as an `admin`-trust memory
//! about `self` (and the counterpart of a relationship), and appears in the change's lineage with
//! role `edit` and the `trigger` flag. Every change is a row of `identity_log` with the actor, the
//! reason and the self-model's etag before and after; a revert restores the exact earlier etag.
//!
//! A change is undone by its inverse, derived from its log row alone: a created entry is marked
//! reverted; a re-worded one is marked reverted and the one it superseded is active again; a
//! removed one is active again. Reverting change `n` undoes every still-effective change from the
//! newest down to `n` (each a `revert` row of its own), so the self-model is exactly the one that
//! `n` found, whatever the admin edited since. A `revert` row cancels the nearest older change that
//! no revert cancelled yet.

use agent_memory_proto::v1::{
    EventKind, IdentityChange, IdentityEditInput, IdentityEditOutput, IdentityRevertInput, IdentityRevertOutput, MentionRole,
};
use prost::Message;

use super::self_model::build;
use super::wire::core_to_wire;
use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{check_len, decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::*;
use crate::model::identity::*;
use crate::model::memory::Origin;
use crate::model::{parse_ref, short_ref, RefInput, RefKind};
use crate::pipeline::jobs;
use crate::ports::Uuid;
use crate::read::entities::{ambiguous, resolve, Resolved};
use crate::redact::redact;
use crate::runtime::lanes::Priority;
use crate::sanitize::sanitize;
use crate::storage::*;
use crate::text::text_hash;

/// The longest statement of a core memory, in bytes.
pub const TEXT_MAX: usize = 500;

/// A `core_*` event: the core ref, facet, change id, self-model etag and trigger memory refs.
fn event(
    txn: &mut dyn WriteTxn,
    kind: EventKind,
    core: &CoreMemory,
    seq: u64,
    etag: &str,
    triggers: &[String],
    now: Millis,
) -> Result<(), StoreError> {
    txn.append_events(&[NewEvent {
        at: now,
        kind: kind as i32,
        subject: format!("c:{}", core.id.hyphenated()),
        session: None,
        data: vec![
            ("core".into(), core.r#ref.clone()),
            ("facet".into(), core.facet.word().into()),
            ("change".into(), seq.to_string()),
            ("etag".into(), etag.to_string()),
            ("triggers".into(), triggers.join(",")),
        ],
    }])?;
    Ok(())
}

/// What an admin statement needs from its call.
#[derive(Clone)]
struct Who {
    credential: String,
    session: Option<String>,
    now: Millis,
}

/// The admin's statement as a memory about `self` (and the counterpart).
fn statement(who: &Who, id: Uuid, text: &str, facet: Facet) -> Memory {
    let kind = match facet {
        Facet::Lesson => Kind::Lesson,
        Facet::Style => Kind::Preference,
        _ => Kind::Fact,
    };
    let (authority, stored_kind) = kind.authority_and_stored();
    let text = sanitize(&redact(text).text);
    Memory {
        rid: MemRid(0),
        id,
        r#ref: short_ref(RefKind::Memory, &id),
        authority,
        stored_kind,
        origin: Origin::Admin,
        trust: Trust::Admin,
        status: Status::Active,
        retired_reason: None,
        stage: Stage::Received,
        tier: Tier::Hot,
        sensitivity: Sensitivity::Normal,
        polarity: None,
        rule_scope: None,
        rule_key: None,
        text_hash: text_hash(&text),
        search_extra: String::new(),
        text,
        triple: None,
        subject_rid: None,
        object_rid: None,
        confidence: 1.0,
        stack: None,
        epoch: 1,
        session: who.session.clone(),
        trajectory: None,
        supersedes: None,
        valid_from: who.now,
        valid_to: None,
        recorded_at: who.now,
        retired_at: None,
        appraisal: Appraisal::default(),
        tags: vec![],
        created_by: who.credential.clone(),
        has_detail: false,
        source: None,
        stale: false,
        row_version: 0,
    }
}

/// Inserts the admin's statement with its mention edges and its encode job.
fn put_statement(txn: &mut dyn WriteTxn, m: Memory, about: &[(NodeRid, MentionRole)], now: Millis) -> Result<MemRid, ApiError> {
    let rid = txn.insert_memories(&[NewMemory {
        memory: m,
        link_hints: LinkHints::default(),
    }])?[0];
    let mentions: Vec<Mention> = about
        .iter()
        .map(|(node, role)| Mention {
            node: *node,
            memory: rid,
            role: *role as i32,
            at: now,
        })
        .collect();
    txn.put_mentions(&mentions)?;
    txn.enqueue(&[jobs::new_job(JobKind::Encode, rid, now)])?;
    Ok(rid)
}

fn change_wire(seq: u64, before: &str, after: &str) -> IdentityChange {
    IdentityChange {
        change: seq,
        etag_before: before.to_string(),
        etag_after: after.to_string(),
    }
}

/// A core memory by `c-` ref or id.
fn find_core(txn: &dyn ReadTxn, r: &str, field: &str) -> Result<CoreMemory, ApiError> {
    let mut found = match parse_ref(r) {
        Some(RefInput::Short(RefKind::Core, s)) => txn.core_by_ref(&s)?,
        _ => vec![],
    };
    match found.len() {
        0 => Err(ApiError::not_found("no core memory with this ref").field(field)),
        1 => Ok(found.remove(0)),
        n => Err(ApiError::new(
            agent_memory_proto::v1::ErrorCode::Ambiguous,
            format!("{n} core memories match this ref"),
        )
        .field(field)),
    }
}

fn live(s: CoreStatus) -> bool {
    matches!(s, CoreStatus::Active | CoreStatus::Probation | CoreStatus::Candidate)
}

/// The pure part of an edit call.
struct Edit {
    ref_in: Option<String>,
    facet: Option<Facet>,
    counterpart: Option<String>,
    text: Option<String>,
    remove: bool,
    reason: String,
}

pub fn edit(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: IdentityEditInput = decode_input(input)?;
    ctx.set_input(&input);
    check_len("reason", &input.reason, 0, 200)?;
    if let Some(t) = &input.text {
        check_len("text", t.trim(), 1, TEXT_MAX)?;
    }
    let facet = Facet::from_wire(input.facet);
    match (&input.r#ref, input.remove, &input.text) {
        (None, true, _) => return Err(ApiError::invalid("remove", "a removal names the core memory by its ref")),
        (None, false, None) => return Err(ApiError::invalid("text", "give the statement of the new core memory")),
        (Some(_), true, Some(_)) => return Err(ApiError::invalid("text", "a removal has no text, the reason is the statement")),
        (Some(_), false, None) => return Err(ApiError::invalid("text", "give the new wording")),
        _ => {}
    }
    if input.remove {
        check_len("reason", input.reason.trim(), 1, 200)?;
    }
    if input.r#ref.is_none() {
        if facet.is_none() {
            return Err(ApiError::invalid("facet", "a new core memory needs its facet"));
        }
        if (facet == Some(Facet::Relationship)) != input.counterpart.is_some() {
            return Err(ApiError::invalid(
                "counterpart",
                "the relationship facet needs its counterpart, and no other facet takes one",
            ));
        }
    } else if input.counterpart.is_some() {
        return Err(ApiError::invalid("counterpart", "a core memory keeps its counterpart"));
    }
    let who = Who {
        credential: ctx.caller.credential.clone(),
        session: ctx.session_id(),
        now: ctx.now,
    };
    let (memory_id, core_id) = (ctx.engine.ids.uuid_v7(who.now), ctx.engine.ids.uuid_v7(who.now));
    let raw_stmt = if input.remove {
        input.reason.trim()
    } else {
        input.text.as_deref().unwrap_or_default()
    };
    let red = redact(raw_stmt);
    let redactions = red.redactions;
    let e = Edit {
        ref_in: input.r#ref.clone(),
        facet,
        counterpart: input.counterpart.clone(),
        text: if input.remove { None } else { Some(red.text.clone()) },
        remove: input.remove,
        reason: if input.remove { red.text } else { input.reason.clone() },
    };
    let (applied, revision) = idempotency::write(ctx, Priority::Ack, move |txn| apply_edit(txn, &who, e, memory_id, core_id))?;
    let mut out = applied.output(revision);
    let o = IdentityEditOutput::decode(out.data.as_slice()).unwrap_or_default();
    out.text = Some(format!(
        "ok change {} {}\n",
        o.change.as_ref().map_or(0, |c| c.change),
        o.core.map(|c| c.r#ref).unwrap_or_default()
    ));
    out.note_redactions(redactions);
    Ok(out)
}

fn apply_edit(txn: &mut dyn WriteTxn, who: &Who, e: Edit, memory_id: Uuid, core_id: Uuid) -> Result<Done, ApiError> {
    let now = who.now;
    let before = build(txn, now)?;
    let old = match &e.ref_in {
        Some(r) => {
            let c = find_core(txn, r, "ref")?;
            if !live(c.status) {
                return Err(ApiError::conflict("this core memory is no longer in the self-model").field("ref"));
            }
            if e.facet.is_some_and(|f| f != c.facet) {
                return Err(ApiError::invalid("facet", "a core memory keeps its facet"));
            }
            Some(c)
        }
        None => None,
    };
    let facet = old
        .as_ref()
        .map(|c| c.facet)
        .or(e.facet)
        .ok_or_else(|| ApiError::invalid("facet", "a new core memory needs its facet"))?;
    let counterpart = match (&old, &e.counterpart) {
        (Some(c), _) => c.counterpart,
        (None, Some(name)) => match resolve(txn, name)? {
            Resolved::One(n, _) => Some(n.rid),
            Resolved::Ambiguous(ns) => return Err(ambiguous(txn, name, &ns, "counterpart", now)?),
            Resolved::NotFound => return Err(ApiError::not_found("no entity matches this counterpart").field("counterpart")),
        },
        (None, None) => None,
    };
    let me = txn.self_node()?.ok_or_else(|| ApiError::internal("the store has no self node"))?;
    let mut about = vec![(me.rid, MentionRole::Subject)];
    about.extend(counterpart.map(|c| (c, MentionRole::Object)));
    let text = if e.remove {
        e.reason.trim().to_string()
    } else {
        e.text.clone().unwrap_or_default()
    };
    let stmt = statement(who, memory_id, &text, facet);
    let lineage = vec![LineageRow {
        memory_id,
        role: LineageRole::Edit,
        weight: 1.0,
        raw: 1.0,
        trust: Trust::Admin,
        trigger: true,
    }];
    let trigger_ref = stmt.r#ref.clone();
    let stmt_rid = put_statement(txn, stmt, &about, now)?;
    let (core, text_before, text_after) = if e.remove {
        let c = old.ok_or_else(|| ApiError::invalid("remove", "a removal names the core memory by its ref"))?;
        let mut ch = CoreChange::of(c.rid);
        ch.status = Some(CoreStatus::Demoted);
        ch.ended_at = Some(Some(now));
        txn.update_cores(&[ch])?;
        let before_text = Some(c.memory);
        (c, before_text, None)
    } else {
        let mut row = CoreMemory {
            rid: CoreRid(0),
            id: core_id,
            r#ref: short_ref(RefKind::Core, &core_id),
            memory: stmt_rid,
            facet,
            counterpart,
            status: CoreStatus::Active,
            strength: 1.0,
            evidence_count: 1,
            supersedes: old.as_ref().map(|c| c.rid),
            last_change: None,
            proposed_at: now,
            activated_at: Some(now),
            probation_until: None,
            ended_at: None,
        };
        let before_text = old.as_ref().map(|c| c.memory);
        if let Some(o) = &old {
            let mut ch = CoreChange::of(o.rid);
            ch.status = Some(CoreStatus::Superseded);
            ch.ended_at = Some(Some(now));
            txn.update_cores(&[ch])?;
        }
        row.rid = txn.put_core(&row)?;
        (row, before_text, Some(stmt_rid))
    };
    let after = build(txn, now)?;
    let seq = txn.log_identity(
        &NewIdentityLog {
            seq: 0,
            at: now,
            change: IdentityChangeKind::Edit,
            core: Some(core.rid),
            facet,
            actor: who.credential.clone(),
            reason: e.reason.clone(),
            text_before,
            text_after,
            etag_before: before.etag.clone(),
            etag_after: after.etag.clone(),
        },
        &lineage,
    )?;
    let mut ch = CoreChange::of(core.rid);
    ch.last_change = Some(seq);
    txn.update_cores(&[ch])?;
    let mut shown = txn.cores(&[core.rid])?.remove(0);
    shown.last_change = Some(seq);
    event(txn, EventKind::CoreEdited, &shown, seq, &after.etag, &[trigger_ref], now)?;
    let memory = txn.memories(&[stmt_rid])?.remove(0);
    let out = IdentityEditOutput {
        core: Some(core_to_wire(txn, &shown)?),
        change: Some(change_wire(seq, &before.etag, &after.etag)),
        admin_memory: memory.r#ref.clone(),
    };
    Ok(Done {
        data: out.encode_to_vec(),
        affected: vec![memory.id.hyphenated(), shown.id.hyphenated()],
    })
}

pub fn revert(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: IdentityRevertInput = decode_input(input)?;
    ctx.set_input(&input);
    check_len("reason", &input.reason, 0, 200)?;
    if input.change == 0 {
        return Err(ApiError::invalid(
            "change",
            "give the change to revert (identity changes lists them)",
        ));
    }
    let who = Who {
        credential: ctx.caller.credential.clone(),
        session: ctx.session_id(),
        now: ctx.now,
    };
    let (n, reason) = (input.change, input.reason.clone());
    let (applied, revision) = idempotency::write(ctx, Priority::Ack, move |txn| apply_revert(txn, &who, n, &reason))?;
    let mut out = applied.output(revision);
    let o = IdentityRevertOutput::decode(out.data.as_slice()).unwrap_or_default();
    out.text = Some(format!("ok change {}\n", o.change.map_or(0, |c| c.change)));
    Ok(out)
}

/// The changes no later `revert` cancels, newest first, among those from `n` on.
fn effective_from(txn: &dyn ReadTxn, n: u64) -> Result<(Option<IdentityLogRow>, Vec<IdentityLogRow>), ApiError> {
    let rows = txn.identity_log(&IdentityQuery {
        from: Some(n),
        ..Default::default()
    })?;
    let target = rows.iter().find(|r| r.seq == n).cloned();
    let mut pending = 0u32;
    let mut effective = Vec::new();
    for r in rows {
        if r.change == IdentityChangeKind::Revert {
            pending += 1;
        } else if pending > 0 {
            pending -= 1;
        } else {
            effective.push(r);
        }
    }
    Ok((target, effective))
}

fn apply_revert(txn: &mut dyn WriteTxn, who: &Who, n: u64, reason: &str) -> Result<Done, ApiError> {
    let now = who.now;
    let (target, effective) = effective_from(txn, n)?;
    let target = target.ok_or_else(|| ApiError::not_found("no identity change with this number").field("change"))?;
    if target.change == IdentityChangeKind::Revert {
        return Err(ApiError::invalid("change", "a revert is not reverted: edit the entry again instead").field("change"));
    }
    if !effective.iter().any(|r| r.seq == n) {
        return Err(ApiError::conflict("this change was reverted already").field("change"));
    }
    let start = build(txn, now)?;
    let mut etag = start.etag.clone();
    let mut last = 0;
    for row in &effective {
        let Some(core_rid) = row.core else {
            return Err(ApiError::conflict("this change no longer has its core memory").field("change"));
        };
        let core = txn
            .cores(&[core_rid])?
            .into_iter()
            .next()
            .ok_or_else(|| ApiError::conflict("this change no longer has its core memory").field("change"))?;
        match row.change {
            IdentityChangeKind::Edit => {}
            _ => {
                return Err(ApiError::unsupported("only an admin edit can be reverted in this build").field("change"));
            }
        }
        let mut changes = Vec::new();
        match (row.text_before.is_some(), row.text_after.is_some()) {
            // A created entry: gone again.
            (false, true) => {
                let mut c = CoreChange::of(core.rid);
                c.status = Some(CoreStatus::Reverted);
                c.ended_at = Some(Some(now));
                changes.push(c);
            }
            // A re-worded entry: the new wording is reverted, the old one is back.
            (true, true) => {
                let mut c = CoreChange::of(core.rid);
                c.status = Some(CoreStatus::Reverted);
                c.ended_at = Some(Some(now));
                changes.push(c);
                if let Some(prev) = core.supersedes {
                    let mut p = CoreChange::of(prev);
                    p.status = Some(CoreStatus::Active);
                    p.ended_at = Some(None);
                    changes.push(p);
                }
            }
            // A removed entry: back in the self-model.
            (true, false) => {
                let mut c = CoreChange::of(core.rid);
                c.status = Some(CoreStatus::Active);
                c.ended_at = Some(None);
                changes.push(c);
            }
            (false, false) => return Err(ApiError::internal("an edit without a text")),
        }
        txn.update_cores(&changes)?;
        let after = build(txn, now)?;
        let mut lineage = txn.identity_lineage(row.seq)?;
        for l in &mut lineage {
            l.trigger = l.role == LineageRole::Edit;
        }
        last = txn.log_identity(
            &NewIdentityLog {
                seq: 0,
                at: now,
                change: IdentityChangeKind::Revert,
                core: Some(core.rid),
                facet: row.facet,
                actor: who.credential.clone(),
                reason: if reason.is_empty() {
                    format!("reverts change {}", row.seq)
                } else {
                    format!("reverts change {}: {reason}", row.seq)
                },
                text_before: row.text_after,
                text_after: row.text_before,
                etag_before: etag.clone(),
                etag_after: after.etag.clone(),
            },
            &lineage,
        )?;
        let mut ch = CoreChange::of(core.rid);
        ch.last_change = Some(last);
        txn.update_cores(&[ch])?;
        let shown = txn.cores(&[core.rid])?.remove(0);
        event(txn, EventKind::CoreReverted, &shown, last, &after.etag, &[], now)?;
        etag = after.etag;
    }
    if etag != target.etag_before {
        // Another kind of change came in between that an edit's inverse cannot undo.
        return Err(ApiError::conflict(
            "the self-model cannot be restored exactly: the reverted change was followed by changes of another kind",
        )
        .field("change"));
    }
    let out = IdentityRevertOutput {
        change: Some(change_wire(last, &start.etag, &etag)),
    };
    Ok(Done {
        data: out.encode_to_vec(),
        affected: effective.iter().map(|r| r.seq.to_string()).collect(),
    })
}
