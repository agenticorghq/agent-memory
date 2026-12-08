//! `watch add|list|done` (interfaces §8.10): prospective memory. A watchpoint fires in `context`,
//! `recall` and `about` when a touched or spotted entity, a touched file (glob) or a touched tool
//! matches (recall §14); firing does not complete it, `watch done` does.

use agent_memory_proto::v1::{WatchAddInput, WatchAddOutput, WatchDoneInput, WatchDoneOutput, WatchListInput, WatchListOutput};
use prost::Message;

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::{short_ref, RefKind};
use crate::read::entities::{resolve, Resolved};
use crate::runtime::lanes::Priority;
use crate::sanitize::{for_render, sanitize};
use crate::storage::*;

use super::notes::watch_to_wire;

const MAX_TEXT: usize = 500;

fn entity_name(txn: &dyn ReadTxn, w: &Watchpoint) -> Result<Option<String>, ApiError> {
    Ok(match w.on_entity {
        Some(n) => txn.nodes(&[n])?.into_iter().next().map(|n| n.name),
        None => None,
    })
}

pub fn add(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: WatchAddInput = decode_input(input)?;
    ctx.set_input(&input);
    let text = sanitize(&crate::redact::redact(input.text.trim()).text);
    if text.is_empty() || text.len() > MAX_TEXT {
        return Err(ApiError::invalid("text", "a watchpoint text is 1 to 500 bytes"));
    }
    let given = [input.on_entity.is_some(), input.on_file_glob.is_some(), input.on_tool.is_some()];
    if given.iter().filter(|g| **g).count() != 1 {
        return Err(ApiError::invalid(
            "on_entity",
            "give exactly one of on_entity, on_file_glob and on_tool",
        ));
    }
    for (f, v) in [("on_file_glob", &input.on_file_glob), ("on_tool", &input.on_tool)] {
        if v.as_ref().is_some_and(|v| v.is_empty() || v.len() > 256) {
            return Err(ApiError::invalid(f, "1 to 256 bytes"));
        }
    }
    let store = ctx.store()?.clone();
    let on_entity = match &input.on_entity {
        Some(name) => {
            let txn = store.read()?;
            match resolve(txn.as_ref(), name)? {
                Resolved::One(n, _) => Some(n.rid),
                Resolved::Ambiguous(_) => return Err(ApiError::conflict("the entity name is ambiguous; use its ref").field("on_entity")),
                Resolved::NotFound => {
                    return Err(ApiError::not_found(format!("no entity \"{}\" in this memory", for_render(name))).field("on_entity"))
                }
            }
        }
        None => None,
    };
    let now = ctx.now;
    let id = ctx.engine.ids.uuid_v7(now);
    let new = NewWatchpoint {
        id,
        r#ref: short_ref(RefKind::Watchpoint, &id),
        on_entity,
        on_file_glob: input.on_file_glob.clone(),
        on_tool: input.on_tool.clone(),
        text,
        one_shot: input.one_shot.unwrap_or(true),
        trust: ctx.grant.trust,
        created_at: now,
        created_by: ctx.caller.credential.clone(),
    };
    let entity = input.on_entity.clone();
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        let rid = txn.put_watchpoint(&new)?;
        let w = txn
            .watchpoints(false)?
            .into_iter()
            .find(|w| w.rid == rid)
            .ok_or_else(|| ApiError::internal("a new watchpoint is missing"))?;
        let name = entity_name(txn, &w)?.or(entity);
        let out = WatchAddOutput {
            watchpoint: Some(watch_to_wire(&w, name)),
        };
        Ok(Done {
            data: out.encode_to_vec(),
            affected: vec![w.id.hyphenated()],
        })
    })?;
    let mut out = applied.output(revision);
    let w = WatchAddOutput::decode(out.data.as_slice())
        .ok()
        .and_then(|o| o.watchpoint)
        .unwrap_or_default();
    out.text = Some(format!("ok {}\n", w.r#ref));
    Ok(out)
}

pub fn list(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: WatchListInput = decode_input(input)?;
    let store = ctx.store()?.clone();
    let txn = store.read()?;
    let all = txn.watchpoints(!input.include_done)?;
    let mut text = String::new();
    let mut wires = Vec::new();
    for w in &all {
        let name = entity_name(txn.as_ref(), w)?;
        let on = w
            .on_file_glob
            .as_ref()
            .map(|g| format!("files {g}"))
            .or_else(|| w.on_tool.as_ref().map(|t| format!("tool {t}")))
            .or_else(|| name.as_ref().map(|n| format!("entity {n}")))
            .unwrap_or_default();
        text.push_str(&format!(
            "{} {}{} on {}: {}\n",
            w.r#ref,
            if w.one_shot { "once" } else { "always" },
            if w.done_at.is_some() { " done" } else { "" },
            for_render(&on),
            for_render(&w.text)
        ));
        wires.push(watch_to_wire(w, name));
    }
    let mut o = Output::new(&WatchListOutput { watchpoints: wires });
    o.text = Some(text);
    Ok(o)
}

pub fn done(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: WatchDoneInput = decode_input(input)?;
    ctx.set_input(&input);
    let wanted = input.r#ref.trim().to_string();
    let now = ctx.now;
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        let all = txn.watchpoints(false)?;
        let w = all
            .iter()
            .find(|w| w.r#ref == wanted || w.id.hyphenated() == wanted)
            .ok_or_else(|| ApiError::not_found("no such watchpoint").field("ref"))?;
        if w.done_at.is_none() {
            txn.finish_watchpoint(w.rid, now)?;
        }
        let w = txn
            .watchpoints(false)?
            .into_iter()
            .find(|x| x.rid == w.rid)
            .ok_or_else(|| ApiError::internal("a watchpoint disappeared"))?;
        let name = entity_name(txn, &w)?;
        let out = WatchDoneOutput {
            watchpoint: Some(watch_to_wire(&w, name)),
        };
        Ok(Done {
            data: out.encode_to_vec(),
            affected: vec![w.id.hyphenated()],
        })
    })?;
    let mut out = applied.output(revision);
    out.text = Some("ok\n".into());
    Ok(out)
}
