//! Claude Code transcripts (`transcript_path` of a `Stop` or `SessionEnd` hook): the JSON-lines
//! file of the session, from which the last turn becomes one episode. Everything in it is data:
//! the person's words and the assistant's text keep their roles (the engine gives them the
//! connection's trust, which for a hook is `agent`), tool output is a `tool` message and so stays
//! `external` (ingestion §4).

use agent_memory_proto::v1::CapturedMessage;
use serde_json::Value;

/// The most bytes of one message the adapter forwards (the engine cuts the episode at 256 KiB).
const MESSAGE_CUT: usize = 8 * 1024;
/// A tool call's input and a tool result are summaries, not the output itself.
const TOOL_CUT: usize = 1024;
/// The messages of an episode (ingestion §4: 1 to 200).
const MAX_MESSAGES: usize = 200;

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

/// The text of a content value: a string, or the `text` blocks of an array.
fn text_blocks(content: &Value) -> Vec<String> {
    match content {
        Value::String(s) => vec![s.clone()],
        Value::Array(items) => items
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .map(str::to_string)
            .collect(),
        _ => vec![],
    }
}

/// T1: a compaction summary Claude Code put into the conversation: kept, marked injected (never
/// extracted), and never the prompt that opens a turn.
fn is_summary(entry: &Value) -> bool {
    entry.get("isCompactSummary").and_then(Value::as_bool) == Some(true)
}

/// Whether a user entry carries what a person typed (not only tool results, not a meta entry).
fn is_human(entry: &Value) -> bool {
    if entry.get("type").and_then(Value::as_str) != Some("user")
        || entry.get("isMeta").and_then(Value::as_bool) == Some(true)
        || is_summary(entry)
    {
        return false;
    }
    let content = &entry["message"]["content"];
    text_blocks(content).iter().any(|t| !t.trim().is_empty())
}

fn message(role: &str, text: String) -> CapturedMessage {
    CapturedMessage {
        role: role.into(),
        source: None,
        author: None,
        name: None,
        text,
        injected: None,
    }
}

/// The messages of the transcript's last turn: from the last human prompt to the end.
pub fn last_turn(bytes: &[u8]) -> Vec<CapturedMessage> {
    let text = String::from_utf8_lossy(bytes);
    let entries: Vec<Value> = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|e| {
            matches!(e.get("type").and_then(Value::as_str), Some("user" | "assistant"))
                && e.get("isSidechain").and_then(Value::as_bool) != Some(true)
        })
        .collect();
    let start = entries.iter().rposition(is_human).unwrap_or(0);
    let mut out = Vec::new();
    for e in &entries[start..] {
        let content = &e["message"]["content"];
        match e.get("type").and_then(Value::as_str) {
            Some("user") => {
                if e.get("isMeta").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                for t in text_blocks(content) {
                    if !t.trim().is_empty() {
                        let mut m = message("user", cut(&t, MESSAGE_CUT));
                        if is_summary(e) {
                            m.injected = Some(true);
                        }
                        out.push(m);
                    }
                }
                if let Value::Array(items) = content {
                    for b in items
                        .iter()
                        .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
                    {
                        let t = text_blocks(&b["content"]).join("\n");
                        if !t.trim().is_empty() {
                            out.push(message("tool", cut(&t, TOOL_CUT)));
                        }
                    }
                }
            }
            Some("assistant") => {
                let said = text_blocks(content).join("\n");
                if !said.trim().is_empty() {
                    out.push(message("assistant", cut(&said, MESSAGE_CUT)));
                }
                if let Value::Array(items) = content {
                    for b in items.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use")) {
                        let name = b.get("name").and_then(Value::as_str).unwrap_or("tool");
                        let input = b.get("input").map(Value::to_string).unwrap_or_default();
                        out.push(message("assistant", format!("[tool_use {name}] {}", cut(&input, TOOL_CUT))));
                    }
                }
            }
            _ => {}
        }
    }
    if out.len() > MAX_MESSAGES {
        // The prompt that opened the turn stays; the rest is the most recent.
        let tail = out.split_off(out.len() - (MAX_MESSAGES - 1));
        out.truncate(1);
        out.extend(tail);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const TURN: &str = include_str!("../../tests/golden/hooks/claude-code-1/transcript.jsonl");

    #[test]
    fn the_last_turn_runs_from_the_last_human_prompt() {
        let m = last_turn(TURN.as_bytes());
        let shown: Vec<String> = m.iter().map(|m| format!("{}: {}", m.role, m.text)).collect();
        assert_eq!(
            shown,
            vec![
                "user: Run the billing tests and tell me what fails.",
                "assistant: I will run the billing tests.",
                "assistant: [tool_use Bash] {\"command\":\"cargo test -p billing\"}",
                "tool: test billing::rounding::half_even ... FAILED",
                "assistant: One test fails: billing::rounding::half_even.",
            ]
        );
    }

    #[test]
    fn a_compaction_summary_is_kept_as_injected_and_never_opens_a_turn() {
        let t = concat!(
            "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"fix the export\"}}\n",
            "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"done\"}]}}\n",
            "{\"type\":\"user\",\"isCompactSummary\":true,\"message\":{\"role\":\"user\",\"content\":\"This session is being continued. Summary: ...\"}}\n",
        );
        let m = last_turn(t.as_bytes());
        let shown: Vec<(String, Option<bool>)> = m.iter().map(|m| (m.text.clone(), m.injected)).collect();
        assert_eq!(
            shown,
            vec![
                ("fix the export".to_string(), None),
                ("done".to_string(), None),
                ("This session is being continued. Summary: ...".to_string(), Some(true)),
            ]
        );
    }

    #[test]
    fn sidechains_meta_entries_and_garbage_lines_are_skipped() {
        let m = last_turn(b"not json\n{\"type\":\"summary\"}\n");
        assert!(m.is_empty());
    }

    #[test]
    fn a_long_turn_keeps_the_prompt_and_the_most_recent_messages() {
        let mut t = String::from("{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"first prompt of the turn\"}}\n");
        for i in 0..300 {
            t.push_str(&format!(
                "{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"step {i}\"}}]}}}}\n"
            ));
        }
        let m = last_turn(t.as_bytes());
        assert_eq!(m.len(), MAX_MESSAGES);
        assert_eq!(m[0].text, "first prompt of the turn");
        assert_eq!(m[MAX_MESSAGES - 1].text, "step 299");
    }
}
