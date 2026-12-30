//! `forget` (interfaces §8.6): retract (default) or purge memories by ref; the trust rule holds
//! (a writer cannot remove a memory of higher trust; an agent cannot forget an admin rule).
//! `subject` retracts or purges every memory whose subject is the entity (a claim about it).
//! `agent_wide` needs an admin and purges all of the agent's content: memories, episodes and their
//! messages, entities but the self node, notes, watchpoints and jobs (tombstones keep the ids of
//! forgotten memories). A purge also takes out what the conversations say about the memories and what was
//! learned of it (`forget_said`). `person` is P1b. `source` (C4a) retracts or purges the memories anchored
//! to a document, within the writer's trust; the source row stays.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use agent_memory_proto::v1::{forget_input::Target, EventKind, ForgetInput, ForgetOutput};
use prost::Message;

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{check_len, decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::{RetiredReason, Status, Trust};
use crate::model::forget::{next_privacy_epoch, PRIVACY_EPOCH_KEY};
use crate::model::query::{MemoryFilter, MemoryQuery, TimeSel};
use crate::pipeline::shorten;
use crate::read::entities::{ambiguous, resolve as resolve_entity, Resolved};
use crate::runtime::lanes::Priority;
use crate::sanitize::{for_render, FENCE_CLOSE, FENCE_OPEN};
use crate::storage::{Memory, MemoryChange, MentionOrder, NewEvent, ReadTxn, Tombstone, WriteTxn};
use crate::write::quoted::{REWORDED_DELETED, REWORDED_UNCHECKED, SAID_ELSEWHERE};

use super::forget_said::{look, statements, Plan, Quote};
use super::intake::resolve;
use super::said::Statements;

/// The most refs one call forgets.
pub const MAX_REFS: usize = 100;

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: ForgetInput = decode_input(input)?;
    ctx.set_input(&input);
    check_len("reason", &input.reason, 0, 200)?;
    let (trust, now, purge, reason) = (ctx.grant.trust, ctx.now, input.purge, input.reason.clone());
    let all_content = matches!(input.target, Some(Target::AgentWide(true)));
    let dry_run = ctx.meta.dry_run;
    let mut subject: Option<String> = None;
    let mut source: Option<String> = None;
    let refs = match input.target {
        None => {
            return Err(ApiError::invalid(
                "refs",
                "forget needs a target: refs, subject, person, source or agent_wide",
            ))
        }
        Some(Target::Refs(list)) => {
            if list.refs.is_empty() || list.refs.len() > MAX_REFS {
                return Err(ApiError::invalid("refs.refs", "1 to 100 refs"));
            }
            Some(list.refs)
        }
        Some(Target::AgentWide(true)) => {
            if !ctx.is_admin() {
                return Err(ApiError::forbidden("forget --agent-wide needs the admin").field("agent_wide"));
            }
            None
        }
        Some(Target::AgentWide(false)) => return Err(ApiError::invalid("agent_wide", "agent_wide must be true when given")),
        Some(Target::Subject(s)) => {
            check_len("subject", s.trim(), 1, 200)?;
            subject = Some(s);
            None
        }
        Some(Target::Person(p)) => return crate::forget_person::request(ctx, p, &reason),
        Some(Target::Source(s)) => {
            check_len("source", s.trim(), 1, crate::model::source::URI_MAX)?;
            source = Some(s);
            None
        }
    };
    let named = move |txn: &dyn ReadTxn| match (&refs, &subject, &source) {
        (Some(refs), _, _) => resolve_refs(txn, refs, trust),
        (None, Some(name), _) => resolve_subject(txn, name, trust, now),
        (None, None, Some(name)) => resolve_source(txn, name, trust, now),
        (None, None, None) => Err(ApiError::internal("forget is missing a target")),
    };
    let select = move |txn: &dyn ReadTxn| shorten::with_rests(txn, named(txn)?, purge);
    let said = if purge && !all_content && !idempotency::answered(ctx)? {
        said(ctx, &select)?
    } else {
        None
    };
    let kept_in_mind = said.as_ref().map(|s| s.0.clone()).unwrap_or_default();
    let statements = kept_in_mind.clone();
    // What was done, once it is.
    let plan = Arc::new(Mutex::new(said.map(|s| s.1)));
    let doing = plan.clone();
    let written = idempotency::write(ctx, Priority::Foreground, move |txn| {
        let (out, affected) = if all_content {
            purge_all(txn, &reason, now, dry_run)?
        } else {
            let mut memories = select(txn)?;
            if let Some(plan) = doing.lock().ok().as_mut().and_then(|p| p.as_mut()) {
                let rids = memories.iter().map(|m| m.rid).collect();
                plan.catch_up(txn, &statements[0], trust)?;
                memories.extend(plan.apply(txn, &rids, now)?);
                memories = shorten::with_rests(txn, memories, purge)?;
                if dry_run {
                    plan.going = going(txn, &memories)?;
                }
            }
            apply_memories(txn, &memories, purge, &reason, now)?
        };
        Ok(Done {
            data: out.encode_to_vec(),
            affected,
        })
    });
    if written.is_err() {
        ctx.engine.recently_deleted.remove(ctx.agent()?, &kept_in_mind);
    }
    let (applied, revision) = written?;
    if !dry_run {
        let agent = ctx.agent()?;
        ctx.engine.brief_cache.forget(agent);
        ctx.engine.sketch_cache.forget(agent);
        // A replay can acknowledge the commit before the original handler reaches this point.
        ctx.engine.forget_query_vectors(agent);
        if all_content {
            ctx.engine.codes.forget(agent);
        }
    }
    let mut out = applied.output(revision);
    let o = ForgetOutput::decode(out.data.as_slice()).unwrap_or_default();
    let mut text = match dry_run {
        true => format!("dry run: would retract {} and purge {}\n", o.retracted, o.purged),
        false => format!("ok retracted {} purged {}\n", o.retracted, o.purged),
    };
    let (agent, key) = (ctx.agent()?, format!("{} {}", ctx.caller.credential, ctx.meta.idempotency_key));
    let recent = &ctx.engine.recently_deleted;
    let plan = match plan.lock().ok().and_then(|mut p| p.take()) {
        Some(plan) => {
            if !dry_run {
                // A dry run before the delete quoted these, and is captured only when the turn ends.
                recent.quoted(agent, now, plan.quoted());
            }
            let plan = Arc::new(plan.told());
            if !dry_run && !ctx.meta.idempotency_key.is_empty() {
                recent.answered(agent, now, key, plan.clone());
            }
            plan
        }
        None => recent.answer(agent, now, &key).unwrap_or_default(),
    };
    let told = tell(&plan, dry_run, ctx.render_text());
    text.push_str(&told.0);
    out.warnings.extend(told.1);
    out.text = Some(text);
    Ok(out)
}

