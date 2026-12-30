//! The `claude-code/1` adapter: what Claude Code's hooks send on stdin (interfaces §8.12).
//!
//! - `PostToolUse` and `PostToolUseFailure` on `Bash`: a command that matches the test and build
//!   patterns becomes an `outcome` event from its exit status (`PostToolUse` means the command
//!   ran to completion, so status 0 unless the response says otherwise; `PostToolUseFailure`
//!   carries the status in its error text).
//! - `Stop` and `SessionEnd`: the turn as an episode, from the transcript the payload names. The
//!   adapter asks for the file when the server cannot read it itself (`NeedFile`).
//!
//! Anything else is refused: hook names and payloads belong to the harness and change with its
//! versions, so an unknown shape must be seen, not guessed at.

use agent_memory_core::ApiError;
use agent_memory_proto::v1::capture_event::Event;
use agent_memory_proto::v1::{CaptureEvent, EpisodeEvent, Outcome, OutcomeEvent};
use serde_json::Value;

use super::{transcript, Adapted, Step, Transcript};

pub const FORMAT: &str = "claude-code/1";

/// Commands (as their leading non-flag words) whose result is an outcome: tests and builds.
const PATTERNS: &[&[&str]] = &[
    &["cargo", "test"],
    &["cargo", "nextest"],
    &["cargo", "build"],
    &["cargo", "check"],
    &["cargo", "clippy"],
    &["npm", "test"],
    &["npm", "run", "test"],
    &["npm", "run", "build"],
    &["yarn", "test"],
    &["yarn", "build"],
    &["pnpm", "test"],
    &["pnpm", "build"],
    &["pnpm", "run", "test"],
    &["pnpm", "run", "build"],
    &["bun", "test"],
    &["deno", "test"],
    &["pytest"],
    &["python", "pytest"],
    &["python3", "pytest"],
    &["tox"],
    &["go", "test"],
    &["go", "build"],
    &["go", "vet"],
    &["make", "test"],
    &["make", "check"],
    &["make", "build"],
    &["make"],
    &["ctest"],
    &["gradle", "test"],
    &["gradle", "build"],
    &["gradlew", "test"],
    &["gradlew", "build"],
    &["mvn", "test"],
    &["mvn", "verify"],
    &["mvn", "package"],
    &["dotnet", "test"],
    &["dotnet", "build"],
    &["rspec"],
    &["bundle", "exec", "rspec"],
];

fn field<'a>(v: &'a Value, name: &str) -> Option<&'a str> {
    v.get(name).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// The first segment of a shell command line that is a test or build, as typed.
fn matching_segment(command: &str) -> Option<String> {
    for seg in command.split(['\n', ';', '|', '&']) {
        let words: Vec<&str> = seg.split_whitespace().collect();
        // Leading `VAR=value` assignments and `env`/`time` wrappers are not the command.
        let words: Vec<&str> = words
            .into_iter()
            .skip_while(|w| (w.contains('=') && !w.starts_with('-')) || matches!(*w, "env" | "time" | "sudo" | "nohup"))
            .collect();
        let plain: Vec<&str> = words
            .iter()
            .copied()
            .filter(|w| !w.starts_with('-') && !w.starts_with('+'))
            .collect();
        let base: Vec<&str> = plain
            .iter()
            .enumerate()
            .map(|(i, w)| if i == 0 { w.rsplit('/').next().unwrap_or(w) } else { *w })
            .collect();
        if PATTERNS.iter().any(|p| base.len() >= p.len() && base[..p.len()] == **p) {
            return Some(seg.trim().to_string());
        }
    }
    None
}

fn cut(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &s[..end])
}

/// The exit status of a finished command from a `PostToolUse` response, if it says.
fn response_status(resp: &Value) -> Option<i64> {
    ["exit_code", "exitCode", "returnCode", "return_code", "code"]
        .iter()
        .find_map(|k| resp.get(*k).and_then(Value::as_i64))
}

