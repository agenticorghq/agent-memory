//! AMP frame (server and CLI §4.1): preface `AMP\x01`, then frames of
//! `length: u32 big-endian (1 .. 4 MiB) ‖ Frame (protobuf)`.

use crate::pb::{self, frame::Body};
use prost::Message;
use std::io::{self, Read, Write};

pub const PREFACE: [u8; 4] = *b"AMP\x01";
pub const MAX_FRAME: usize = 4 << 20;
pub const CLIENT: &str = concat!("agent-memory/", env!("CARGO_PKG_VERSION"), "-spike");

/// Append one length-prefixed frame to `buf`.
pub fn put(buf: &mut Vec<u8>, id: u64, body: Body) {
    let f = pb::Frame { id, body: Some(body) };
    buf.extend_from_slice(&(f.encoded_len() as u32).to_be_bytes());
    f.encode(buf).expect("Vec grows");
}

/// Split one complete frame off the front of `buf`: `Ok(None)` when more bytes are needed.
pub fn take(buf: &[u8]) -> io::Result<Option<(pb::Frame, usize)>> {
    let Some(len) = buf.get(..4) else { return Ok(None) };
    let len = u32::from_be_bytes(len.try_into().unwrap()) as usize;
    if len == 0 || len > MAX_FRAME {
        return Err(invalid("frame length"));
    }
    let Some(body) = buf.get(4..4 + len) else { return Ok(None) };
    let f = pb::Frame::decode(body).map_err(|_| invalid("frame decode"))?;
    Ok(Some((f, 4 + len)))
}

/// The whole client side of one CLI call, written with a single `write`:
/// preface, `Hello` (id 0) and `Call` (id 1). The call does not wait for `HelloOk`.
pub fn client_request(method: &str, request: Vec<u8>, session_token: String) -> Vec<u8> {
    let mut buf = Vec::with_capacity(request.len() + 160);
    buf.extend_from_slice(&PREFACE);
    let input = pb::HelloInput {
        client: CLIENT.into(),
        protocol: vec![1],
    };
    put(
        &mut buf,
        0,
        Body::Hello(pb::Hello {
            input: Some(input),
            session_token,
            host_token: String::new(),
        }),
    );
    let call = pb::Call {
        method: method.into(),
        request,
        json_request: String::new(),
        deadline_ms: 0,
    };
    put(&mut buf, 1, Body::Call(call));
    buf
}

/// Read `HelloOk` and the `Result` of call 1.
pub fn client_reply<R: Read>(r: &mut R) -> io::Result<pb::Result> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 8192];
    loop {
        while let Some((f, used)) = take(&buf)? {
            buf.drain(..used);
            match f.body {
                Some(Body::HelloOk(_)) => {}
                Some(Body::Result(res)) if f.id == 1 => return Ok(res),
                Some(Body::GoAway(g)) => return Err(io::Error::other(g.reason)),
                _ => return Err(invalid("unexpected frame")),
            }
        }
        match r.read(&mut chunk)? {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            n => buf.extend_from_slice(&chunk[..n]),
        }
    }
}

/// Write the request and read the reply over any byte stream (UDS, TCP).
pub fn call<S: Read + Write>(s: &mut S, request: &[u8]) -> io::Result<pb::Result> {
    s.write_all(request)?;
    client_reply(s)
}

pub fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}
