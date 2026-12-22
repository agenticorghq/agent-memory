//! Dogfooding (round 37, AM-ADR-119/120): what the server saw of an agent's memory use, one JSON
//! line per event, and what that says about recall.
//!
//! With `[dogfood] log = true` the server appends to `<data root>/dogfood.jsonl` (mode 0600) one
//! line per `recall`, `feedback`, `reflect` and `remember` an agent makes, and one `prompt` line
//! per message a person typed that a harness hook captured. `report` turns the file into the
//! scoreboard (hit rate, misses, "not relevant", re-asks, recall latency); `replay` produces the
//! same file offline by replaying Claude Code transcripts through an in-process engine, so a
//! change can be scored on real conversations before it ships. Nothing here calls a model.
//!
//! The log holds query and prompt text: it is the owner's own record of their own server, kept
//! beside the stores. `[dogfood] text = false` keeps only the content-term hashes, which is enough
//! for every number of the report but not for reading its examples.

pub mod cli;
pub mod replay;
pub mod report;

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use agent_memory_core::dispatch::reply::{RawRequest, RawResponse};
use agent_memory_core::Reply;
use agent_memory_proto::v1::{
    CaptureOutput, ContextOutput, FeedbackInput, FeedbackScope, RecallInput, RecallOutput, ReconcileInput, ReconcileOutput, ReflectInput,
    RememberInput, RememberOutput, UseVerdict,
};
use prost::Message;
use serde_json::{json, Value};

/// The file name under the data root.
pub const FILE: &str = "dogfood.jsonl";

/// The operations the log records (the rest of the catalogue is not memory use).
pub fn logged(method: &str) -> bool {
    matches!(
        method,
        "Recall" | "Context" | "Feedback" | "Reflect" | "Remember" | "Capture" | "Reconcile"
    )
}

/// The append-only log of one server.
pub struct Log {
    file: Mutex<std::fs::File>,
    path: PathBuf,
    text: bool,
}