/// The most sentences that only come close and are shown.
const MOST_SHOWN: usize = 10;

/// What else a purge did or would do, and what it leaves for the caller to decide: as text and as warnings. A caller that gets
/// no text finds the sentences and refs in the warnings, since nothing may go unseen.
fn tell(plan: &Plan, dry_run: bool, as_text: bool) -> (String, Vec<String>) {
    let (mut text, mut warnings) = (String::new(), vec![]);
    let mut warn = |code: &str, detail: String| {
        warnings.push(if as_text { code.to_string() } else { format!("{code}: {detail}") });
    };
    // I-13: whatever was stored is shown inside a fence.
    let fenced = |lines: Vec<String>| format!("{FENCE_OPEN}\n{}{FENCE_CLOSE}\n", lines.concat());
    let list = |bullet: &str, quotes: &[Quote]| fenced(quotes.iter().map(|q| format!("{bullet} {q}\n")).collect());
    if !plan.going.is_empty() {
        let lines = plan.going.iter().map(|m| format!("- {m}\n")).collect();
        text.push_str("these memories would be deleted for good, and the same words in stored messages:\n");
        text.push_str(&fenced(lines));
    }
    let goes = if dry_run { "to be taken" } else { "taken" };
    match plan.taken_out {
        (0, 0) => {}
        (n, 0) => text.push_str(&format!("{goes} out of {n} stored messages\n")),
        (n, m) => text.push_str(&format!("{goes} out of {n} stored messages and {m} memories\n")),
    }
    if !plan.quotes.is_empty() {
        text.push_str(match dry_run {
            true => {
                "these sentences would go too, because they seem to say the same or stand in a memory that does. If one is another fact, save it again after the delete:\n"
            }
            false => "these sentences went too, because they seem to say the same or stood in a memory that did. If one is another fact, save it again:\n",
        });
        text.push_str(&list("-", &plan.quotes));
        match as_text {
            true => warn(REWORDED_DELETED, String::new()),
            false => plan.quotes.iter().for_each(|q| warn(REWORDED_DELETED, q.to_string())),
        }
    }
    let mut stays = vec![];
    if !plan.left.is_empty() {
        let refs = plan.left.join(" ");
        let too = if dry_run { "in the same call" } else { "too" };
        text.push_str(&format!("these memories stay. Delete them {too} if they still say it: {refs}\n"));
        stays.push(refs);
    }
    if !plan.theirs.is_empty() {
        text.push_str(
            "another person said the same, which stays, since it can be about themselves. If it is the same fact, delete the memory of it. To delete a message that has no memory, save its sentence with Remember and purge that new memory:\n",
        );
        // Another bullet, since these stay.
        text.push_str(&list("*", &plan.theirs));
        stays.extend(plan.theirs.iter().map(Quote::to_string));
    }
    if !plan.close.is_empty() {
        let shown = &plan.close[..plan.close.len().min(MOST_SHOWN)];
        let more = match plan.close.len() - shown.len() {
            0 => String::new(),
            n => format!("and {n} more\n"),
        };
        if dry_run {
            text.push_str(
                "these sentences in stored conversations come close and stay. To delete one too, save it with Remember and purge that new memory:\n",
            );
            text.push_str(&list("*", shown));
            text.push_str(&more);
            stays.extend(shown.iter().map(Quote::to_string));
        } else {
            // Only where they are: this answer becomes part of a conversation, too.
            let mut places: Vec<String> = vec![];
            for place in shown.iter().map(Quote::place) {
                if !places.contains(&place) {
                    places.push(place);
                }
            }
            let come = match plan.close.len() {
                1 => "1 sentence in stored conversations comes close and stays".into(),
                n => format!("{n} sentences in stored conversations come close and stay"),
            };
            text.push_str(&format!("{come}: {}\n{more}", places.join("; ")));
            text.push_str("a dry run before the delete shows their words. Now a recall about the fact may find them\n");
            stays.extend(places);
        }
        if let Some(n) = plan.close.len().checked_sub(shown.len()).filter(|n| *n > 0) {
            stays.push(format!("{n} more sentences that come close"));
        }
    }
    if plan.trusted > 0 {
        let n = plan.trusted;
        text.push_str(&format!("{n} messages of a more trusted source stay and still say it\n"));
        stays.push(format!("{n} messages of a more trusted source"));
    }
    if as_text {
        stays.truncate(1);
    }
    for detail in stays {
        warn(SAID_ELSEWHERE, detail);
    }
    if plan.unread > 0 {
        text.push_str("not every stored message could be compared, so one may still say it in other words\n");
        if dry_run {
            text.push_str("the delete compares them again, so it can take a sentence that is not shown here, and quotes it then\n");
        }
        warnings.push(REWORDED_UNCHECKED.into());
    }
    (text, warnings)
}

