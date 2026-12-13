//! Run from the repository root with a local OpenAI-compatible inference server already listening:
//!
//! `NO_PROXY=127.0.0.1 cargo run -p agent-memory-bench --example local_extraction -- INPUT_JSON PORT CACHE_DIR`
//!
//! The server must serve `/v1/chat/completions` directly on 127.0.0.1, expose a local model as
//! `local-extraction`, and support strict JSON-schema responses. Use a server that runs inference
//! locally and makes no upstream requests. This client uses a fixed dummy bearer token.
//!
//! INPUT_JSON is a public, sanitized array of conversations:
//! `[{"id":"case-1","messages":[{"role":"user","text":"I adopted a cat."}],"evidence":[1]}]`.
//! Evidence is a list of 1-based positions in the full message array that point to user messages.
//! Labels are used to score citations. Every conversation runs in its own scratch store, with
//! the Conversation prompt and normal date handling anchored at 2025-01-01 UTC. The engine's usual
//! sanitization and 6,000-character per-message prompt limit apply. Inputs over the 200-message
//! limit are refused.
//!
//! CACHE_DIR must be a new directory under a trusted parent. Its numbered subdirectories hold
//! recorded model responses, which may contain excerpts from the input. The root is created with
//! mode 0700 on Unix. On other platforms use a parent directory with private permissions.
//! Stdout is one NDJSON summary per conversation. Token counts are those supplied by the server
//! (zero if omitted). Job failures produce a nonzero exit after the remaining conversations run.

use std::collections::HashSet;
use std::fs::{self, DirBuilder};
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use agent_memory_core::proto::time::days_from_civil;
use agent_memory_core::write::capture::{MAX_BYTES, MAX_MESSAGES};
use agent_memory_core::EngineConfig;
use agent_memory_extract::prompt::Profile;
use agent_memory_extract::{Extractor, OpenAiExtractor, RecordedExtractor};
use agent_memory_testkit::longmemeval::data::{Message, Session, Turn};
use agent_memory_testkit::longmemeval::episodes;
use serde_json::{json, Value};

struct Conversation {
    id: String,
    session: Session,
}

fn main() -> ExitCode {
    match run() {
        Ok(false) => ExitCode::SUCCESS,
        Ok(true) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("local_extraction: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<bool, String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [input, port, cache] = args.as_slice() else {
        return Err("usage: local_extraction INPUT_JSON PORT CACHE_DIR".into());
    };
    let port = port
        .to_str()
        .and_then(|value| value.parse::<u16>().ok())
        .filter(|&value| value != 0)
        .ok_or("PORT must be an integer from 1 to 65535")?;
    check_proxy()?;
    let conversations = load(Path::new(input))?;
    let cache = Path::new(cache);
    create_cache(cache)?;
    let live: Arc<dyn Extractor> = Arc::new(OpenAiExtractor::new(
        "local-extraction",
        "local-extraction-dummy".into(),
        &format!("http://127.0.0.1:{port}/v1"),
    ));

    let mut failed = false;
    let mut output = io::stdout().lock();
    for (offset, conversation) in conversations.iter().enumerate() {
        let slot = offset + 1;
        let (summary, job_failed) = extract(conversation, slot, cache, live.clone());
        failed |= job_failed;
        writeln!(output, "{summary}")
            .and_then(|()| output.flush())
            .map_err(|_| "could not write the NDJSON summary")?;
    }
    Ok(failed)
}

fn check_proxy() -> Result<(), &'static str> {
    // The existing HTTP adapter consults the environment. Check the same variable precedence.
    let has_proxy = ["ALL_PROXY", "all_proxy", "HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()));
    let bypass = std::env::var("NO_PROXY")
        .or_else(|_| std::env::var("no_proxy"))
        .is_ok_and(|value| value.split(',').any(|entry| matches!(entry, "127.0.0.1" | "*")));
    if has_proxy && !bypass {
        return Err("set NO_PROXY=127.0.0.1 for the local server");
    }
    Ok(())
}

fn create_cache(path: &Path) -> Result<(), &'static str> {
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            "CACHE_DIR already exists; choose a fresh path"
        } else {
            "could not create CACHE_DIR"
        }
    })
}

fn load(path: &Path) -> Result<Vec<Conversation>, String> {
    let bytes = fs::read(path).map_err(|_| "could not read INPUT_JSON")?;
    let input: Value = serde_json::from_slice(&bytes).map_err(|_| "INPUT_JSON is invalid JSON")?;
    let records = input
        .as_array()
        .filter(|records| !records.is_empty())
        .ok_or("INPUT_JSON must be a nonempty array")?;
    let mut ids = HashSet::new();
    records
        .iter()
        .enumerate()
        .map(|(index, record)| {
            let result = parse_conversation(record).and_then(|conversation| {
                if ids.insert(conversation.id.clone()) {
                    Ok(conversation)
                } else {
                    Err("id must be unique")
                }
            });
            result.map_err(|error| format!("record {}: {error}", index + 1))
        })
        .collect()
}