impl Log {
    /// Opens (creates, 0600) the log for appending. `text = false` keeps term hashes only.
    pub fn open(path: &Path, text: bool) -> Result<Log, String> {
        let mut o = std::fs::OpenOptions::new();
        o.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let file = o.open(path).map_err(|e| format!("the dogfood log {}: {e}", path.display()))?;
        Ok(Log {
            file: Mutex::new(file),
            path: path.to_path_buf(),
            text,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn write(&self, mut line: Value) {
        if !self.text {
            redact(&mut line);
        }
        let mut s = line.to_string();
        s.push('\n');
        // A full disk or a vanished file costs the line, never the call.
        if let Ok(mut f) = self.file.lock() {
            let _ = f.write_all(s.as_bytes());
        }
    }

    /// One call the gateway answered: `request` is the encoded `XRequest`, `ms` the time the
    /// server spent on it, `at` the engine's clock.
    pub fn call(&self, method: &str, request: &[u8], reply: &Reply, ms: f64, at: i64) {
        self.call_turn(method, request, reply, ms, at, None);
    }

    /// `call`, with the replay's turn number (the prompt the call was made for).
    pub fn call_turn(&self, method: &str, request: &[u8], reply: &Reply, ms: f64, at: i64, turn: Option<i64>) {
        let Some(agent) = reply.agent.clone() else { return };
        let req = RawRequest::decode(request).unwrap_or_default();
        let session = req.meta.as_ref().and_then(|m| m.session.as_ref()).map(|s| s.id.clone());
        let input = req.input.unwrap_or_default();
        let resp: RawResponse = reply.raw();
        let data = resp.data.unwrap_or_default();
        let mut line = json!({"at": at, "op": method.to_ascii_lowercase(), "agent": agent, "ok": reply.ok(),
            "ms": (ms * 100.0).round() / 100.0});
        if let Some(m) = &resp.meta {
            if !m.operation_id.is_empty() {
                line["op_id"] = json!(m.operation_id);
            }
            if m.tokens > 0 {
                line["tokens"] = json!(m.tokens);
            }
            if m.dropped > 0 {
                line["dropped"] = json!(m.dropped);
            }
            if m.truncated {
                line["truncated"] = json!(true);
            }
            if !m.degraded.is_empty() {
                line["degraded"] = json!(m.degraded);
            }
        }
        if let Some(err) = &resp.error {
            if let Ok(code) = agent_memory_proto::v1::ErrorCode::try_from(err.code) {
                line["error_code"] = json!(code.as_str_name().trim_start_matches("ERROR_CODE_").to_ascii_lowercase());
            }
        }
        if let Some(s) = session {
            line["session"] = json!(s);
        }
        if let Some(t) = turn {
            line["turn"] = json!(t);
        }
        match method {
            "Recall" => {
                let i = RecallInput::decode(input.as_slice()).unwrap_or_default();
                let o = RecallOutput::decode(data.as_slice()).unwrap_or_default();
                line["query"] = json!(agent_memory_core::redact::redact(&i.query.unwrap_or_default()).text);
                line["refs"] = json!(o.memories.iter().map(|m| m.r#ref.clone()).collect::<Vec<_>>());
                line["marked"] = json!(o.memories.iter().filter(|m| m.feedback.is_some()).count());
                if let Some(ans) = o.answer_status.as_deref() {
                    line["answer_status"] = json!(ans);
                }
                if let Some(why) = reply.abstain_reason {
                    line["abstain_reason"] = json!(why);
                }
            }
            "Context" => {
                let o = ContextOutput::decode(data.as_slice()).unwrap_or_default();
                line["pinned_present"] = json!(o.pinned.is_some());
                line["brief_present"] = json!(o.brief.is_some());
                line["reminders_present"] = json!(o.reminders.is_some());
            }
            "Capture" => {
                let o = CaptureOutput::decode(data.as_slice()).unwrap_or_default();
                line["accepted"] = json!(o.accepted.len());
                line["need_file"] = json!(o.need_file.is_some());
            }
            "Reconcile" => {
                let i = ReconcileInput::decode(input.as_slice()).unwrap_or_default();
                let o = ReconcileOutput::decode(data.as_slice()).unwrap_or_default();
                line["text"] = json!(agent_memory_core::redact::redact(&i.text).text);
                line["added"] = json!(o.added);
                line["superseded"] = json!(o.superseded);
                line["conflicts_flagged"] = json!(o.conflicts_flagged);
                line["procedures_upserted"] = json!(o.procedures_upserted);
                line["rejected"] = json!(o.rejected);
            }
            "Feedback" => {
                let i = FeedbackInput::decode(input.as_slice()).unwrap_or_default();
                let verdict = UseVerdict::try_from(i.verdict).unwrap_or(UseVerdict::Unspecified);
                line["verdict"] = json!(verdict_word(verdict));
                line["refs"] = json!(i.refs);
                if let Some(q) = i.query {
                    line["query"] = json!(q);
                }
                if let Ok(s) = FeedbackScope::try_from(i.scope) {
                    if s != FeedbackScope::Unspecified {
                        line["scope"] = json!(s.as_str_name().to_ascii_lowercase());
                    }
                }
            }
            "Reflect" => {
                let i = ReflectInput::decode(input.as_slice()).unwrap_or_default();
                line["helped"] = json!(i.helped);
                line["misled"] = json!(i.misled);
                line["irrelevant"] = json!(i.irrelevant);
            }
            "Remember" => {
                let i = RememberInput::decode(input.as_slice()).unwrap_or_default();
                let o = RememberOutput::decode(data.as_slice()).unwrap_or_default();
                line["text"] = json!(agent_memory_core::redact::redact(&i.text).text);
                line["refs"] = json!(o.written.iter().map(|w| w.r#ref.clone()).collect::<Vec<_>>());
            }
            _ => return,
        }
        self.write(line);
    }

    /// The messages a person typed in a turn a harness hook captured (one line each).
    pub fn prompts(&self, agent: &str, session: Option<&str>, texts: &[String], at: i64) {
        for t in texts {
            let safe = agent_memory_core::redact::redact(t).text;
            let mut line = json!({"at": at, "op": "prompt", "agent": agent, "text": safe});
            if let Some(s) = session {
                line["session"] = json!(s);
            }
            self.write(line);
        }
    }

    /// The replay's prompt line: its turn and the memory it was remembered as.
    pub fn prompt_turn(&self, agent: &str, session: &str, text: &str, at: i64, turn: i64, r#ref: Option<&str>) {
        let mut line = json!({"at": at, "op": "prompt", "agent": agent, "session": session, "text": text, "turn": turn});
        if let Some(r) = r#ref {
            line["ref"] = json!(r);
        }
        self.write(line);
    }
}

/// The messages a person typed among captured events: `user` messages of episodes, carry-over and
/// compaction summaries (`injected`) left out.
pub fn typed(events: &[agent_memory_proto::v1::CaptureEvent]) -> Vec<String> {
    use agent_memory_proto::v1::capture_event::Event;
    events
        .iter()
        .filter_map(|e| match &e.event {
            Some(Event::Episode(ep)) => Some(ep),
            _ => None,
        })
        .flat_map(|ep| ep.messages.iter())
        .filter(|m| m.role == "user" && m.injected != Some(true) && !m.text.trim().is_empty())
        .map(|m| m.text.clone())
        .collect()
}

fn verdict_word(v: UseVerdict) -> &'static str {
    match v {
        UseVerdict::Helpful => "helpful",
        UseVerdict::Harmful => "harmful",
        UseVerdict::Irrelevant => "irrelevant",
        UseVerdict::Unspecified => "",
    }
}

/// `text = false`: every free text field becomes its content-term hashes (`"<field>_terms"`).
fn redact(line: &mut Value) {
    for field in ["query", "text"] {
        if let Some(t) = line.get(field).and_then(Value::as_str).map(str::to_string) {
            let hashes: Vec<String> = terms(&t).iter().map(|w| format!("{:016x}", term_hash(w))).collect();
            if let Some(o) = line.as_object_mut() {
                o.remove(field);
                o.insert(format!("{field}_terms"), json!(hashes));
            }
        }
    }
}

fn term_hash(w: &str) -> u64 {
    let h = blake3::hash(w.as_bytes());
    u64::from_le_bytes(h.as_bytes()[..8].try_into().unwrap_or([0; 8]))
}

/// English function words and the words every coding conversation repeats: they say nothing about
/// whether two prompts ask the same thing.
const STOP: &[&str] = &[
    "the", "and", "for", "are", "but", "not", "you", "all", "any", "can", "had", "her", "was", "one", "our", "out", "has", "him", "his",
    "how", "its", "may", "new", "now", "old", "see", "two", "way", "who", "did", "get", "got", "let", "say", "she", "too", "use", "that",
    "with", "this", "from", "they", "have", "what", "when", "will", "your", "there", "their", "would", "could", "should", "about", "which",
    "into", "than", "then", "them", "these", "those", "been", "were", "also", "just", "like", "some", "make", "made", "more", "most",
    "only", "very", "here", "where", "does", "done", "want", "need", "please", "thanks", "thank", "okay", "yes", "sure", "why", "each",
    "other", "same", "such", "over", "after", "before", "again", "still", "well", "much", "many", "being", "because", "while", "doing",
    "going", "know", "think", "look", "take", "give", "work", "file", "files", "code", "it's", "don't", "can't", "i'm", "let's", "that's",
    "there's", "what's",
];

/// The content terms of a text: lowercase words of three or more letters or digits (not all
/// digits), without stop words. The report compares prompts and queries by these.
pub fn terms(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '_' || c == '-'))
        .map(|w| w.trim_matches(|c| c == '\'' || c == '-' || c == '_').to_lowercase())
        .filter(|w| w.chars().count() >= 3 && !w.chars().all(|c| c.is_ascii_digit()) && !STOP.contains(&w.as_str()))
        .collect()
}

/// The terms of a logged line's `field`: from the text, or the stored hashes of a redacted log.
pub fn line_terms(line: &Value, field: &str) -> BTreeSet<String> {
    if let Some(t) = line.get(field).and_then(Value::as_str) {
        return terms(t).iter().map(|w| format!("{:016x}", term_hash(w))).collect();
    }
    line.get(format!("{field}_terms"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
