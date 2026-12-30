//! `note get|set|append|clear|commit` (interfaces §8.10): working memory with per-session deltas.
//!
//! `set`, `append` and `clear` stage a delta for the calling session only; `commit` applies only
//! that session's deltas (appends always merge; a `set` or `clear` whose `if_etag` no longer
//! matches is reported as a conflict for its section, the other sections commit). Agent-scope
//! committed text goes into `context`'s pinned NOTES. A call without `meta.session` is the
//! session `cred:<credential>`.

use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1 as wire;
use agent_memory_proto::v1::{
    NoteAppendInput, NoteAppendOutput, NoteClearInput, NoteClearOutput, NoteCommitInput, NoteCommitOutput, NoteGetInput, NoteGetOutput,
    NoteSetInput, NoteSetOutput,
};
use prost::Message;

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::read::reminders::{delivery_key, state};
use crate::runtime::lanes::Priority;
use crate::storage::*;

/// Section keys are 1 to 64 bytes without control characters.
const MAX_SECTION: usize = 64;
/// One staged text is at most this many bytes (a delta is not a document).
const MAX_DELTA: usize = 64 * 1024;

fn scope_of(w: Option<i32>) -> Result<Option<NoteScope>, ApiError> {
    match w.map(wire::NoteScope::try_from) {
        None | Some(Ok(wire::NoteScope::Unspecified)) => Ok(None),
        Some(Ok(wire::NoteScope::Session)) => Ok(Some(NoteScope::Session)),
        Some(Ok(wire::NoteScope::Agent)) => Ok(Some(NoteScope::Agent)),
        Some(Err(_)) => Err(ApiError::invalid("scope", "scope is session or agent")),
    }
}

fn scope_wire(s: NoteScope) -> i32 {
    match s {
        NoteScope::Session => wire::NoteScope::Session as i32,
        NoteScope::Agent => wire::NoteScope::Agent as i32,
    }
}

fn scope_word(s: NoteScope) -> &'static str {
    match s {
        NoteScope::Session => "session",
        NoteScope::Agent => "agent",
    }
}

fn section_key(section: &str) -> Result<(), ApiError> {
    if section.is_empty() || section.len() > MAX_SECTION || section.chars().any(|c| c.is_control()) {
        return Err(ApiError::invalid(
            "section",
            "a section is 1 to 64 bytes without control characters",
        ));
    }
    Ok(())
}

pub(crate) fn note_to_wire(n: &Note) -> wire::Note {
    wire::Note {
        scope: scope_wire(n.scope),
        section: n.section.clone(),
        committed: n.committed.clone(),
        staged: n.staged.clone(),
        etag: n.etag.clone(),
    }
}

/// The session the call acts as.
fn session_write(ctx: &Ctx) -> Result<SessionWrite, ApiError> {
    Ok(match ctx.session_write()? {
        Some(s) => s,
        None => SessionWrite {
            id: format!("cred:{}", ctx.caller.credential),
            parent: None,
            label: None,
            model: None,
            thread: Default::default(),
            now: ctx.now,
        },
    })
}

/// The session's rid without writing, when the store has seen it.
fn session_rid_of(ctx: &Ctx, txn: &dyn ReadTxn) -> Result<Option<SessionRid>, ApiError> {
    Ok(txn.session_rid(&session_write(ctx)?.id)?)
}

pub fn get(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: NoteGetInput = decode_input(input)?;
    let scope = scope_of(input.scope)?;
    if let Some(s) = &input.section {
        section_key(s)?;
    }
    let store = ctx.store()?.clone();
    let txn = store.read()?;
    let session = session_rid_of(ctx, txn.as_ref())?;
    let mut notes = Vec::new();
    for sc in [NoteScope::Session, NoteScope::Agent] {
        if scope.is_some_and(|w| w != sc) {
            continue;
        }
        // A session the store has not seen has no session notes and nothing staged.
        let sess = match (sc, session) {
            (NoteScope::Session, None) => continue,
            (_, s) => s.unwrap_or(SessionRid(0)),
        };
        notes.extend(txn.notes(sc, sess)?);
    }
    notes.retain(|n| input.section.as_deref().is_none_or(|s| n.section == s));
    let mut text = String::new();
    for n in &notes {
        text.push_str(&format!(
            "{} {} ({}){}\n",
            scope_word(n.scope),
            crate::sanitize::for_render(&n.section),
            n.etag,
            n.staged.as_ref().map(|_| " staged").unwrap_or("")
        ));
    }
    let out = NoteGetOutput {
        notes: notes.iter().map(note_to_wire).collect(),
    };
    let mut o = Output::new(&out);
    o.text = Some(text);
    Ok(o)
}

