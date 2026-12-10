//! Harness hooks (interfaces §8.12, ingestion §4): `capture` with a raw hook payload.
//!
//! The light CLI forwards what a harness hook gave it; versioned adapters here (`claude-code/1`,
//! `codex/1`) parse it, treating its content as data, into the same capture events a host sends.
//! A hook runs with the agent's own credential, so its events are `agent` trust with source kind
//! `hook` (the engine sets both: an agent connection cannot assert more) and never count as
//! `system` evidence. A payload no adapter knows is refused with the reason, never guessed at.
//!
//! A transcript a payload names is read here only when the server runs on the same machine as
//! the same OS user (a Unix socket, or in process): through the path validator, regular `.jsonl`
//! files owned by that user, the last 256 KiB. Otherwise the answer is `need_file {path}` and the
//! light CLI sends the file's bytes in a second call.

pub mod claude_code;
pub mod codex;
pub mod settings;
pub mod transcript;

pub use settings::{plan_claude_code, plan_codex, Planned};

use std::io::{Read, Seek, SeekFrom};
use std::result::Result;

use agent_memory_core::{ApiError, CallerRole};
use agent_memory_proto::v1::{self as wire, ActAs, CaptureInput, CaptureOutput, ErrorCode, RequestMeta};
use prost::Message;

use crate::gateway::{ConnInfo, Gateway, Transport, Who};
use crate::ops::Done;

/// The largest transcript tail the server reads or accepts (ingestion §4).
pub const MAX_TRANSCRIPT: u64 = 256 * 1024;
/// The largest hook payload (a tool's output is part of it, and ignored).
pub const MAX_PAYLOAD: usize = 8 * 1024 * 1024;

/// What an adapter made of a payload.
#[derive(Debug)]
pub enum Step {
    Done(Adapted),
    /// The transcript at this path is needed from the client.
    NeedFile(String),
}

/// Events (possibly none) and the harness session they belong to.
#[derive(Debug)]
pub struct Adapted {
    pub events: Vec<wire::CaptureEvent>,
    pub session: Option<String>,
}

impl Adapted {
    pub fn nothing(session: Option<String>) -> Adapted {
        Adapted { events: vec![], session }
    }
}

/// How a transcript can be had.
pub struct Transcript {
    /// The server shares the machine and the OS user with the caller.
    pub local: bool,
    /// The server's own OS user (the file must be its).
    pub uid: u32,
}

impl Transcript {
    /// The transcript's bytes: sent by the client, read here, or `None` (ask the client).
    pub fn bytes(&self, path: &str, sent: Option<&[u8]>) -> Result<Option<Vec<u8>>, ApiError> {
        if let Some(b) = sent {
            let tail = b.len().saturating_sub(MAX_TRANSCRIPT as usize);
            return Ok(Some(drop_partial_line(&b[tail..], tail > 0)));
        }
        if !self.local {
            return Ok(None);
        }
        read_tail(path, self.uid).map(Some)
    }
}

fn drop_partial_line(b: &[u8], partial: bool) -> Vec<u8> {
    if !partial {
        return b.to_vec();
    }
    match b.iter().position(|c| *c == b'\n') {
        Some(i) => b[i + 1..].to_vec(),
        None => Vec::new(),
    }
}

/// The path validator: an absolute path to a regular `.jsonl` file the server's user owns, after
/// symbolic links are resolved. Returns the canonical path.
pub fn validate_path(path: &str, uid: u32) -> Result<std::path::PathBuf, ApiError> {
    let bad = |why: &str| ApiError::invalid("hook.payload", format!("transcript_path {why}"));
    let p = std::path::Path::new(path);
    if !p.is_absolute() || p.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err(bad("is not an absolute path without `..`"));
    }
    let real = std::fs::canonicalize(p).map_err(|_| bad("does not exist"))?;
    if real.extension().is_none_or(|e| e != "jsonl") {
        return Err(bad("is not a .jsonl file"));
    }
    let meta = std::fs::metadata(&real).map_err(|_| bad("cannot be read"))?;
    if !meta.is_file() {
        return Err(bad("is not a regular file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != uid {
            return Err(bad("is not owned by the server's user"));
        }
    }
    #[cfg(not(unix))]
    let _ = uid;
    Ok(real)
}

fn read_tail(path: &str, uid: u32) -> Result<Vec<u8>, ApiError> {
    let real = validate_path(path, uid)?;
    let mut f = std::fs::File::open(&real).map_err(|_| ApiError::invalid("hook.payload", "transcript_path cannot be opened"))?;
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let from = len.saturating_sub(MAX_TRANSCRIPT);
    f.seek(SeekFrom::Start(from))
        .map_err(|_| ApiError::invalid("hook.payload", "transcript_path cannot be read"))?;
    let mut buf = Vec::new();
    f.take(MAX_TRANSCRIPT)
        .read_to_end(&mut buf)
        .map_err(|_| ApiError::invalid("hook.payload", "transcript_path cannot be read"))?;
    Ok(drop_partial_line(&buf, from > 0))
}

