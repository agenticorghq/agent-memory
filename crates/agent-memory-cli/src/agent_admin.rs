//! The admin commands that move bytes (P1a A11, interfaces §8.16): `agent export` (the stream to a
//! file or standard output) and `agent upload` (chunked, resumable by offset). `agent move` is
//! `agent_move.rs`.

use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::time::Duration;

use agent_memory_proto::v1::{self, Render};
use prost::Message;

use crate::account::{call_failure, error_failure, RawResp};
use crate::client::{self, CallError, Reply, Route};
use crate::commands::{print_failure, print_result, route, usage_error, with_env_defaults};
use crate::env::{Env, Io};
use crate::json::quote;
use crate::request::{self, MetaParts};
use crate::session::{self, Failure, Session};
use crate::tables::{by_cli, Op};

/// Bytes per upload chunk (the server takes at most 1 MiB).
const CHUNK: usize = 1 << 20;
/// How long an import, or one chunk of a big upload, may take.
pub(crate) const LONG: Duration = Duration::from_secs(3600);
/// Tries of an upload that a broken connection interrupts.
const TRIES: u32 = 4;

pub(crate) fn meta(agent: &str, render: Render) -> MetaParts<'_> {
    MetaParts {
        thread: Default::default(),
        agent,
        render,
        idempotency_key: None,
        session: None,
        parent_session: None,
        subagent: None,
        model: None,
        trajectory: None,
        workspace: None,
        dry_run: false,
        deadline_ms: None,
        act_as: None,
        content_trust: None,
    }
}

pub(crate) fn result_failure(r: &v1::Result) -> Option<Failure> {
    if r.code == 0 {
        return None;
    }
    let raw = RawResp::decode(r.response.as_slice()).ok()?;
    Some(
        raw.error
            .map_or_else(|| Failure::new("internal", "the call failed", ""), |e| error_failure(&e)),
    )
}

pub(crate) fn data_of<O: Message + Default>(r: &v1::Result) -> Result<O, Failure> {
    if let Some(f) = result_failure(r) {
        return Err(f);
    }
    let raw = RawResp::decode(r.response.as_slice()).map_err(|e| Failure::new("unavailable", e.to_string(), ""))?;
    O::decode(raw.data.unwrap_or_default().as_slice()).map_err(|e| Failure::new("unavailable", e.to_string(), ""))
}

pub(crate) fn private_file(path: &std::path::Path) -> std::io::Result<File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
}

// ---- export -------------------------------------------------------------------------------------

/// Streams an export into `sink`; the result of the call.
pub(crate) fn stream_export(env: &Env, s: &Session, r: &Route, agent: &str, input: &[u8], sink: &mut dyn Write) -> Result<Reply, Failure> {
    let op = by_cli("agent export").ok_or_else(|| Failure::new("internal", "no export operation", ""))?;
    let req = request::encode_request(&meta(agent, Render::Text), input);
    let mut broken: Option<String> = None;
    let mut chunks = 0u64;
    let reply = client::call_stream(r, &s.cred.as_who(), &op.path(), &req, &mut |item: &[u8]| {
        if broken.is_some() {
            return;
        }
        match v1::ExportChunk::decode(item) {
            Ok(c) => {
                chunks += 1;
                if let Err(e) = sink.write_all(&c.data) {
                    broken = Some(e.to_string());
                }
            }
            Err(e) => broken = Some(e.to_string()),
        }
    })
    .map_err(call_failure)?;
    let _ = env;
    if let Some(e) = broken {
        return Err(Failure::new("internal", format!("writing the export: {e}"), ""));
    }
    if reply.ok() && chunks == 0 {
        return Err(Failure::new("unavailable", "the server sent no export", ""));
    }
    Ok(reply)
}

/// `agent export <agent_id> [--out FILE] [--episodes] [--vectors]`.
pub fn export(env: &Env, io: &mut Io, op: &'static Op, args: &[String]) -> i32 {
    let mut parsed = match request::parse(Some(op), 2, args) {
        Ok(p) => p,
        Err(request::Usage(m)) => return usage_error(io, &m),
    };
    with_env_defaults(env, &mut parsed.globals);
    let g = parsed.globals.clone();
    let session = match session::admin_session(env, &g) {
        Ok(s) => s,
        Err(f) => return print_failure(io, g.json, &f),
    };
    let r = Route {
        timeout: LONG,
        ..route(env, &session, &g)
    };
    let agent = session.agent_id.clone();
    let res = match &g.out {
        Some(path) => match private_file(std::path::Path::new(path)) {
            Ok(mut f) => stream_export(env, &session, &r, &agent, &parsed.input, &mut f),
            Err(e) => return print_failure(io, g.json, &Failure::new("invalid_input", format!("{path}: {e}"), "")),
        },
        None => stream_export(env, &session, &r, &agent, &parsed.input, &mut *io.out),
    };
    match res {
        Ok(reply) if g.out.is_none() && reply.ok() => {
            // The stream is on standard output: the status goes to standard error.
            io.warn(&String::from_utf8_lossy(&reply.result.rendered));
            0
        }
        Ok(reply) => print_result(io, g.json, &reply),
        Err(f) => print_failure(io, g.json, &f),
    }
}

// ---- upload -------------------------------------------------------------------------------------

fn chunk_request(upload: Option<&str>, offset: u64, data: &[u8], last: bool) -> Vec<u8> {
    let input = v1::AgentUploadInput {
        upload: upload.map(str::to_string),
        offset,
        data: data.to_vec(),
        last,
    };
    request::encode_request(&meta("", Render::None), &input.encode_to_vec())
}

