//! The `command` extractor (ingestion §7.1, P2 C1): runs a configured program for each job. The
//! program gets one JSON envelope on stdin, `{"schema": <id>, "schema_json": <schema>, "system":
//! <prompt>, "input": <job input>}`, and prints the structured output JSON on stdout. Any model,
//! local or hosted, fits behind a script; the engine still never calls one.
//!
//! Failures: a timeout, or exit status 75 (`EX_TEMPFAIL`), is retryable; any other non-zero exit,
//! an output over [`MAX_OUTPUT`] or an output that is not JSON fails the job. The program's stderr
//! is discarded and its stdout never reaches an error message (it may echo the input).

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::{Error, Extractor, Request, Response, Usage};

/// The most bytes read from the program's stdout.
pub const MAX_OUTPUT: usize = 8 * 1024 * 1024;
/// The exit status that asks for a retry (`EX_TEMPFAIL`).
pub const TEMPFAIL: i32 = 75;

#[derive(Debug, Clone)]
pub struct CommandExtractor {
    argv: Vec<String>,
    timeout: Duration,
    model: String,
}

impl CommandExtractor {
    /// `argv[0]` is the program (no shell); the model name reported at submit is
    /// `command:<file name of argv[0]>`.
    pub fn new(argv: Vec<String>, timeout: Duration) -> Result<Self, String> {
        let first = argv.first().filter(|p| !p.is_empty()).ok_or("worker.command names no program")?;
        let name = std::path::Path::new(first)
            .file_name()
            .map_or_else(|| first.clone(), |n| n.to_string_lossy().into_owned());
        Ok(Self {
            model: format!("command:{name}"),
            argv,
            timeout,
        })
    }

    fn envelope(req: &Request) -> Result<Vec<u8>, Error> {
        let parse = |what: &str, s: &str| -> Result<Value, Error> {
            serde_json::from_str(s).map_err(|_| Error::new(format!("the job's {what} is not JSON"), false))
        };
        let v = json!({
            "schema": req.schema_id,
            "schema_json": parse("schema", req.schema_json)?,
            "system": req.system,
            "input": parse("input", req.input_json)?,
        });
        Ok(v.to_string().into_bytes())
    }
}

impl Extractor for CommandExtractor {
    fn id(&self) -> (String, String) {
        (self.model.clone(), "1".into())
    }

    fn extract(&self, req: &Request) -> Result<Response, Error> {
        let envelope = Self::envelope(req)?;
        let mut child = Command::new(&self.argv[0])
            .args(&self.argv[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Error::new(format!("cannot start the extractor command: {}", e.kind()), false))?;
        let mut stdin = child.stdin.take().ok_or_else(|| Error::new("no stdin", false))?;
        let writer = std::thread::spawn(move || {
            // A program that exits without reading its input closes the pipe: not our failure.
            let _ = stdin.write_all(&envelope);
        });
        let mut stdout = child.stdout.take().ok_or_else(|| Error::new("no stdout", false))?;
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let r = (&mut stdout).take(MAX_OUTPUT as u64 + 1).read_to_end(&mut buf);
            // Drain the rest so the program is never blocked on a full pipe.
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
                    // The pipe threads end when the program's descendants close the pipes; a
                    // grandchild may outlive the kill, so they are left to finish on their own.
                    drop((writer, reader));
                    return Err(Error::new(
                        format!("the extractor command timed out after {} s", self.timeout.as_secs()),
                        true,
                    ));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(e) => return Err(Error::new(format!("waiting for the extractor command: {}", e.kind()), true)),
            }
        };
        let _ = writer.join();
        let out = reader
            .join()
            .map_err(|_| Error::new("reading the extractor's output", false))?
            .map_err(|e| Error::new(format!("reading the extractor's output: {}", e.kind()), false))?;
        if !status.success() {
            let code = status.code();
            return Err(Error::new(
                format!(
                    "the extractor command exited with {}",
                    code.map_or_else(|| "a signal".to_string(), |c| format!("status {c}"))
                ),
                code == Some(TEMPFAIL),
            ));
        }
        if out.len() > MAX_OUTPUT {
            return Err(Error::new("the extractor's output is over 8 MiB", false));
        }
        let text = String::from_utf8(out).map_err(|_| Error::new("the extractor's output is not UTF-8", false))?;
        let payload: Value = serde_json::from_str(text.trim()).map_err(|_| Error::new("the extractor's output is not JSON", false))?;
        Ok(Response {
            payload: payload.to_string(),
            model: self.model.clone(),
            version: "1".into(),
            usage: Usage::default(),
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn req() -> Request<'static> {
        Request {
            schema_id: "episode-extraction/1",
            schema_json: r#"{"type":"object"}"#,
            system: "extract",
            input_json: r#"{"messages":[]}"#,
        }
    }

    fn sh(script: &str, timeout_ms: u64) -> CommandExtractor {
        CommandExtractor::new(
            vec!["/bin/sh".into(), "-c".into(), script.into()],
            Duration::from_millis(timeout_ms),
        )
        .unwrap()
    }

    #[test]
    fn the_program_reads_the_envelope_and_its_stdout_is_the_payload() {
        // Echo the envelope's schema id back inside a payload.
        let e = sh(
            r#"read -r line; case "$line" in *'"schema":"episode-extraction/1"'*) echo '{"memories":[]}';; *) exit 3;; esac"#,
            5_000,
        );
        let r = e.extract(&req()).unwrap();
        assert_eq!(r.payload, r#"{"memories":[]}"#);
        assert_eq!(e.id().0, "command:sh");
    }

    #[test]
    fn failures_are_retryable_only_for_tempfail_and_timeouts() {
        let bad = sh("cat >/dev/null; exit 2", 5_000).extract(&req()).unwrap_err();
        assert!(!bad.retryable && bad.message.contains("status 2"), "{bad:?}");
        let temp = sh("cat >/dev/null; exit 75", 5_000).extract(&req()).unwrap_err();
        assert!(temp.retryable, "{temp:?}");
        let slow = sh("sleep 5", 200).extract(&req()).unwrap_err();
        assert!(slow.retryable && slow.message.contains("timed out"), "{slow:?}");
        let junk = sh("cat >/dev/null; echo 'secret input echoed'", 5_000).extract(&req()).unwrap_err();
        assert!(!junk.retryable && !junk.message.contains("secret"), "{junk:?}");
    }

    #[test]
    fn an_empty_command_is_refused() {
        assert!(CommandExtractor::new(vec![], Duration::from_secs(1)).is_err());
    }
}