/// The adapter of `harness` at `format`, or why there is none.
fn adapter(harness: &str, format: &str) -> Result<&'static str, ApiError> {
    let known = match harness {
        "claude-code" => claude_code::FORMAT,
        "codex" => codex::FORMAT,
        other => {
            return Err(ApiError::invalid("hook.harness", format!("no adapter for harness {other:?}"))
                .hint("the harnesses are claude-code and codex"))
        }
    };
    if !format.is_empty() && format != known {
        return Err(
            ApiError::invalid("hook.format", format!("no adapter {format:?}: this server speaks {known}"))
                .hint("update agent-memory, or the harness's hook, so that both name the same adapter version"),
        );
    }
    Ok(known)
}

fn from_wire(e: wire::Error) -> ApiError {
    let code = ErrorCode::try_from(e.code).unwrap_or(ErrorCode::Internal);
    let mut err = ApiError::new(code, e.message);
    if !e.hint.is_empty() {
        err = err.hint(e.hint);
    }
    err.field = e.field;
    err
}

/// `capture` as the server's layer sees it: a call without a hook goes on to the engine
/// (`Ok(None)`); a hook is parsed, then captured as the same caller.
pub fn capture(gw: &Gateway, conn: &ConnInfo, who: &Who, meta: &RequestMeta, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp = CaptureInput::decode(input).map_err(|_| ApiError::invalid("input", "the input does not decode"))?;
    let Some(hook) = inp.hook else { return Ok(None) };
    if !inp.events.is_empty() {
        return Err(ApiError::invalid(
            "events",
            "a capture carries events or one hook payload, not both",
        ));
    }
    // A hook runs with the agent's own credential and weighs as an agent's observation: an admin
    // connection relays events, it does not forward harness payloads.
    let as_agent = who.caller.role == CallerRole::Agent || meta.act_as == Some(ActAs::Agent as i32);
    if !as_agent {
        return Err(ApiError::forbidden("hook payloads arrive with the agent's own credential").field("hook"));
    }
    if hook.payload.len() > MAX_PAYLOAD {
        return Err(ApiError::invalid("hook.payload", "the hook payload is over 8 MiB"));
    }
    if hook.file.as_ref().is_some_and(|f| f.len() as u64 > 4 * MAX_TRANSCRIPT) {
        return Err(ApiError::invalid(
            "hook.file",
            "the transcript is over 1 MiB: send its last 256 KiB",
        ));
    }
    adapter(&hook.harness, &hook.format)?;
    let transcript = Transcript {
        local: matches!(conn.transport, Transport::Unix { .. } | Transport::InProcess),
        uid: conn.server_uid,
    };
    let step = match hook.harness.as_str() {
        "claude-code" => claude_code::parse(&hook.payload, hook.file.as_deref(), &transcript)?,
        _ => codex::parse(&hook.payload)?,
    };
    let adapted = match step {
        Step::NeedFile(path) => {
            let out = CaptureOutput {
                accepted: vec![],
                need_file: Some(path.clone()),
            };
            return Ok(Some(Done {
                data: out.encode_to_vec(),
                text: format!("need_file {path}\n"),
                meta: None,
            }));
        }
        Step::Done(a) => a,
    };
    if adapted.events.is_empty() {
        let out = CaptureOutput::default();
        return Ok(Some(Done {
            data: out.encode_to_vec(),
            text: "ok nothing to capture\n".into(),
            meta: None,
        }));
    }
    let mut meta = meta.clone();
    if meta.session.is_none() {
        meta.session = adapted.session.map(|id| wire::Session { id, ..Default::default() });
    }
    // Round 37: what the person typed in the turn, for the dogfood log's re-asks.
    let session = meta.session.as_ref().map(|s| s.id.clone());
    let prompts = crate::dogfood::typed(&adapted.events);
    let request = agent_memory_core::dispatch::reply::RawRequest {
        meta: Some(meta),
        input: Some(
            CaptureInput {
                events: adapted.events,
                hook: None,
            }
            .encode_to_vec(),
        ),
    }
    .encode_to_vec();
    let reply = gw.engine.handle(&who.caller, "Capture", &request);
    let raw = reply.raw();
    if let Some(e) = raw.error {
        return Err(from_wire(e));
    }
    if let Some(agent) = &reply.agent {
        gw.kick(agent);
        if let Some(log) = gw.dogfood() {
            log.prompts(agent, session.as_deref(), &prompts, gw.engine.now());
        }
    }
    Ok(Some(Done {
        data: raw.data.unwrap_or_default(),
        text: reply.rendered.clone().unwrap_or_default(),
        // The engine's `meta.pending`, the idempotent-replay markers and its warnings stay.
        meta: reply.raw().meta,
    }))
}

#[cfg(test)]
mod tests;