/// What is deleted and kept in mind, and what goes with it.
type Said = (Vec<Arc<Statements>>, Plan);

/// What goes with the memories that `select` finds, and what to keep in mind of it; `None` when it finds none or refuses,
/// which the write then says. From here on what is captured is searched too, so that nothing slips in while the models read.
fn said(ctx: &Ctx, select: impl Fn(&dyn ReadTxn) -> Result<Vec<Memory>, ApiError>) -> Result<Option<Said>, ApiError> {
    let (memories, statements) = {
        let txn = ctx.store()?.read()?;
        let Ok(memories) = select(&*txn) else { return Ok(None) };
        let statements = statements(&*txn, &memories)?;
        (memories, statements)
    };
    if statements.is_empty() && !ctx.meta.dry_run {
        return Ok(None);
    }
    let (recent, agent) = (&ctx.engine.recently_deleted, ctx.agent()?);
    let mut all = vec![Arc::new(statements)];
    if !ctx.meta.dry_run {
        recent.add(agent, ctx.now, &all[0]);
    }
    let plan = look(ctx, &memories, &all[0]).inspect_err(|_| recent.remove(agent, &all))?;
    // The answer quotes these, so they can be captured with it.
    let reworded = Statements::said_by(plan.reworded());
    if !ctx.meta.dry_run && !reworded.is_empty() {
        all.push(Arc::new(reworded));
        recent.add(agent, ctx.now, &all[1]);
    }
    Ok(Some((all, plan)))
}