/// `Exit code 101` at the start of a `PostToolUseFailure` error.
fn failure_status(error: &str) -> Option<i64> {
    let rest = error.trim_start().strip_prefix("Exit code ")?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn outcome_event(command: &str, status: Option<i64>, timed_out: bool) -> CaptureEvent {
    let shown = cut(command, 160);
    let (outcome, summary) = match (status, timed_out) {
        (_, true) => (Outcome::Timeout, format!("`{shown}` timed out")),
        (Some(0), _) => (Outcome::Success, format!("`{shown}` passed (exit status 0)")),
        (Some(n), _) => (Outcome::Failure, format!("`{shown}` failed with exit status {n}")),
        (None, _) => (Outcome::Failure, format!("`{shown}` failed")),
    };
    CaptureEvent {
        at: None,
        event: Some(Event::Outcome(OutcomeEvent {
            source_kind: "test".into(),
            outcome: outcome as i32,
            summary,
            ..Default::default()
        })),
    }
}

/// Parses one payload.
pub fn parse(payload: &str, file: Option<&[u8]>, transcript: &Transcript) -> Result<Step, ApiError> {
    let v: Value = serde_json::from_str(payload).map_err(|_| {
        ApiError::invalid("hook.payload", "the claude-code hook payload is not JSON")
            .hint("the hook command is: agent-memory capture --hook claude-code")
    })?;
    let name = field(&v, "hook_event_name")
        .ok_or_else(|| ApiError::invalid("hook.payload", "no hook_event_name: not a claude-code hook payload (claude-code/1)"))?;
    let session = field(&v, "session_id").map(str::to_string);
    match name {
        "PostToolUse" | "PostToolUseFailure" => {
            if field(&v, "tool_name") != Some("Bash") {
                return Ok(Step::Done(Adapted::nothing(session)));
            }
            let Some(command) = v.get("tool_input").and_then(|i| field(i, "command")) else {
                return Err(ApiError::invalid("hook.payload", "a Bash tool call without tool_input.command"));
            };
            let Some(seg) = matching_segment(command) else {
                return Ok(Step::Done(Adapted::nothing(session)));
            };
            let resp = v.get("tool_response").cloned().unwrap_or(Value::Null);
            if resp.get("interrupted").and_then(Value::as_bool) == Some(true) {
                // The person stopped it: nothing was learned about the code.
                return Ok(Step::Done(Adapted::nothing(session)));
            }
            let event = if name == "PostToolUseFailure" {
                let error = field(&v, "error").unwrap_or("");
                let timed_out = failure_status(error).is_none() && error.to_ascii_lowercase().contains("timed out");
                outcome_event(&seg, failure_status(error), timed_out)
            } else {
                outcome_event(&seg, Some(response_status(&resp).unwrap_or(0)), false)
            };
            Ok(Step::Done(Adapted {
                events: vec![event],
                session,
            }))
        }
        "Stop" | "SessionEnd" => {
            if v.get("stop_hook_active").and_then(Value::as_bool) == Some(true) {
                return Ok(Step::Done(Adapted::nothing(session)));
            }
            let path =
                field(&v, "transcript_path").ok_or_else(|| ApiError::invalid("hook.payload", "a Stop hook without transcript_path"))?;
            let bytes = match transcript.bytes(path, file)? {
                Some(b) => b,
                None => return Ok(Step::NeedFile(path.to_string())),
            };
            let messages = transcript::last_turn(&bytes);
            if messages.is_empty() {
                return Ok(Step::Done(Adapted::nothing(session)));
            }
            Ok(Step::Done(Adapted {
                events: vec![CaptureEvent {
                    at: None,
                    event: Some(Event::Episode(EpisodeEvent { messages })),
                }],
                session,
            }))
        }
        other => Err(
            ApiError::invalid("hook.payload", format!("hook {other:?} is not one claude-code/1 captures"))
                .hint("`agent-memoryd setup --harness claude-code` installs PostToolUse, PostToolUseFailure and Stop"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_and_build_commands_are_recognised_through_wrappers_and_flags() {
        for c in [
            "cargo test",
            "cargo +nightly test -p billing -- --nocapture",
            "RUST_LOG=debug cargo test --workspace",
            "cd crates/x && cargo build --release",
            "time /usr/bin/pytest -x tests/",
            "python -m pytest",
            "npm run test -- --watch=false",
            "make",
            "go test ./... | tee out.txt",
        ] {
            assert!(matching_segment(c).is_some(), "{c}");
        }
        for c in [
            "ls -la",
            "git status",
            "cargo fmt",
            "echo cargo test",
            "npm install",
            "cat Makefile",
        ] {
            assert!(matching_segment(c).is_none(), "{c}");
        }
    }

    #[test]
    fn the_segment_that_matches_is_the_one_named() {
        assert_eq!(
            matching_segment("cd crates/x && cargo test -p a").as_deref(),
            Some("cargo test -p a")
        );
    }

    #[test]
    fn exit_codes_come_from_the_failure_text() {
        assert_eq!(failure_status("Exit code 101\nerror: test failed"), Some(101));
        assert_eq!(failure_status("Command timed out"), None);
    }
}
