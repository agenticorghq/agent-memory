//! `watch add|list|done` (interfaces §8.10): touch triggers and explicitly confirmed commitments.
//! Hosts pull pending commitments and acknowledge delivery without completing the underlying work.

use agent_memory_proto::time::{format_ms, timestamp_ms, MAX_MS, MIN_MS};
use agent_memory_proto::v1 as wire;
use agent_memory_proto::v1::{WatchAddInput, WatchAddOutput, WatchDoneInput, WatchDoneOutput, WatchListInput, WatchListOutput};
use prost::Message;
use prost_types::Timestamp;

use crate::dispatch::idempotency::{self, Applied, Done};
use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::Trust;
use crate::model::{parse_ref, short_ref, RefInput, RefKind};
use crate::read::entities::{resolve, Resolved};
use crate::read::privacy::Privacy;
use crate::read::reminders::{delivery_key, retain_visible, scan_pending, visible};
use crate::render::Text;
use crate::runtime::lanes::Priority;
use crate::sanitize::{for_render, sanitize};
use crate::storage::*;

use super::notes::watch_to_wire;

const MAX_TEXT: usize = 500;
const DEFAULT_PAGE: usize = 100;
const MAX_PAGE: u32 = 1_000;

fn instant(t: &Timestamp, field: &str) -> Result<Millis, ApiError> {
    if !(MIN_MS / 1000..MAX_MS / 1000).contains(&t.seconds) || !(0..1_000_000_000).contains(&t.nanos) || t.nanos % 1_000_000 != 0 {
        return Err(ApiError::invalid(field, "use a UTC instant with millisecond precision"));
    }
    Ok(timestamp_ms(t))
}

fn entity_name(txn: &dyn ReadTxn, w: &Watchpoint) -> Result<Option<String>, ApiError> {
    Ok(match w.on_entity {
        Some(n) => txn.nodes(&[n])?.into_iter().next().map(|n| n.name),
        None => None,
    })
}

fn resolve_owner(txn: &dyn ReadTxn, privacy: &Privacy, input: Option<&str>, scheduled: bool) -> Result<Option<NodeRid>, ApiError> {
    let visible = |n: &Node| !privacy.hides_node(n.rid) && !privacy.hides_text(&n.name);
    let Some(name) = input else {
        return if scheduled {
            txn.self_node()?
                .filter(visible)
                .map(|n| Some(n.rid))
                .ok_or_else(|| ApiError::not_found("no owner available for this watchpoint").field("on_entity"))
        } else {
            Ok(None)
        };
    };
    let missing = || ApiError::not_found(format!("no entity \"{}\" in this memory", for_render(name))).field("on_entity");
    if privacy.hides_text(name) {
        return Err(missing());
    }
    let node = match resolve(txn, name)? {
        Resolved::One(n, _) if visible(&n) => *n,
        Resolved::Ambiguous(nodes) => {
            let mut owners = nodes.into_iter().filter(visible);
            let first = owners.next().ok_or_else(missing)?;
            if owners.next().is_some() {
                return Err(ApiError::conflict("the entity name is ambiguous; use its ref").field("on_entity"));
            }
            first
        }
        Resolved::NotFound => return Err(missing()),
        Resolved::One(_, _) => return Err(missing()),
    };
    if scheduled && !node.is_self && node.kind != "person" {
        return Err(ApiError::invalid("on_entity", "a commitment owner must be self or a person"));
    }
    Ok(Some(node.rid))
}

fn snapshot_current(txn: &dyn ReadTxn, privacy: &Privacy, revision: Option<Revision>) -> Result<bool, StoreError> {
    if let Some(revision) = revision {
        if txn.knowledge_revision()? != revision {
            return Ok(false);
        }
    }
    privacy.is_current(txn)
}