/// The memories that a delete takes, in words, for a dry run.
fn going(txn: &dyn ReadTxn, memories: &[Memory]) -> Result<Vec<String>, ApiError> {
    let rids: Vec<_> = memories.iter().map(|m| m.rid).collect();
    let details: HashMap<_, _> = txn.details(&rids)?.into_iter().collect();
    let line = |m: &Memory| {
        let detail = details.get(&m.rid).map(|d| format!(" / {}", for_render(d))).unwrap_or_default();
        format!("{}: {}{detail}", m.r#ref, for_render(&m.text))
    };
    Ok(memories.iter().map(line).collect())
}

/// Why a writer can't forget a memory.
fn refused(m: &Memory, field: String) -> ApiError {
    let why = match m.is_rule() {
        true => "is a rule of your admin, and only the admin can remove it".into(),
        false => format!("comes from a more trusted source ({}) than you, so ask your admin", m.trust.word()),
    };
    ApiError::forbidden(format!("you may not forget {}: it {why}", m.r#ref)).field(field)
}

fn resolve_refs(txn: &dyn ReadTxn, refs: &[String], trust: Trust) -> Result<Vec<Memory>, ApiError> {
    let mut selected = Vec::new();
    let mut seen = HashSet::new();
    for (i, r) in refs.iter().enumerate() {
        let field = format!("refs.refs[{i}]");
        let m = resolve(txn, r, &field)?;
        if !trust.may_supersede(m.trust) {
            return Err(refused(&m, field));
        }
        if seen.contains(&m.rid) {
            continue;
        }
        for fragment in super::interval::fragments(txn, &m)? {
            if !trust.may_supersede(fragment.trust) {
                return Err(refused(&fragment, field));
            }
            if seen.insert(fragment.rid) {
                selected.push(fragment);
            }
        }
        seen.insert(m.rid);
        selected.push(m);
    }
    Ok(selected)
}

fn apply_memories(
    txn: &mut dyn WriteTxn,
    memories: &[Memory],
    purge: bool,
    reason: &str,
    now: i64,
) -> Result<(ForgetOutput, Vec<String>), ApiError> {
    let mut out = ForgetOutput::default();
    let mut affected = Vec::with_capacity(memories.len());
    if !memories.is_empty() {
        let epoch = next_privacy_epoch(txn)?;
        affected.extend(shorten::undo(txn, memories, now)?);
        for memory in memories {
            act(txn, memory, purge, reason, now, &mut out, &mut affected)?;
        }
        txn.set_meta_value(PRIVACY_EPOCH_KEY, &epoch.to_string())?;
    }
    Ok((out, affected))
}

/// Retracts (or purges) one memory the caller may touch, with its event.
fn act(
    txn: &mut dyn WriteTxn,
    m: &Memory,
    purge: bool,
    reason: &str,
    now: i64,
    out: &mut ForgetOutput,
    affected: &mut Vec<String>,
) -> Result<(), ApiError> {
    let subject = format!("m:{}", m.id.hyphenated());
    affected.push(m.id.hyphenated());
    if !purge {
        txn.invalidate_assertion_history(&[m.rid])?;
    }
    if purge {
        out.purged += txn.delete_memories(
            &[m.rid],
            &Tombstone {
                kind: "memory",
                deleted_at: now,
                reason: reason.to_string(),
            },
        )? as u32;
        txn.append_events(&[NewEvent {
            at: now,
            kind: EventKind::Forgotten as i32,
            subject,
            session: None,
            data: vec![],
        }])?;
    } else if m.status != Status::Retired {
        txn.update_memories(&[MemoryChange {
            rid: m.rid,
            status: Some((Status::Retired, Some(RetiredReason::Retracted), Some(now))),
            ..Default::default()
        }])?;
        let data = vec![
            ("from".into(), m.status.word().into()),
            ("to".into(), "retired".into()),
            ("reason".into(), "retracted".into()),
        ];
        txn.append_events(&[NewEvent {
            at: now,
            kind: EventKind::StatusChanged as i32,
            subject,
            session: None,
            data,
        }])?;
        out.retracted += 1;
    }
    Ok(())
}

/// Every memory whose subject is the entity: retracted or purged, within the writer's trust.
fn resolve_subject(txn: &dyn ReadTxn, name: &str, trust: Trust, now: i64) -> Result<Vec<Memory>, ApiError> {
    let node = match resolve_entity(txn, name)? {
        Resolved::One(n, _) => *n,
        Resolved::Ambiguous(ns) => return Err(ambiguous(txn, name, &ns, "subject", now)?),
        Resolved::NotFound => {
            return Err(ApiError::not_found(format!("no entity \"{}\" in this memory", for_render(name))).field("subject"))
        }
    };
    let page = txn.mentions_of(node.rid, MentionOrder::Recent, &any_status(now), u32::MAX)?;
    let mut rids: Vec<_> = page
        .items
        .iter()
        .filter(|m| m.role == agent_memory_proto::v1::MentionRole::Subject as i32)
        .map(|m| m.memory)
        .collect();
    rids.sort();
    rids.dedup();
    Ok(txn
        .memories(&rids)?
        .into_iter()
        .filter(|m| m.subject_rid == Some(node.rid) && trust.may_supersede(m.trust))
        .collect())
}

/// Every memory anchored to the source: retracted or purged, within the writer's trust.
fn resolve_source(txn: &dyn ReadTxn, name: &str, trust: Trust, now: i64) -> Result<Vec<Memory>, ApiError> {
    let src = crate::write::sources::resolve(txn, name, "source")?;
    let page = txn.mentions_of(src.node, MentionOrder::Recent, &any_status(now), u32::MAX)?;
    let mut rids: Vec<_> = page
        .items
        .iter()
        .filter(|m| m.role == agent_memory_proto::v1::MentionRole::Source as i32)
        .map(|m| m.memory)
        .collect();
    rids.sort();
    rids.dedup();
    Ok(txn
        .memories(&rids)?
        .into_iter()
        .filter(|m| m.source.as_ref().map(|s| s.source) == Some(src.rid) && trust.may_supersede(m.trust))
        .collect())
}

/// Every status, at any time: what `forget` by subject or source reaches.
pub(crate) fn any_status(now: i64) -> MemoryFilter {
    let mut filter = MemoryFilter::current(now);
    filter.at = TimeSel::Any;
    filter.statuses = [
        Status::Proposed,
        Status::Staged,
        Status::Active,
        Status::Probation,
        Status::Suspect,
        Status::Retired,
    ]
    .into_iter()
    .collect();
    filter
}

fn purge_all(txn: &mut dyn WriteTxn, reason: &str, now: i64, dry_run: bool) -> Result<(ForgetOutput, Vec<String>), ApiError> {
    let epoch = next_privacy_epoch(txn)?;
    if dry_run {
        let mut query = MemoryQuery::new(any_status(now));
        query.limit = 0;
        let purged = txn.query(&query)?.total as u32;
        return Ok((
            ForgetOutput {
                purged,
                ..Default::default()
            },
            vec![],
        ));
    }
    let purged = txn.purge_all_content(now, reason)?;
    txn.set_meta_value(PRIVACY_EPOCH_KEY, &epoch.to_string())?;
    txn.append_events(&[NewEvent {
        at: now,
        kind: EventKind::Forgotten as i32,
        subject: "agent".into(),
        session: None,
        data: vec![("memories".into(), purged.to_string())],
    }])?;
    let out = ForgetOutput {
        purged: purged as u32,
        ..Default::default()
    };
    Ok((out, vec!["agent_wide".into()]))
}
