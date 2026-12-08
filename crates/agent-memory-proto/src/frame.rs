//! The AMP frame codec (protocol §3, §4, §10; server and CLI §4.2): the connection preface, the
//! length-prefixed `Frame`, an incremental reader over any byte stream, and the connection rules
//! G2 to G5 as one validator ([`ClientSequence`]) that the server enforces and the tests fuzz.
//!
//! ```text
//! connection := preface frame*
//! preface    := "AMP" 0x01                          client to server, once
//! frame      := length:u32 BE (1 ..= 4 MiB) ‖ Frame (protobuf, `length` bytes)
//! ```
//!
//! The codec never allocates more than `length` bytes after checking the 4 MiB cap, and never
//! panics on malformed input.

use std::io::{self, Read};

use prost::Message;

use crate::v1::frame::Body;
use crate::v1::Frame;

/// The connection preface: `AMP` and the frame format byte.
pub const PREFACE: [u8; 4] = *b"AMP\x01";
/// The ASCII magic of the preface.
pub const MAGIC: [u8; 3] = *b"AMP";
/// The frame format this codec speaks.
pub const FORMAT: u8 = 1;
/// The largest frame (`length` field), 4 MiB.
pub const MAX_FRAME: usize = 4 << 20;
/// Calls in flight per connection; beyond it the server stops reading (back-pressure).
pub const MAX_IN_FLIGHT: usize = 64;
/// No preface within this long after accept: a silent close (protocol §3.1).
pub const PREFACE_TIMEOUT_MS: u64 = 2_000;
/// The CLI waits this long for `HelloOk` before treating the server as offline (server and CLI §7).
pub const HELLO_WAIT_MS: u64 = 2_000;
/// A connection with no call in flight for this long gets `GoAway{"idle"}` (G8).
pub const IDLE_MS: u64 = 300_000;
/// Graceful shutdown lets in-flight calls finish for this long (server and CLI §6.3).
pub const DRAIN_MS: u64 = 5_000;
/// TCP keepalive idle time on TLS connections (G8).
pub const KEEPALIVE_IDLE_S: u32 = 60;

/// What the first bytes of a connection are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preface {
    /// `AMP` and format 1.
    Complete,
    /// A correct prefix so far; more bytes are needed.
    Incomplete,
    /// Not an AMP client: close without a word.
    BadMagic,
    /// `AMP` with another format byte: answer a format-1 `GoAway` and close.
    UnsupportedFormat(u8),
}

/// Classifies the bytes read so far (byte by byte arrival is fine).
pub fn check_preface(buf: &[u8]) -> Preface {
    for (i, m) in MAGIC.iter().enumerate() {
        match buf.get(i) {
            None => return Preface::Incomplete,
            Some(b) if b != m => return Preface::BadMagic,
            Some(_) => {}
        }
    }
    match buf.get(3) {
        None => Preface::Incomplete,
        Some(&FORMAT) => Preface::Complete,
        Some(&other) => Preface::UnsupportedFormat(other),
    }
}

/// A frame that cannot be part of a conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    /// `length` is 0 or over 4 MiB.
    Length(u32),
    /// The bytes are not a `Frame`.
    Decode,
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FrameError::Length(n) => write!(f, "frame length {n} is outside 1..={MAX_FRAME}"),
            FrameError::Decode => f.write_str("the frame does not decode"),
        }
    }
}

impl std::error::Error for FrameError {}

/// Appends one length-prefixed frame to `buf`.
pub fn put(buf: &mut Vec<u8>, id: u64, body: Body) {
    let frame = Frame { id, body: Some(body) };
    let len = frame.encoded_len();
    buf.reserve(4 + len);
    buf.extend_from_slice(&(len as u32).to_be_bytes());
    frame.encode_raw(buf);
}

/// One encoded frame.
pub fn encode(id: u64, body: Body) -> Vec<u8> {
    let mut buf = Vec::new();
    put(&mut buf, id, body);
    buf
}