fn parse_conversation(record: &Value) -> Result<Conversation, &'static str> {
    if !record.as_object().is_some_and(|fields| fields.len() == 3) {
        return Err("expected an object with id, messages and evidence");
    }
    let id = record["id"]
        .as_str()
        .filter(|id| !id.trim().is_empty())
        .ok_or("id must be a nonblank string")?;
    let input_messages = record["messages"]
        .as_array()
        .filter(|messages| (1..=MAX_MESSAGES.min(200)).contains(&messages.len()))
        .ok_or("messages must be an array of 1 to 200 messages")?;
    let messages: Vec<Message> = input_messages
        .iter()
        .map(|message| {
            if !message.as_object().is_some_and(|fields| fields.len() == 2) {
                return Err("each message must have role and text");
            }
            let role = message["role"]
                .as_str()
                .filter(|role| matches!(*role, "user" | "assistant"))
                .ok_or("each message role must be user or assistant")?;
            let text = message["text"].as_str().ok_or("each message text must be a string")?;
            Ok(Message {
                role: role.into(),
                text: text.into(),
            })
        })
        .collect::<Result<_, _>>()?;
    if messages.iter().map(|message| message.text.len()).sum::<usize>() > MAX_BYTES {
        return Err("messages exceed the capture byte limit");
    }

    let mut labeled = HashSet::new();
    for index in record["evidence"].as_array().ok_or("evidence must be an array")? {
        let index = index
            .as_u64()
            .and_then(|value| usize::try_from(value).ok())
            .filter(|&position| (1..=messages.len()).contains(&position) && messages[position - 1].role == "user")
            .ok_or("evidence must contain 1-based positions of user messages")?;
        if !labeled.insert(index) {
            return Err("evidence positions must be unique");
        }
    }
    let user_turns = messages
        .iter()
        .enumerate()
        .filter(|(_, message)| message.role == "user")
        .map(|(offset, message)| Turn {
            index: (offset + 1) as u32,
            text: message.text.clone(),
            has_answer: labeled.contains(&(offset + 1)),
        })
        .collect();
    Ok(Conversation {
        id: id.into(),
        session: Session {
            id: "local-extraction".into(),
            date: "2025-01-01".into(),
            date_ms: days_from_civil(2025, 1, 1) * 86_400_000,
            pos: 0,
            user_turns,
            messages,
        },
    })
}

fn extract(conversation: &Conversation, slot: usize, cache: &Path, live: Arc<dyn Extractor>) -> (Value, bool) {
    // A separate cache directory also forces independent live inference for identical inputs.
    let recorder = Arc::new(RecordedExtractor::record(cache.join(slot.to_string()), live));
    let start = Instant::now();
    let result = episodes::extract_sessions(
        std::slice::from_ref(&conversation.session),
        recorder.clone(),
        1,
        Profile::Conversation,
        EngineConfig::default().date_events,
    );
    let wall_s = start.elapsed().as_secs_f64();
    let (live_responses, usage) = recorder.live();
    let (status, jobs, metrics) = match result {
        Ok((run, _engine)) => {
            let status = if run.stats.failed > 0 {
                "job_failed"
            } else if run.reports.len() != 1 || live_responses != 1 {
                "unexpected_job_or_response_count"
            } else {
                "complete"
            };
            let jobs: Vec<_> = run
                .reports
                .iter()
                .map(|report| {
                    let validation = if report.invalid_payload {
                        "invalid_payload"
                    } else if report.error.is_some() {
                        "not_completed"
                    } else if report.rejected.is_empty() {
                        "accepted"
                    } else {
                        "accepted_with_rejections"
                    };
                    json!({
                        "validation": validation,
                        "elapsed_ms": report.elapsed_ms,
                        "proposed": report.proposed,
                        "applied": report.memories,
                        "rejections": report.rejected.len(),
                    })
                })
                .collect();
            (status, jobs, run.metrics)
        }
        Err(_) => ("session_failed", Vec::new(), Value::Null),
    };
    // Provider errors and validator details can quote input, so report statuses and counts only.
    let summary = json!({
        "id": conversation.id,
        "cache_slot": slot,
        "status": status,
        "profile": "conversation",
        "wall_s": wall_s,
        "live_responses": live_responses,
        "input_tokens": usage.input_tokens,
        "output_tokens": usage.output_tokens,
        "jobs": jobs,
        "metrics": metrics,
    });
    (summary, status != "complete")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversation() -> Value {
        json!({
            "id": "test",
            "messages": [
                {"role":"user", "text":"Hello"},
                {"role":"assistant", "text":"Any news?"},
                {"role":"user", "text":"I adopted a dog."}
            ],
            "evidence":[3]
        })
    }

    #[test]
    fn labels_use_the_original_turn_numbers() {
        let c = parse_conversation(&conversation()).unwrap();
        assert_eq!(c.session.messages.len(), 3);
        let labels: Vec<_> = c.session.user_turns.iter().map(|t| (t.index, t.has_answer)).collect();
        assert_eq!(labels, vec![(1, false), (3, true)]);
    }

    #[test]
    fn invalid_labels_and_extra_fields_are_rejected() {
        for bad in [json!([0]), json!([2]), json!([3, 3]), json!([4]), json!(["3"])] {
            let mut input = conversation();
            input["evidence"] = bad;
            assert!(parse_conversation(&input).is_err());
        }
        let mut input = conversation();
        input["messages"][1]["role"] = json!("system");
        assert!(parse_conversation(&input).is_err());
        let mut input = conversation();
        input["gold"] = json!("unrecognized");
        assert!(parse_conversation(&input).is_err());
    }
}
