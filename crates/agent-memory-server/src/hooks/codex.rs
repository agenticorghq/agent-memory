//! The `codex/1` adapter: Codex's `notify` program receives one JSON argument per event. The only
//! event captured is `agent-turn-complete`: the turn's input messages and the assistant's last
//! message become an episode (interfaces §8.12). Other notification types are refused, not
//! guessed at.

use agent_memory_core::ApiError;
use agent_memory_proto::v1::capture_event::Event;
use agent_memory_proto::v1::{CaptureEvent, CapturedMessage, EpisodeEvent};
use serde_json::Value;

use super::{Adapted, Step};

pub const FORMAT: &str = "codex/1";

const MESSAGE_CUT: usize = 8 * 1024;

fn cut(s: &str) -> String {
    if s.len() <= MESSAGE_CUT {
        return s.to_string();
    }
    let mut end = MESSAGE_CUT;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

fn message(role: &str, text: &str) -> CapturedMessage {
    CapturedMessage {
        role: role.into(),
        source: None,
        author: None,
        name: None,
        text: cut(text),
        injected: None,
    }
}

pub fn parse(payload: &str) -> Result<Step, ApiError> {
    let v: Value = serde_json::from_str(payload).map_err(|_| {
        ApiError::invalid("hook.payload", "the codex notify payload is not JSON")
            .hint("the notify program is: agent-memory capture --hook codex")
    })?;
    let kind = v
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::invalid("hook.payload", "no type: not a codex notify payload (codex/1)"))?;
    if kind != "agent-turn-complete" {
        return Err(ApiError::invalid(
            "hook.payload",
            format!("notification {kind:?} is not one codex/1 captures"),
        ));
    }
    let session = v
        .get("thread-id")
        .or_else(|| v.get("thread_id"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut messages: Vec<CapturedMessage> = v
        .get("input-messages")
        .or_else(|| v.get("input_messages"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|t| !t.trim().is_empty())
                .map(|t| message("user", t))
                .collect()
        })
        .unwrap_or_default();
    if let Some(last) = v
        .get("last-assistant-message")
        .or_else(|| v.get("last_assistant_message"))
        .and_then(Value::as_str)
        .filter(|t| !t.trim().is_empty())
    {
        messages.push(message("assistant", last));
    }
    if messages.is_empty() {
        return Ok(Step::Done(Adapted::nothing(session)));
    }
    messages.truncate(200);
    Ok(Step::Done(Adapted {
        events: vec![CaptureEvent {
            at: None,
            event: Some(Event::Episode(EpisodeEvent { messages })),
        }],
        session,
    }))
}
