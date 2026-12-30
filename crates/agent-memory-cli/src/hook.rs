//! `capture --hook <harness>` (interfaces §8.12): the light CLI forwards a harness hook's raw
//! payload (on standard input, or as the one argument Codex's `notify` gives) and needs no JSON:
//! the server's versioned adapter parses it. When the adapter wants a transcript the server cannot
//! read itself it answers `need_file {path}`, and this sends that file's last 256 KiB in a second
//! call, after checking the path here: absolute, no `..`, a regular `.jsonl` file of this user's.
//!
//! A hook must never get in the harness's way: every failure prints to standard error and exits 1
//! (Claude Code treats only exit 2 as blocking), and nothing is printed to standard output on
//! success beyond the server's one line.

use std::io::Read;

use agent_memory_proto::v1::{CaptureInput, CaptureOutput, HookPayload, Render};
use prost::Message;

use crate::agent_admin::data_of;
use crate::client::{self, CallError};
use crate::commands::{print_failure, print_result, route, with_env_defaults};
use crate::env::{Env, Io};
use crate::request;
use crate::session::{self, Failure};
use crate::tables::Op;

/// The most of a transcript sent: its last 256 KiB (ingestion §4).
pub const MAX_FILE: u64 = 256 * 1024;
/// The most of a payload read from standard input.
const MAX_PAYLOAD: u64 = 8 * 1024 * 1024;

/// Whether `args` ask for a hook capture.
pub fn wants(args: &[String]) -> bool {
    args.iter().any(|a| a == "--hook" || a.starts_with("--hook="))
}

/// `(harness, the other arguments)`: `--hook <harness>` or `--hook=<harness>` taken out.
fn split(args: &[String]) -> Result<(String, Vec<String>), String> {
    let mut harness = None;
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--hook" {
            harness = Some(it.next().ok_or("--hook takes a harness: claude-code or codex")?.clone());
        } else if let Some(h) = a.strip_prefix("--hook=") {
            harness = Some(h.to_string());
        } else {
            rest.push(a.clone());
        }
    }
    harness
        .map(|h| (h, rest))
        .ok_or_else(|| "--hook takes a harness: claude-code or codex".to_string())
}

/// The transcript at `path`, checked on this machine, its last 256 KiB from a whole line.
pub fn read_transcript(path: &str) -> Result<Vec<u8>, String> {
    let p = std::path::Path::new(path);
    if !p.is_absolute() || p.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err("the server asked for a path that is not absolute without `..`".into());
    }
    let real = std::fs::canonicalize(p).map_err(|e| format!("{path}: {e}"))?;
    if real.extension().is_none_or(|e| e != "jsonl") {
        return Err(format!("{path} is not a .jsonl file"));
    }
    let meta = std::fs::metadata(&real).map_err(|e| format!("{path}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("{path} is not a regular file"));
    }
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != agent_memory_platform::effective_uid() {
            return Err(format!("{path} is not owned by this user"));
        }
    }
    let mut f = std::fs::File::open(&real).map_err(|e| format!("{path}: {e}"))?;
    let from = meta.len().saturating_sub(MAX_FILE);
    std::io::Seek::seek(&mut f, std::io::SeekFrom::Start(from)).map_err(|e| format!("{path}: {e}"))?;
    let mut buf = Vec::new();
    f.take(MAX_FILE).read_to_end(&mut buf).map_err(|e| format!("{path}: {e}"))?;
    if from > 0 {
        buf = match buf.iter().position(|c| *c == b'\n') {
            Some(i) => buf[i + 1..].to_vec(),
            None => Vec::new(),
        };
    }
    Ok(buf)
}

fn failed(io: &mut Io, json: bool, f: Failure) -> i32 {
    // A hook that cannot capture must not block the harness: report, exit 1.
    print_failure(io, json, &f).min(1)
}

