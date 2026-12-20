//! Pluggable external [`MemoryCurator`] adapters for background self-maintaining memory curation:
//! - [`CommandCurator`]: runs a configured local executable/script with a JSON request envelope on
//!   stdin and parses `{"actions":[...]}` from stdout (zero HTTP dependencies).
//! - [`OpenAiCurator`] (feature `http`): calls any OpenAI-compatible `/v1/chat/completions` endpoint
//!   (local `llama-server`, Ollama, vLLM, or hosted API) with deterministic `temperature = 0`.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use agent_memory_core::ports::{CuratorAction, ExistingMemoryView, MemoryCurator};
#[cfg(feature = "http")]
use agent_memory_core::write::curator_protocol::{format_user_prompt, SYSTEM_PROMPT};
use agent_memory_core::write::curator_protocol::{parse_actions, request_envelope};

/// Maximum bytes read from a curator subprocess's stdout (1 MiB).
pub const MAX_CURATOR_OUTPUT: usize = 1024 * 1024;

/// Runs an external program/script implementing the `memory-curator/1` JSON stdin/stdout protocol.
#[derive(Debug, Clone)]
pub struct CommandCurator {
    argv: Vec<String>,
    timeout: Duration,
}

impl CommandCurator {
    pub fn new(argv: Vec<String>, timeout: Duration) -> Result<Self, String> {
        if argv.first().is_none_or(|p| p.trim().is_empty()) {
            return Err("curator.command names no program".into());
        }
        Ok(Self { argv, timeout })
    }
}

impl MemoryCurator for CommandCurator {
    fn ready(&self) -> bool {
        true
    }

    fn reconcile(&self, observation: &str, existing: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        let payload = request_envelope(observation, existing).to_string().into_bytes();
        let mut child = Command::new(&self.argv[0])
            .args(&self.argv[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot start curator command: {}", e.kind()))?;

        let mut stdin = child.stdin.take().ok_or_else(|| "curator command has no stdin".to_string())?;
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&payload);
        });
        let mut stdout = child.stdout.take().ok_or_else(|| "curator command has no stdout".to_string())?;
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let r = (&mut stdout).take(MAX_CURATOR_OUTPUT as u64 + 1).read_to_end(&mut buf);
            let _ = std::io::copy(&mut stdout, &mut std::io::sink());
            r.map(|_| buf)
        });

        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) if started.elapsed() >= self.timeout => {
                    let _ = child.kill();
                    let _ = child.wait();
                    drop((writer, reader));
                    return Err(format!("curator command timed out after {} s", self.timeout.as_secs()));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(e) => return Err(format!("waiting for curator command: {}", e.kind())),
            }
        };
        let _ = writer.join();
        let out = reader
            .join()
            .map_err(|_| "reading curator output failed".to_string())?
            .map_err(|e| format!("reading curator output: {}", e.kind()))?;
        if !status.success() {
            return Err(format!(
                "curator command exited with {}",
                status.code().map_or_else(|| "a signal".to_string(), |c| format!("status {c}"))
            ));
        }
        if out.len() > MAX_CURATOR_OUTPUT {
            return Err("curator output exceeds 1 MiB".into());
        }
        let text = String::from_utf8(out).map_err(|_| "curator output is not UTF-8".to_string())?;
        parse_actions(&text)
    }
}

/// Calls any OpenAI-compatible `/v1/chat/completions` endpoint (local `llama-server`, Ollama, or
/// hosted API) with deterministic greedy decoding (`temperature = 0`).
#[cfg(feature = "http")]
pub struct OpenAiCurator {
    model: String,
    base: String,
    key: Option<String>,
    http: crate::http::Http,
    max_tokens: u32,
}

#[cfg(feature = "http")]
impl OpenAiCurator {
    pub fn new(model: &str, base: &str, key: Option<String>, timeout: Duration, max_tokens: u32) -> Self {
        Self {
            model: model.to_string(),
            base: base.trim_end_matches('/').to_string(),
            key,
            http: crate::http::Http::new(timeout),
            max_tokens: max_tokens.clamp(32, 2048),
        }
    }
}

#[cfg(feature = "http")]
impl MemoryCurator for OpenAiCurator {
    fn ready(&self) -> bool {
        true
    }

    fn reconcile(&self, observation: &str, existing: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        let user = format_user_prompt(observation, existing);
        let body = serde_json::json!({
            "model": self.model,
            "messages": [
                {"role": "system", "content": SYSTEM_PROMPT},
                {"role": "user", "content": user},
            ],
            "response_format": {"type": "json_object"},
            "temperature": 0,
            "max_tokens": self.max_tokens,
        });
        let auth = self.key.as_ref().map(|k| format!("Bearer {k}"));
        let headers: Vec<(&str, &str)> = auth.iter().map(|a| ("authorization", a.as_str())).collect();
        let v = self
            .http
            .post_json(&format!("{}/chat/completions", self.base), &headers, &body)
            .map_err(|e| e.message)?;
        let content = v
            .pointer("/choices/0/message/content")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "curator endpoint returned no message content".to_string())?;
        parse_actions(content)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use agent_memory_core::model::enums::Kind;

    #[test]
    fn command_curator_round_trips_envelope_and_actions() {
        let c = CommandCurator::new(
            vec![
                "/bin/sh".into(),
                "-c".into(),
                r#"read -r line; case "$line" in *'"schema":"memory-curator/1"'*) echo '{"actions":[{"action":"supersede","target_ref":"m-1234567890","new_text":"Port is 9090.","reason":"updated"}]}';; *) exit 2;; esac"#.into(),
            ],
            Duration::from_secs(5),
        )
        .unwrap();
        let existing = vec![ExistingMemoryView {
            r#ref: "m-1234567890".into(),
            kind: Kind::Fact,
            text: "Port is 8080.".into(),
            valid_from_ms: 0,
        }];
        let acts = c.reconcile("Port is now 9090.", &existing).unwrap();
        assert_eq!(acts.len(), 1);
        assert!(matches!(acts[0], CuratorAction::Supersede { .. }));
    }

    #[test]
    fn command_curator_refuses_empty_argv_and_handles_timeout() {
        assert!(CommandCurator::new(vec![], Duration::from_secs(1)).is_err());
        let slow = CommandCurator::new(vec!["/bin/sh".into(), "-c".into(), "sleep 5".into()], Duration::from_millis(150)).unwrap();
        let err = slow.reconcile("obs", &[]).unwrap_err();
        assert!(err.contains("timed out"), "{err}");
    }
}