/// Splits one complete frame off the front of `buf`: `Ok(None)` when more bytes are needed.
/// Returns the frame and the bytes it used. A bad length is an error as soon as the four length
/// bytes are in, before any body byte arrives.
pub fn take(buf: &[u8]) -> Result<Option<(Frame, usize)>, FrameError> {
    let Some(head) = buf.get(..4) else { return Ok(None) };
    let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
    if len == 0 || len as usize > MAX_FRAME {
        return Err(FrameError::Length(len));
    }
    let end = 4 + len as usize;
    let Some(body) = buf.get(4..end) else { return Ok(None) };
    let frame = Frame::decode(body).map_err(|_| FrameError::Decode)?;
    Ok(Some((frame, end)))
}

/// Why reading a frame stopped.
#[derive(Debug)]
pub enum ReadError {
    /// The transport failed (a read timeout is `Io` with kind `WouldBlock` or `TimedOut`).
    Io(io::Error),
    /// A protocol error: `GoAway`, then close.
    Frame(FrameError),
    /// The peer closed in the middle of a frame.
    Truncated,
}

impl ReadError {
    /// A read timeout (the stream's read timeout expired), not a failure: the caller may retry.
    pub fn is_timeout(&self) -> bool {
        matches!(self, ReadError::Io(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut))
    }
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::Io(e) => write!(f, "{e}"),
            ReadError::Frame(e) => write!(f, "{e}"),
            ReadError::Truncated => f.write_str("the connection closed in the middle of a frame"),
        }
    }
}

impl std::error::Error for ReadError {}

/// An incremental frame reader over a byte stream. A read that times out leaves the buffered
/// bytes in place, so the caller may call [`Reader::next`] again.
pub struct Reader<R> {
    inner: R,
    buf: Vec<u8>,
    start: usize,
    eof: bool,
}

impl<R: Read> Reader<R> {
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            buf: Vec::with_capacity(4096),
            start: 0,
            eof: false,
        }
    }

    /// The stream, for timeouts and shutdown.
    pub fn get_ref(&self) -> &R {
        &self.inner
    }

    fn fill(&mut self) -> io::Result<usize> {
        if self.start > 0 && self.start == self.buf.len() {
            self.buf.clear();
            self.start = 0;
        } else if self.start > 64 * 1024 {
            self.buf.drain(..self.start);
            self.start = 0;
        }
        let mut chunk = [0u8; 16 * 1024];
        loop {
            match self.inner.read(&mut chunk) {
                Ok(0) => {
                    self.eof = true;
                    return Ok(0);
                }
                Ok(n) => {
                    self.buf.extend_from_slice(&chunk[..n]);
                    return Ok(n);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
    }

    /// Reads the preface. `Ok(Preface::Complete)` consumes it; `BadMagic` and `UnsupportedFormat`
    /// are returned as soon as they are certain (a client that sent three wrong bytes and waits
    /// is not kept waiting for a fourth).
    pub fn read_preface(&mut self) -> Result<Preface, ReadError> {
        loop {
            match check_preface(&self.buf[self.start..]) {
                Preface::Incomplete => {
                    if self.eof {
                        return Err(ReadError::Truncated);
                    }
                    self.fill().map_err(ReadError::Io)?;
                }
                Preface::Complete => {
                    self.start += 4;
                    return Ok(Preface::Complete);
                }
                other => return Ok(other),
            }
        }
    }

    /// The next frame; `Ok(None)` at a clean end of stream between frames.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Result<Option<Frame>, ReadError> {
        loop {
            match take(&self.buf[self.start..]).map_err(ReadError::Frame)? {
                Some((frame, used)) => {
                    self.start += used;
                    return Ok(Some(frame));
                }
                None if self.eof => {
                    return if self.buf.len() == self.start {
                        Ok(None)
                    } else {
                        Err(ReadError::Truncated)
                    };
                }
                None => {
                    self.fill().map_err(ReadError::Io)?;
                }
            }
        }
    }

    /// Bytes buffered and not yet consumed.
    pub fn buffered(&self) -> usize {
        self.buf.len() - self.start
    }
}

/// A protocol error: the server answers `GoAway{reason, last_call_id}` and closes (protocol §10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolError(pub String);

impl ProtocolError {
    /// The `GoAway.reason`: `protocol_error: <detail>`.
    pub fn reason(&self) -> String {
        format!("protocol_error: {}", self.0)
    }
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason())
    }
}