/// Feed idempotency only decisions made inside the lane. A fresh snapshot then checks visibility
/// before publication, including for stored responses whose occurrence may since have changed.
fn read_watch_response(
    txn: &dyn ReadTxn,
    privacy: &Privacy,
    dry_run: bool,
    stored: &wire::Watchpoint,
    now: Millis,
) -> Result<wire::Watchpoint, ApiError> {
    if dry_run {
        if [
            Some(stored.text.as_str()),
            stored.on_entity.as_deref(),
            stored.on_file_glob.as_deref(),
            stored.on_tool.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|part| privacy.hides_text(part))
        {
            return Err(missing_watch());
        }
        Ok(stored.clone())
    } else {
        let id = crate::ports::Uuid::parse(&stored.id).ok_or_else(|| ApiError::internal("invalid watchpoint response"))?;
        let watch = txn.watchpoints(false)?.into_iter().find(|w| w.id == id).ok_or_else(missing_watch)?;
        if !visible(txn, privacy, &watch)? {
            return Err(missing_watch());
        }
        let owner = entity_name(txn, &watch)?;
        // Keep the legacy stored response when the inspected fields still match. A scheduled
        // response must reflect the current occurrence, including a cancellation or deferral.
        if watch.schedule.is_none()
            && stored.due_at.is_none()
            && stored.text == watch.text
            && stored.on_entity == owner
            && stored.on_file_glob == watch.on_file_glob
            && stored.on_tool == watch.on_tool
        {
            Ok(stored.clone())
        } else {
            Ok(watch_to_wire(&watch, owner, now))
        }
    }
}

fn current_watch(ctx: &Ctx, applied: &Applied, stored: wire::Watchpoint) -> Result<wire::Watchpoint, ApiError> {
    let dry_run = matches!(applied, Applied::DryRun(_));
    let uncertain = || ApiError::conflict("the watch operation committed but its current response could not be verified");
    let read = || -> Result<_, ApiError> {
        let store = ctx.store()?;
        for _ in 0..2 {
            let txn = store.read()?;
            let privacy = Privacy::load(txn.as_ref())?;
            let watch = read_watch_response(txn.as_ref(), &privacy, dry_run, &stored, ctx.now)?;
            let revision = (!dry_run && watch.due_at.is_some()).then(|| txn.knowledge_revision()).transpose()?;
            drop(txn);
            let latest = store.read()?;
            if !privacy.is_current(latest.as_ref())? {
                continue;
            }
            if let Some(revision) = revision {
                // Other writes can advance the generation without changing this watchpoint.
                if latest.knowledge_revision()? != revision
                    && read_watch_response(latest.as_ref(), &privacy, dry_run, &stored, ctx.now)? != watch
                {
                    continue;
                }
            }
            return Ok(watch);
        }
        Err(ApiError::busy_because("the watchpoint snapshot changed during verification", 100))
    };
    read().map_err(|error| {
        if !dry_run && error.code == wire::ErrorCode::Busy {
            uncertain()
        } else {
            error
        }
    })
}