/// What a finished hook capture prints: `ok <refs>`, `ok nothing to capture`, or the JSON envelope.
fn accepted_text(out: &CaptureOutput, json: bool) -> String {
    let refs: Vec<&str> = out
        .accepted
        .iter()
        .filter_map(|a| a.episode.as_deref().or(a.r#ref.as_deref()))
        .collect();
    if json {
        let items: Vec<String> = out
            .accepted
            .iter()
            .map(|a| {
                let f = |o: &Option<String>| o.as_deref().map_or("null".to_string(), crate::json::quote);
                format!("{{\"event\":{},\"ref\":{},\"episode\":{}}}", a.event, f(&a.r#ref), f(&a.episode))
            })
            .collect();
        return format!("{{\"ok\":true,\"data\":{{\"accepted\":[{}]}},\"error\":null}}\n", items.join(","));
    }
    if refs.is_empty() {
        "ok nothing to capture\n".into()
    } else {
        format!("ok {}\n", refs.join(" "))
    }
}

/// Runs `capture --hook`.
pub fn run(env: &Env, io: &mut Io, op: &'static Op, args: &[String]) -> i32 {
    let (harness, rest) = match split(args) {
        Ok(x) => x,
        Err(m) => {
            return failed(
                io,
                false,
                Failure::new("invalid_input", m, "agent-memory capture --hook claude-code|codex"),
            )
        }
    };
    let mut parsed = match request::parse(Some(op), 1, &rest) {
        Ok(p) => p,
        Err(request::Usage(m)) => {
            return failed(
                io,
                false,
                Failure::new("invalid_input", m, "agent-memory capture --hook claude-code|codex"),
            )
        }
    };
    with_env_defaults(env, &mut parsed.globals);
    let g = parsed.globals.clone();
    if parsed.positionals.len() > 1 {
        return failed(
            io,
            g.json,
            Failure::new(
                "invalid_input",
                "capture --hook takes one payload",
                "the payload is the one argument, or standard input",
            ),
        );
    }
    let payload = match parsed.positionals.pop() {
        Some(p) => p,
        None => {
            let mut s = String::new();
            if let Err(e) = (&mut io.input).take(MAX_PAYLOAD + 1).read_to_string(&mut s) {
                return failed(
                    io,
                    g.json,
                    Failure::new(
                        "invalid_input",
                        format!("reading the payload from standard input: {e}"),
                        "pipe the hook's JSON in",
                    ),
                );
            }
            if s.len() as u64 > MAX_PAYLOAD {
                return failed(io, g.json, Failure::new("invalid_input", "the hook payload is over 8 MiB", ""));
            }
            s
        }
    };
    if payload.trim().is_empty() {
        return failed(
            io,
            g.json,
            Failure::new(
                "invalid_input",
                "no hook payload",
                "the harness gives it on standard input (Claude Code) or as an argument (Codex)",
            ),
        );
    }
    let session = match session::agent_session(env, &g) {
        Ok(s) => s,
        Err(f) => return failed(io, g.json, f),
    };
    let key = g.idempotency_key.clone().unwrap_or_else(|| crate::util::ulid(env.now_ms()));
    // The typed answer: with a rendering the server omits it, and `need_file` is in it.
    let render = Render::None;
    let root = crate::identity::repo_root(env);
    let workspace = root.join(".git").exists().then(|| root.to_string_lossy().into_owned());
    let meta = crate::commands::meta_parts(env, &g, &session, Some(&key), render, &workspace);
    let mut hook = HookPayload {
        harness,
        format: String::new(),
        payload,
        file_path: None,
        file: None,
    };
    for round in 0..2 {
        let input = CaptureInput {
            events: vec![],
            hook: Some(hook.clone()),
        };
        let bytes = request::encode_request(&meta, &input.encode_to_vec());
        let r = route(env, &session, &g);
        let reply = match client::call(&r, &session.cred.as_who(), &op.path(), &bytes, None) {
            Ok(r) => r,
            Err(CallError::Offline(why)) => {
                return failed(
                    io,
                    g.json,
                    Failure::new(
                        "unavailable",
                        format!("the memory server is offline ({why}); this turn was not captured"),
                        "start it: agent-memoryd serve",
                    ),
                )
            }
            Err(CallError::WrongServer(why)) | Err(CallError::Protocol(why)) => {
                return failed(io, g.json, Failure::new("unavailable", why, "check the server"))
            }
        };
        if !reply.ok() {
            return print_result(io, g.json, &reply).max(1);
        }
        let out = match data_of::<CaptureOutput>(&reply.result) {
            Ok(o) => o,
            Err(f) => return failed(io, g.json, f),
        };
        match out.need_file {
            Some(path) if round == 0 => match read_transcript(&path) {
                Ok(bytes) => {
                    hook.file_path = Some(path);
                    hook.file = Some(bytes);
                }
                Err(m) => return failed(io, g.json, Failure::new("invalid_input", m, "the transcript was not sent")),
            },
            Some(_) => {
                return failed(
                    io,
                    g.json,
                    Failure::new("internal", "the server asked for the transcript twice", "report this"),
                )
            }
            None => {
                io.say(&accepted_text(&out, g.json));
                return 0;
            }
        }
    }
    1
}