impl std::error::Error for ProtocolError {}

/// What a valid client frame is, once the connection rules passed it.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Hello(crate::v1::Hello),
    Auth(crate::v1::Auth),
    Call { id: u64, call: crate::v1::Call },
    Cancel { id: u64 },
}

/// The client-to-server connection rules (G2 to G5): the first frame is `Hello`, exactly once; a
/// server-only kind from the client, an empty frame, a call id of 0 or one not greater than the
/// previous call's, a connection frame with a non-zero id, are protocol errors. `last_call_id`
/// is the highest call id accepted, which `GoAway` reports.
#[derive(Debug, Default)]
pub struct ClientSequence {
    hello: bool,
    last_call: u64,
}

impl ClientSequence {
    pub fn new() -> Self {
        Self::default()
    }

    /// The highest call id accepted so far (0: none).
    pub fn last_call_id(&self) -> u64 {
        self.last_call
    }

    pub fn hello_seen(&self) -> bool {
        self.hello
    }

    /// Checks one frame from the client.
    pub fn accept(&mut self, frame: Frame) -> Result<Incoming, ProtocolError> {
        let err = |m: &str| Err(ProtocolError(m.to_string()));
        let Some(body) = frame.body else { return err("empty frame") };
        match body {
            Body::Hello(h) => {
                if self.hello {
                    return err("a second hello");
                }
                if frame.id != 0 {
                    return err("hello must have id 0");
                }
                self.hello = true;
                Ok(Incoming::Hello(h))
            }
            _ if !self.hello => err("the first frame must be hello"),
            Body::Auth(a) => {
                if frame.id != 0 {
                    return err("auth must have id 0");
                }
                Ok(Incoming::Auth(a))
            }
            Body::Call(call) => {
                if frame.id == 0 {
                    return err("a call id of 0");
                }
                if frame.id <= self.last_call {
                    return err("a call id that is not greater than the previous call's");
                }
                self.last_call = frame.id;
                Ok(Incoming::Call { id: frame.id, call })
            }
            Body::Cancel(_) => {
                if frame.id == 0 {
                    return err("a cancel of call 0");
                }
                Ok(Incoming::Cancel { id: frame.id })
            }
            Body::HelloOk(_) | Body::Result(_) | Body::Event(_) | Body::GoAway(_) => err("a server-only frame from the client"),
        }
    }
}

/// `GoAway` body.
pub fn go_away(reason: impl Into<String>, last_call_id: u64) -> Body {
    Body::GoAway(crate::v1::GoAway {
        reason: reason.into(),
        last_call_id,
    })
}