pub fn add(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: WatchAddInput = decode_input(input)?;
    ctx.set_input(&input);
    let red = crate::redact::redact(input.text.trim());
    let redactions = red.redactions;
    let text = sanitize(&red.text);
    if text.is_empty() || text.len() > MAX_TEXT {
        return Err(ApiError::invalid("text", "a watchpoint text is 1 to 500 bytes"));
    }
    let schedule = if let Some(t) = &input.due_at {
        if ctx.grant.trust == Trust::External {
            return Err(ApiError::forbidden("external content cannot confirm a commitment"));
        }
        if input.on_file_glob.is_some() || input.on_tool.is_some() {
            return Err(ApiError::invalid("due_at", "a commitment cannot have a file or tool trigger"));
        }
        if input.one_shot == Some(false) {
            return Err(ApiError::invalid("one_shot", "a commitment must be one-shot"));
        }
        Some(WatchSchedule {
            due_at: instant(t, "due_at")?,
            revision: 1,
            acknowledged_at: None,
            cancelled: false,
        })
    } else {
        let given = [input.on_entity.is_some(), input.on_file_glob.is_some(), input.on_tool.is_some()];
        if given.iter().filter(|g| **g).count() != 1 {
            return Err(ApiError::invalid(
                "on_entity",
                "give exactly one of on_entity, on_file_glob and on_tool",
            ));
        }
        None
    };
    for (f, v) in [("on_file_glob", &input.on_file_glob), ("on_tool", &input.on_tool)] {
        if v.as_ref().is_some_and(|v| v.is_empty() || v.len() > 256) {
            return Err(ApiError::invalid(f, "1 to 256 bytes"));
        }
    }
    let now = ctx.now;
    let id = ctx.engine.ids.uuid_v7(now);
    let trust = ctx.grant.trust;
    let created_by = ctx.caller.credential.clone();
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        let privacy = Privacy::load(txn)?;
        let on_entity = resolve_owner(txn, &privacy, input.on_entity.as_deref(), schedule.is_some())?;
        let new = NewWatchpoint {
            id,
            r#ref: short_ref(RefKind::Watchpoint, &id),
            on_entity,
            on_file_glob: input.on_file_glob,
            on_tool: input.on_tool,
            text,
            one_shot: input.one_shot.unwrap_or(true),
            trust,
            created_at: now,
            created_by,
            schedule,
        };
        let rid = txn.put_watchpoint(&new)?;
        let w = txn
            .watchpoints(false)?
            .into_iter()
            .find(|w| w.rid == rid)
            .ok_or_else(|| ApiError::internal("a new watchpoint is missing"))?;
        if !visible(txn, &privacy, &w)? {
            return Err(missing_watch());
        }
        let name = entity_name(txn, &w)?;
        let out = WatchAddOutput {
            watchpoint: Some(watch_to_wire(&w, name, now)),
        };
        Ok(Done {
            data: out.encode_to_vec(),
            affected: vec![w.id.hyphenated()],
        })
    })?;
    let stored = WatchAddOutput::decode(applied.data())
        .ok()
        .and_then(|o| o.watchpoint)
        .ok_or_else(|| ApiError::internal("invalid watchpoint response"))?;
    let w = current_watch(ctx, &applied, stored)?;
    let mut out = applied.output(revision);
    out.text = Some(format!("ok {}\n", w.r#ref));
    out.note_redactions(redactions);
    out.data = WatchAddOutput { watchpoint: Some(w) }.encode_to_vec();
    Ok(out)
}

fn is_watch_ref(reference: &str) -> bool {
    reference.len() == 12 && matches!(parse_ref(reference), Some(RefInput::Short(RefKind::Watchpoint, _)))
}

/// A due cursor records the sort key as it was sent. It needs no lookup, even if the owner
/// or the watchpoint has since been forgotten. The row id disambiguates short-ref collisions
/// within the issuing store. Callers must use the cursor with that same store.
fn due_cursor(value: &str) -> Result<(Millis, &str, WatchRid), ApiError> {
    let invalid = || ApiError::invalid("after_ref", "use next_ref from the preceding due-only page");
    if value.len() > "d1:253402300800000:w-0000000000:18446744073709551615".len() {
        return Err(invalid());
    }
    let (due, position) = value.strip_prefix("d1:").and_then(|s| s.split_once(':')).ok_or_else(invalid)?;
    let (reference, row) = position.split_once(':').ok_or_else(invalid)?;
    let due = due.parse::<Millis>().map_err(|_| invalid())?;
    let row = row.parse::<u64>().map_err(|_| invalid())?;
    if !(MIN_MS..MAX_MS).contains(&due) || !is_watch_ref(reference) || row == 0 {
        return Err(invalid());
    }
    Ok((due, reference, WatchRid(row)))
}

fn list_page(txn: &dyn ReadTxn, privacy: &Privacy, input: &WatchListInput, now: Millis) -> Result<WatchListOutput, ApiError> {
    let due_only = input.due_only.unwrap_or(false);
    let limit = input.limit.map(|n| n as usize).unwrap_or_else(|| {
        if due_only || input.after_ref.is_some() {
            DEFAULT_PAGE
        } else {
            usize::MAX
        }
    });
    let mut watches = if due_only {
        let anchor = input.after_ref.as_deref().map(due_cursor).transpose()?;
        let lower_bound = anchor.map(|(due, _, _)| due - 1);
        let mut due = Vec::new();
        scan_pending(txn, privacy, lower_bound, Some(now), |w| {
            if w.schedule
                .is_some_and(|s| anchor.is_none_or(|a| (s.due_at, w.r#ref.as_str(), w.rid) > a))
            {
                due.push(w);
            }
            due.len() <= limit
        })?;
        due
    } else {
        if input.after_ref.as_deref().is_some_and(|reference| !is_watch_ref(reference)) {
            return Err(ApiError::invalid("after_ref", "use next_ref from the preceding page"));
        }
        let mut all = txn.watchpoints(!input.include_done && input.after_ref.is_none())?;
        retain_visible(txn, privacy, &mut all)?;
        let start = input
            .after_ref
            .as_ref()
            .and_then(|r| all.iter().position(|w| w.r#ref == *r))
            .map_or(0, |i| i + 1);
        all.into_iter()
            .skip(start)
            .filter(|w| input.include_done || w.done_at.is_none())
            .take(limit.saturating_add(1))
            .collect()
    };
    let next_ref = (watches.len() > limit).then(|| {
        let w = &watches[limit - 1];
        match (due_only, w.schedule) {
            (true, Some(s)) => format!("d1:{}:{}:{}", s.due_at, w.r#ref, w.rid.0),
            _ => w.r#ref.clone(),
        }
    });
    watches.truncate(limit);
    let watchpoints = watches
        .iter()
        .map(|w| Ok(watch_to_wire(w, entity_name(txn, w)?, now)))
        .collect::<Result<_, ApiError>>()?;
    Ok(WatchListOutput { watchpoints, next_ref })
}

fn list_text(watches: &[wire::Watchpoint]) -> String {
    let fenced = watches.iter().any(|w| w.due_at.is_some());
    let mut rendered = Text::new();
    let mut legacy = String::new();
    for w in watches {
        let on = w
            .on_file_glob
            .as_ref()
            .map(|g| format!("files {g}"))
            .or_else(|| w.on_tool.as_ref().map(|t| format!("tool {t}")))
            .or_else(|| w.on_entity.as_ref().map(|n| format!("entity {n}")))
            .unwrap_or_default();
        let status = match (&w.due_at, &w.state) {
            (Some(due), Some(state)) => format!(" {state} at {}", format_ms(timestamp_ms(due))),
            _ if w.done_at.is_some() => " done".into(),
            _ => String::new(),
        };
        let line = format!(
            "{} {}{status} on {}: {}",
            w.r#ref,
            if w.one_shot { "once" } else { "always" },
            for_render(&on),
            for_render(&w.text)
        );
        if fenced {
            rendered.line("REMINDERS", line);
        } else {
            legacy.push_str(&line);
            legacy.push('\n');
        }
    }
    if fenced {
        rendered.render()
    } else {
        legacy
    }
}

pub fn list(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: WatchListInput = decode_input(input)?;
    if input.limit.is_some_and(|n| !(1..=MAX_PAGE).contains(&n)) {
        return Err(ApiError::invalid("limit", "limit is 1 to 1,000"));
    }
    let store = ctx.store()?;
    for _ in 0..2 {
        let txn = store.read()?;
        let privacy = Privacy::load(txn.as_ref())?;
        let page = list_page(txn.as_ref(), &privacy, &input, ctx.now)?;
        let text = list_text(&page.watchpoints);
        let scheduled = input.due_only == Some(true) || page.watchpoints.iter().any(|w| w.due_at.is_some());
        let revision = scheduled.then(|| txn.knowledge_revision()).transpose()?;
        drop(txn);
        if snapshot_current(store.read()?.as_ref(), &privacy, revision)? {
            let mut out = Output::new(&page);
            out.text = Some(text);
            return Ok(out);
        }
    }
    Err(ApiError::busy_because("the store changed during watchpoint delivery; retry", 100))
}

#[derive(Clone, Copy)]
enum Action {
    Complete,
    Cancel,
    Acknowledge,
    Defer(Millis),
}

fn done_action(input: &WatchDoneInput) -> Result<Action, ApiError> {
    match (
        input.action.as_deref().unwrap_or("complete"),
        &input.defer_until,
        &input.delivery_key,
    ) {
        ("complete", None, None) => Ok(Action::Complete),
        ("cancel", None, None) => Ok(Action::Cancel),
        ("acknowledge", None, Some(_)) => Ok(Action::Acknowledge),
        ("defer", Some(t), Some(_)) => Ok(Action::Defer(instant(t, "defer_until")?)),
        ("defer", None, _) => Err(ApiError::invalid("defer_until", "a defer requires a future UTC instant")),
        ("defer" | "acknowledge", _, None) => Err(ApiError::invalid("delivery_key", "use the current occurrence's delivery key")),
        ("complete" | "cancel" | "acknowledge", Some(_), _) => Err(ApiError::invalid("defer_until", "only defer accepts defer_until")),
        ("complete" | "cancel", _, Some(_)) => Err(ApiError::invalid(
            "delivery_key",
            "only acknowledge and defer accept a delivery key",
        )),
        _ => Err(ApiError::invalid("action", "action is complete, cancel, acknowledge or defer")),
    }
}

fn change(
    txn: &mut dyn WriteTxn,
    w: &mut Watchpoint,
    action: Action,
    key: Option<&str>,
    trust: Trust,
    now: Millis,
) -> Result<(), ApiError> {
    if w.schedule.is_none() {
        if matches!(action, Action::Acknowledge | Action::Defer(_)) {
            return Err(ApiError::invalid(
                "action",
                "only a scheduled commitment can be acknowledged or deferred",
            ));
        }
        if txn.finish_watchpoint(w.rid, now)? {
            w.done_at = Some(now);
        }
        return Ok(());
    }
    if !trust.may_supersede(w.trust) {
        return Err(ApiError::forbidden("this credential's trust cannot modify the commitment"));
    }
    let expected_key = delivery_key(w);
    let schedule = w.schedule.as_mut().expect("schedule checked above");
    if w.done_at.is_some() || schedule.cancelled {
        if matches!(action, Action::Cancel) && schedule.cancelled || matches!(action, Action::Complete) && !schedule.cancelled {
            return Ok(());
        }
        return Err(ApiError::conflict("the commitment is already terminal").field("action"));
    }
    match action {
        Action::Complete | Action::Cancel => {
            if matches!(action, Action::Cancel) {
                schedule.cancelled = true;
                txn.update_watch_schedule(w.rid, schedule)?;
            }
            txn.finish_watchpoint(w.rid, now)?;
            w.done_at = Some(now);
            return Ok(());
        }
        Action::Acknowledge | Action::Defer(_) if expected_key.as_deref() != key => {
            return Err(ApiError::conflict("the delivery key is no longer current").field("delivery_key"));
        }
        Action::Acknowledge => {
            if schedule.acknowledged_at.is_some() {
                return Ok(());
            }
            if schedule.due_at > now {
                return Err(ApiError::conflict("the commitment is not due").field("action"));
            }
            schedule.acknowledged_at = Some(now);
        }
        Action::Defer(due_at) => {
            if due_at <= now {
                return Err(ApiError::invalid("defer_until", "defer_until must be in the future"));
            }
            schedule.due_at = due_at;
            schedule.revision = schedule
                .revision
                .checked_add(1)
                .ok_or_else(|| ApiError::conflict("the commitment revision limit was reached"))?;
            schedule.acknowledged_at = None;
        }
    }
    txn.update_watch_schedule(w.rid, schedule)?;
    Ok(())
}

fn missing_watch() -> ApiError {
    ApiError::not_found("no such watchpoint").field("ref")
}

pub fn done(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: WatchDoneInput = decode_input(input)?;
    ctx.set_input(&input);
    let action = done_action(&input)?;
    let wanted = input.r#ref.trim().to_string();
    let now = ctx.now;
    let trust = ctx.grant.trust;
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        let privacy = Privacy::load(txn)?;
        let mut w = txn
            .watchpoints(false)?
            .into_iter()
            .find(|w| w.r#ref == wanted || w.id.hyphenated() == wanted)
            .ok_or_else(missing_watch)?;
        if !visible(txn, &privacy, &w)? {
            return Err(missing_watch());
        }
        let name = entity_name(txn, &w)?;
        change(txn, &mut w, action, input.delivery_key.as_deref(), trust, now)?;
        let out = WatchDoneOutput {
            watchpoint: Some(watch_to_wire(&w, name, now)),
        };
        Ok(Done {
            data: out.encode_to_vec(),
            affected: vec![w.id.hyphenated()],
        })
    })?;
    let stored = WatchDoneOutput::decode(applied.data())
        .ok()
        .and_then(|o| o.watchpoint)
        .ok_or_else(|| ApiError::internal("invalid watchpoint response"))?;
    let w = current_watch(ctx, &applied, stored)?;
    let mut out = applied.output(revision);
    out.data = WatchDoneOutput { watchpoint: Some(w) }.encode_to_vec();
    out.text = Some("ok\n".into());
    Ok(out)
}