/// Stages one delta and returns the section as the session now sees it.
fn stage(
    ctx: &mut Ctx,
    scope: Option<i32>,
    section: String,
    op: NoteOp,
    text: String,
    if_etag: Option<String>,
) -> Result<(wire::Note, Output, u32), ApiError> {
    let scope = scope_of(scope)?.unwrap_or(NoteScope::Session);
    section_key(&section)?;
    if text.len() > MAX_DELTA {
        return Err(ApiError::too_large("a note text is at most 64 KiB").field("text"));
    }
    if op != NoteOp::Clear && text.trim().is_empty() {
        return Err(ApiError::invalid("text", "a note text cannot be empty; use clear"));
    }
    let red = crate::redact::redact(&text);
    let redactions = red.redactions;
    let text = crate::sanitize::sanitize(&red.text);
    let max = ctx.engine.cfg.notes_max_tokens;
    let sess = session_write(ctx)?;
    let now = ctx.now;
    let sec = section.clone();
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        let session = crate::write::threads::upsert(txn, &sess)?;
        txn.put_note_delta(&NoteDelta {
            scope,
            section: sec.clone(),
            session,
            op,
            text,
            if_etag,
            created_at: now,
        })?;
        let note = txn
            .notes(scope, session)?
            .into_iter()
            .find(|n| n.section == sec)
            .ok_or_else(|| ApiError::internal("a staged section is missing"))?;
        let projected = note.staged.as_deref().unwrap_or(&note.committed);
        if crate::text::estimate_tokens(projected) > max {
            return Err(ApiError::too_large(format!("a note section is at most {max} tokens")).field("text"));
        }
        let out = wire::NoteSetOutput {
            note: Some(note_to_wire(&note)),
        };
        Ok(Done {
            data: out.encode_to_vec(),
            affected: vec![format!("note:{}:{}", scope_word(scope), sec)],
        })
    })?;
    let out = applied.output(revision);
    let note = NoteSetOutput::decode(out.data.as_slice())
        .ok()
        .and_then(|o| o.note)
        .unwrap_or_default();
    Ok((note, out, redactions))
}

fn echo(note: &wire::Note, out: &mut Output, data: Vec<u8>, redactions: u32) {
    out.data = data;
    out.text = Some(format!(
        "ok {} {} ({})\n",
        crate::sanitize::for_render(&note.section),
        if note.staged.is_some() { "staged" } else { "unchanged" },
        note.etag
    ));
    out.note_redactions(redactions);
}

pub fn set(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: NoteSetInput = decode_input(input)?;
    ctx.set_input(&input);
    let (note, mut out, redactions) = stage(ctx, input.scope, input.section, NoteOp::Set, input.text, input.if_etag)?;
    echo(
        &note,
        &mut out,
        NoteSetOutput { note: Some(note.clone()) }.encode_to_vec(),
        redactions,
    );
    Ok(out)
}

pub fn append(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: NoteAppendInput = decode_input(input)?;
    ctx.set_input(&input);
    let (note, mut out, redactions) = stage(ctx, input.scope, input.section, NoteOp::Append, input.text, None)?;
    echo(
        &note,
        &mut out,
        NoteAppendOutput { note: Some(note.clone()) }.encode_to_vec(),
        redactions,
    );
    Ok(out)
}

pub fn clear(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: NoteClearInput = decode_input(input)?;
    ctx.set_input(&input);
    let (note, mut out, redactions) = stage(ctx, input.scope, input.section, NoteOp::Clear, String::new(), input.if_etag)?;
    echo(
        &note,
        &mut out,
        NoteClearOutput { note: Some(note.clone()) }.encode_to_vec(),
        redactions,
    );
    Ok(out)
}

pub fn commit(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: NoteCommitInput = decode_input(input)?;
    ctx.set_input(&input);
    let scope = scope_of(input.scope)?;
    let max = ctx.engine.cfg.notes_max_tokens;
    let sess = session_write(ctx)?;
    let now = ctx.now;
    let by = ctx.caller.credential.clone();
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        let session = crate::write::threads::upsert(txn, &sess)?;
        let mut changed = 0u32;
        let mut conflicts = Vec::new();
        let mut affected = Vec::new();
        for sc in [NoteScope::Agent, NoteScope::Session] {
            if scope.is_some_and(|w| w != sc) {
                continue;
            }
            let report = txn.commit_notes(sc, session, now, &by, max)?;
            let events: Vec<NewEvent> = report
                .changed
                .iter()
                .map(|s| NewEvent {
                    at: now,
                    kind: wire::EventKind::NoteCommitted as i32,
                    subject: format!("note:{}:{}", scope_word(sc), s),
                    session: Some(sess.id.clone()),
                    data: vec![("scope".into(), scope_word(sc).into()), ("section".into(), s.clone())],
                })
                .collect();
            if !events.is_empty() {
                txn.append_events(&events)?;
            }
            changed += report.changed.len() as u32;
            affected.extend(report.changed.iter().map(|s| format!("note:{}:{}", scope_word(sc), s)));
            conflicts.extend(report.conflicts.into_iter().map(|s| format!("{}:{}", scope_word(sc), s)));
        }
        let out = NoteCommitOutput {
            sections: changed,
            conflicts,
        };
        Ok(Done {
            data: out.encode_to_vec(),
            affected,
        })
    })?;
    let mut out = applied.output(revision);
    let o = NoteCommitOutput::decode(out.data.as_slice()).unwrap_or_default();
    out.text = Some(if o.conflicts.is_empty() {
        format!("ok {} sections\n", o.sections)
    } else {
        format!("ok {} sections; conflict: {}\n", o.sections, o.conflicts.join(", "))
    });
    Ok(out)
}

pub(crate) fn watch_to_wire(w: &Watchpoint, entity: Option<String>, now: Millis) -> wire::Watchpoint {
    let schedule = w.schedule.as_ref();
    wire::Watchpoint {
        id: w.id.hyphenated(),
        r#ref: w.r#ref.clone(),
        text: w.text.clone(),
        on_entity: entity,
        on_file_glob: w.on_file_glob.clone(),
        on_tool: w.on_tool.clone(),
        one_shot: w.one_shot,
        done_at: w.done_at.map(ms_timestamp),
        due_at: schedule.map(|s| ms_timestamp(s.due_at)),
        state: state(w, now).map(str::to_string),
        revision: schedule.map(|s| s.revision),
        delivery_key: delivery_key(w),
        acknowledged_at: schedule.and_then(|s| s.acknowledged_at.map(ms_timestamp)),
    }
}