/// The `GoAway` a server sends for a right-magic preface with another format byte.
pub fn format_unsupported() -> Vec<u8> {
    encode(0, go_away(format!("format_unsupported: {FORMAT}"), 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v1::{Call, Cancel, Hello, HelloInput, HelloOk, Result as CallResult};

    fn hello() -> Body {
        Body::Hello(Hello {
            input: Some(HelloInput {
                client: "test".into(),
                protocol: vec![1],
            }),
            auth: None,
        })
    }

    fn call(method: &str) -> Body {
        Body::Call(Call {
            method: method.into(),
            request: vec![1, 2, 3],
            json_request: String::new(),
        })
    }

    #[test]
    fn preface_cases() {
        assert_eq!(check_preface(b""), Preface::Incomplete);
        assert_eq!(check_preface(b"AM"), Preface::Incomplete);
        assert_eq!(check_preface(b"AMP"), Preface::Incomplete);
        assert_eq!(check_preface(b"AMP\x01"), Preface::Complete);
        assert_eq!(check_preface(b"AMP\x01\x00\x00"), Preface::Complete);
        assert_eq!(check_preface(b"AMP\x02"), Preface::UnsupportedFormat(2));
        assert_eq!(check_preface(b"AMP\x00"), Preface::UnsupportedFormat(0));
        assert_eq!(check_preface(b"GET / HTTP/1.1"), Preface::BadMagic);
        assert_eq!(check_preface(b"AX"), Preface::BadMagic, "a wrong second byte is certain at once");
        assert_eq!(check_preface(&[0x16, 0x03, 0x01]), Preface::BadMagic, "a TLS hello on a plain port");
    }

    #[test]
    fn frames_round_trip_for_every_kind() {
        let bodies = vec![
            hello(),
            Body::HelloOk(HelloOk::default()),
            call("agentmemory.v1.AgentMemory/Remember"),
            Body::Result(CallResult {
                response: vec![9; 10],
                rendered: b"ok m-1\n".to_vec(),
                exit: 1,
                code: 0,
            }),
            Body::Event(crate::v1::Event { item: vec![1] }),
            Body::Cancel(Cancel {}),
            go_away("shutdown", 12),
            Body::Auth(crate::v1::Auth { key: None }),
        ];
        for (i, body) in bodies.into_iter().enumerate() {
            let bytes = encode(i as u64, body.clone());
            let (f, used) = take(&bytes).unwrap().unwrap();
            assert_eq!(used, bytes.len());
            assert_eq!(f.id, i as u64);
            assert_eq!(f.body, Some(body));
        }
    }

    #[test]
    fn a_split_frame_waits_for_more_bytes_and_a_bad_length_fails_at_once() {
        let bytes = encode(1, call("x"));
        for cut in 0..bytes.len() {
            assert_eq!(take(&bytes[..cut]).unwrap(), None, "cut at {cut}");
        }
        assert_eq!(take(&[0, 0, 0, 0]).unwrap_err(), FrameError::Length(0));
        assert_eq!(
            take(&[0, 0x40, 0, 1]).unwrap_err(),
            FrameError::Length(0x40_0001),
            "one byte over 4 MiB"
        );
        assert!(take(&[0, 0x40, 0, 0]).unwrap().is_none(), "exactly 4 MiB is allowed, body pending");
        assert_eq!(take(&[0xff, 0xff, 0xff, 0xff]).unwrap_err(), FrameError::Length(u32::MAX));
        // A valid length whose body is not a frame (a truncated field).
        assert_eq!(take(&[0, 0, 0, 2, 0x22, 0x05]).unwrap_err(), FrameError::Decode);
    }

    #[test]
    fn the_reader_assembles_frames_from_one_byte_reads() {
        struct OneByte<'a>(&'a [u8]);
        impl Read for OneByte<'_> {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                match self.0.split_first() {
                    Some((b, rest)) if !out.is_empty() => {
                        out[0] = *b;
                        self.0 = rest;
                        Ok(1)
                    }
                    _ => Ok(0),
                }
            }
        }
        let mut wire = PREFACE.to_vec();
        put(&mut wire, 0, hello());
        put(&mut wire, 1, call("a"));
        put(&mut wire, 2, call("b"));
        let mut r = Reader::new(OneByte(&wire));
        assert_eq!(r.read_preface().unwrap(), Preface::Complete);
        let mut ids = vec![];
        while let Some(f) = r.next().unwrap() {
            ids.push(f.id);
        }
        assert_eq!(ids, [0, 1, 2]);
    }

    #[test]
    fn the_reader_reports_truncation_bad_preface_and_oversize() {
        let mut wire = PREFACE.to_vec();
        let f = encode(1, call("abc"));
        wire.extend_from_slice(&f[..f.len() - 1]);
        let mut r = Reader::new(wire.as_slice());
        r.read_preface().unwrap();
        assert!(matches!(r.next(), Err(ReadError::Truncated)));
        let mut r = Reader::new(&b"GET /"[..]);
        assert_eq!(r.read_preface().unwrap(), Preface::BadMagic);
        let mut r = Reader::new(&b"AMP\x07rest"[..]);
        assert_eq!(r.read_preface().unwrap(), Preface::UnsupportedFormat(7));
        let mut r = Reader::new(&b"AM"[..]);
        assert!(matches!(r.read_preface(), Err(ReadError::Truncated)));
        let mut wire = PREFACE.to_vec();
        wire.extend_from_slice(&((MAX_FRAME as u32) + 1).to_be_bytes());
        let mut r = Reader::new(wire.as_slice());
        r.read_preface().unwrap();
        assert!(matches!(r.next(), Err(ReadError::Frame(FrameError::Length(_)))));
        let mut r = Reader::new(&b""[..]);
        assert!(matches!(r.read_preface(), Err(ReadError::Truncated)));
    }

    #[test]
    fn a_four_mib_frame_reads_whole() {
        let big = Body::Call(Call {
            method: "m".into(),
            request: vec![7; MAX_FRAME - 64],
            json_request: String::new(),
        });
        let bytes = encode(1, big.clone());
        assert!(bytes.len() - 4 <= MAX_FRAME);
        let mut r = Reader::new(bytes.as_slice());
        assert_eq!(r.next().unwrap().unwrap().body, Some(big));
        assert!(r.next().unwrap().is_none());
    }

    #[test]
    fn the_sequence_enforces_g2_to_g5() {
        let f = |id: u64, body: Body| Frame { id, body: Some(body) };
        let mut s = ClientSequence::new();
        assert!(s
            .accept(f(1, call("a")))
            .unwrap_err()
            .reason()
            .contains("first frame must be hello"));
        let mut s = ClientSequence::new();
        assert!(matches!(s.accept(f(0, hello())).unwrap(), Incoming::Hello(_)));
        assert!(s.accept(f(0, hello())).unwrap_err().reason().contains("second hello"));
        let mut s = ClientSequence::new();
        s.accept(f(0, hello())).unwrap();
        assert!(s.accept(f(0, call("a"))).is_err(), "call id 0");
        assert!(matches!(s.accept(f(1, call("a"))).unwrap(), Incoming::Call { id: 1, .. }));
        assert!(s.accept(f(1, call("a"))).is_err(), "a reused id");
        assert!(
            matches!(s.accept(f(5, call("a"))).unwrap(), Incoming::Call { id: 5, .. }),
            "gaps are fine"
        );
        assert!(s.accept(f(3, call("a"))).is_err(), "a lower id");
        assert_eq!(s.last_call_id(), 5);
        assert!(matches!(
            s.accept(f(5, Body::Cancel(Cancel {}))).unwrap(),
            Incoming::Cancel { id: 5 }
        ));
        for server_only in [
            Body::HelloOk(HelloOk::default()),
            Body::Result(CallResult::default()),
            Body::Event(crate::v1::Event::default()),
            go_away("x", 0),
        ] {
            assert!(s.accept(f(9, server_only)).is_err());
        }
        assert!(s.accept(Frame { id: 9, body: None }).is_err(), "an empty frame");
        assert!(
            s.accept(f(7, Body::Auth(crate::v1::Auth { key: None }))).is_err(),
            "auth with a call id"
        );
    }

    /// Deterministic noise: no input panics, and no input allocates beyond the 4 MiB cap.
    #[test]
    fn fuzz_never_panics() {
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let valid = encode(1, call("agentmemory.v1.AgentMemory/Recall"));
        for round in 0..3000 {
            let n = (next() % 96) as usize;
            let mut bytes: Vec<u8> = (0..n).map(|_| next() as u8).collect();
            if round % 3 == 0 {
                // A valid frame with a few flipped bits.
                bytes = valid.clone();
                for _ in 0..(1 + next() % 3) {
                    let i = (next() as usize) % bytes.len();
                    bytes[i] ^= 1 << (next() % 8);
                }
            }
            let _ = take(&bytes);
            let _ = check_preface(&bytes);
            let mut r = Reader::new(bytes.as_slice());
            let _ = r.read_preface();
            while let Ok(Some(_)) = r.next() {}
            let mut seq = ClientSequence::new();
            if let Ok(Some((f, _))) = take(&bytes) {
                let _ = seq.accept(f);
            }
        }
    }
}