/// How much of the upload the server holds (a chunk with no data).
fn probe(r: &Route, who: &client::Who, method: &str, upload: &str) -> Result<u64, Failure> {
    let reply = client::call(r, who, method, &chunk_request(Some(upload), 0, &[], false), None).map_err(call_failure)?;
    Ok(data_of::<v1::AgentUploadOutput>(&reply.result)?.received)
}

/// Sends `file` from `offset` on one connection; the upload id and what the server holds at the end.
fn send_from(
    r: &Route,
    who: &client::Who,
    method: &str,
    file: &mut File,
    size: u64,
    mut upload: Option<String>,
    offset: u64,
) -> (Option<String>, Result<u64, CallError>, Option<Failure>) {
    use std::io::{Seek, SeekFrom};
    let mut at = offset;
    let mut failure: Option<Failure> = None;
    let mut received = offset;
    let mut buf = vec![0u8; CHUNK];
    let mut read_chunk = |file: &mut File, at: u64| -> std::io::Result<(Vec<u8>, bool)> {
        file.seek(SeekFrom::Start(at))?;
        let want = ((size - at) as usize).min(CHUNK);
        file.read_exact(&mut buf[..want])?;
        Ok((buf[..want].to_vec(), at + want as u64 >= size))
    };
    let first = match read_chunk(file, at) {
        Ok(c) => c,
        Err(e) => {
            return (
                upload,
                Ok(received),
                Some(Failure::new("internal", format!("reading the file: {e}"), "")),
            )
        }
    };
    let first_req = chunk_request(upload.as_deref(), at, &first.0, first.1);
    at += first.0.len() as u64;
    let mut finished = first.1;
    let result = client::call_chain(r, who, (method, &first_req), &mut |res: &v1::Result| {
        match data_of::<v1::AgentUploadOutput>(res) {
            Ok(o) => {
                upload = Some(o.upload.clone());
                received = o.received;
            }
            Err(f) => {
                failure = Some(f);
                return None;
            }
        }
        if finished {
            return None;
        }
        match read_chunk(file, at) {
            Ok((data, last)) => {
                let req = chunk_request(upload.as_deref(), at, &data, last);
                at += data.len() as u64;
                finished = last;
                Some((method.to_string(), req))
            }
            Err(e) => {
                failure = Some(Failure::new("internal", format!("reading the file: {e}"), ""));
                None
            }
        }
    });
    match result {
        Ok(reply) => (upload, Ok(received), failure.or_else(|| result_failure(&reply.result))),
        Err(e) => (upload, Err(e), failure),
    }
}

/// Uploads a file, resuming after a broken connection by asking the server what it holds.
pub(crate) fn upload_file(r: &Route, who: &client::Who, path: &std::path::Path, resume: Option<String>) -> Result<(String, u64), Failure> {
    let method = by_cli("agent upload").map(Op::path).unwrap_or_default();
    let mut file = File::open(path).map_err(|e| Failure::new("invalid_input", format!("{}: {e}", path.display()), ""))?;
    let size = file.metadata().map_err(|e| Failure::new("invalid_input", e.to_string(), ""))?.len();
    let mut upload = resume;
    let mut offset = 0;
    if let Some(id) = &upload {
        offset = probe(r, who, &method, id)?.min(size);
    }
    let mut last_error: Option<Failure> = None;
    for _ in 0..TRIES {
        let (id, res, failure) = send_from(r, who, &method, &mut file, size, upload.clone(), offset);
        upload = id.or(upload);
        if let Some(f) = failure {
            return Err(f);
        }
        match res {
            Ok(received) if received >= size => return Ok((upload.unwrap_or_default(), received)),
            Ok(_) => {
                return Err(Failure::new(
                    "unavailable",
                    "the upload stopped before its end",
                    "run it again with --upload <id>",
                ))
            }
            Err(e @ CallError::Offline(_)) => {
                last_error = Some(call_failure(e));
                // Ask what arrived, and go on from there.
                let Some(id) = &upload else { break };
                offset = probe(r, who, &method, id)?.min(size);
            }
            Err(e) => return Err(call_failure(e)),
        }
    }
    Err(last_error.unwrap_or_else(|| Failure::new("unavailable", "the upload failed", "")))
}

/// `agent upload <file> [--upload ID]`.
pub fn upload(env: &Env, io: &mut Io, op: &'static Op, args: &[String]) -> i32 {
    let mut parsed = match request::parse(Some(op), 2, args) {
        Ok(p) => p,
        Err(request::Usage(m)) => return usage_error(io, &m),
    };
    with_env_defaults(env, &mut parsed.globals);
    let g = parsed.globals.clone();
    let Some(file) = parsed.positionals.first().cloned() else {
        return usage_error(io, "agent upload takes the file to upload");
    };
    let resume = v1::AgentUploadInput::decode(parsed.input.as_slice()).ok().and_then(|i| i.upload);
    let session = match session::admin_session(env, &g) {
        Ok(s) => s,
        Err(f) => return print_failure(io, g.json, &f),
    };
    let r = Route {
        timeout: LONG,
        ..route(env, &session, &g)
    };
    match upload_file(&r, &session.cred.as_who(), std::path::Path::new(&file), resume) {
        Ok((id, received)) => {
            if g.json {
                io.say(&format!("{{\"ok\":true,\"upload\":{},\"received\":{received}}}\n", quote(&id)));
            } else {
                io.say(&format!("ok {id} received {received} (complete)\n"));
            }
            0
        }
        Err(f) => print_failure(io, g.json, &f),
    }
}
