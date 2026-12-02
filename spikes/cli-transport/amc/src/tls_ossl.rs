//! AMP frame over TCP + TLS 1.3 with OpenSSL (V2-ossl). Exists because OpenSSL can save a
//! TLS 1.3 session to a file (`i2d_SSL_SESSION`) so the next process resumes; rustls cannot.
//!
//! `AGENT_MEMORY_TLS_RESUME` = `off` (full handshake), `on` (resume from the cache file) or
//! `0rtt` (resume, and send idempotent reads as 0-RTT early data).
//!
//! The cache file is a ticket pool (`[u16 length][DER session]...`, mode `0600`, `flock`ed):
//! tickets are single use (server anti-replay), so each process takes one. A 0-RTT call gets
//! its answer before the server can issue a new ticket (that needs the client Finished), so it
//! exits without one; the server sends several tickets per handshake and the client sends early
//! data only while a spare ticket remains. The last ticket is used for a 1-RTT resumption,
//! which receives fresh tickets before its answer.

use crate::{cli::Trace, frame, pb};
use foreign_types::ForeignTypeRef;
use openssl::hash::MessageDigest;
use openssl::ssl::{Ssl, SslContext, SslContextBuilder, SslMethod, SslSession, SslSessionCacheMode, SslStream, SslVerifyMode, SslVersion};
use std::io::{self, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

extern "C" {
    // libssl >= 1.1.1; not wrapped by openssl-sys 0.9.
    fn SSL_get_early_data_status(s: *const openssl_sys::SSL) -> std::ffi::c_int;
}
const SSL_EARLY_DATA_ACCEPTED: std::ffi::c_int = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Resume {
    Off,
    On,
    ZeroRtt,
}

impl Resume {
    pub fn from_env() -> Resume {
        match std::env::var("AGENT_MEMORY_TLS_RESUME").as_deref() {
            Ok("on") => Resume::On,
            Ok("0rtt") => Resume::ZeroRtt,
            _ => Resume::Off,
        }
    }
}

/// `$AGENT_MEMORY_TLS_CACHE`, else `$XDG_CACHE_HOME` (or `~/.cache`) `/agent-memory/tls-<name>.der`.
pub fn cache_path(name: &str) -> PathBuf {
    if let Some(p) = std::env::var_os("AGENT_MEMORY_TLS_CACHE") {
        return p.into();
    }
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("agent-memory").join(format!("tls-{name}.der"))
}

/// Tickets received during this call, appended to the pool once at the end.
pub type Fresh = Arc<Mutex<Vec<Vec<u8>>>>;

/// TLS 1.3 only; the pinned leaf replaces CA and name checks (no default verify paths are
/// loaded); with `save_tickets`, new session tickets are collected into `Fresh`.
pub fn context(pin: [u8; 32], save_tickets: bool) -> io::Result<(SslContext, Fresh)> {
    let mut b = SslContextBuilder::new(SslMethod::tls_client()).map_err(io::Error::other)?;
    b.set_min_proto_version(Some(SslVersion::TLS1_3)).map_err(io::Error::other)?;
    b.set_verify_callback(SslVerifyMode::PEER, move |_preverified, ctx| {
        // Called per certificate; the decision is the leaf's (depth 0) fingerprint.
        ctx.error_depth() > 0
            || ctx
                .current_cert()
                .and_then(|c| c.digest(MessageDigest::sha256()).ok())
                .is_some_and(|d| *d == pin)
    });
    let fresh = Fresh::default();
    if save_tickets {
        let f = fresh.clone();
        b.set_session_cache_mode(SslSessionCacheMode::CLIENT | SslSessionCacheMode::NO_INTERNAL);
        b.set_new_session_callback(move |_ssl, session| {
            if let Ok(der) = session.to_der() {
                f.lock().unwrap().push(der);
            }
        });
    }
    Ok((b.build(), fresh))
}

const POOL_MAX: usize = 8;

fn open_pool(path: &Path, append: bool) -> io::Result<std::fs::File> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    }
    let mut o = std::fs::OpenOptions::new();
    o.create(true).mode(0o600);
    if append {
        o.append(true)
    } else {
        o.read(true).write(true).truncate(false)
    };
    let f = o.open(path)?;
    f.lock()?; // released when the file closes
    Ok(f)
}

fn record(buf: &mut Vec<u8>, der: &[u8]) {
    buf.extend_from_slice(&(der.len() as u16).to_be_bytes());
    buf.extend_from_slice(der);
}

/// Take the newest ticket (and keep at most POOL_MAX); also return how many remain.
fn pool_take(path: &Path) -> Option<(SslSession, usize)> {
    use std::io::{Read, Seek};
    let mut f = open_pool(path, false).ok()?;
    let mut raw = Vec::new();
    f.read_to_end(&mut raw).ok()?;
    let mut pool = Vec::new();
    let mut rest = &raw[..];
    while rest.len() >= 2 {
        let n = u16::from_be_bytes([rest[0], rest[1]]) as usize;
        let Some(der) = rest.get(2..2 + n) else { break };
        pool.push(der);
        rest = &rest[2 + n..];
    }
    let der = pool.pop()?;
    let keep = &pool[pool.len().saturating_sub(POOL_MAX)..];
    let mut out = Vec::new();
    keep.iter().for_each(|d| record(&mut out, d));
    f.set_len(0).ok()?;
    f.rewind().ok()?;
    f.write_all(&out).ok()?;
    Some((SslSession::from_der(der).ok()?, keep.len()))
}

/// Append the tickets this call received, in one write.
fn pool_add(path: &Path, fresh: &Fresh) {
    let tickets = std::mem::take(&mut *fresh.lock().unwrap());
    if tickets.is_empty() {
        return;
    }
    let mut out = Vec::new();
    tickets.iter().for_each(|d| record(&mut out, d));
    if let Ok(mut f) = open_pool(path, true) {
        let _ = f.write_all(&out);
    }
}

pub struct Outcome {
    pub result: pb::Result,
    pub resumed: bool,
    pub early_accepted: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn call(
    ctx: &SslContext,
    fresh: &Fresh,
    addr: &str,
    name: &str,
    request: &[u8],
    resume: Resume,
    cache: &Path,
    early_ok: bool,
    t: &mut Trace,
) -> io::Result<Outcome> {
    let tcp = TcpStream::connect(addr)?;
    tcp.set_nodelay(true)?;
    t.mark("connect");
    let mut ssl = Ssl::new(ctx).map_err(io::Error::other)?;
    ssl.set_hostname(name).map_err(io::Error::other)?;
    let mut early = false;
    if resume != Resume::Off {
        if let Some((s, left)) = pool_take(cache) {
            early = resume == Resume::ZeroRtt && early_ok && left > 0 && s.max_early_data() as usize >= request.len();
            // SAFETY: the session was created by a context of the same method (TLS client).
            unsafe { ssl.set_session(&s) }.map_err(io::Error::other)?;
        }
    }
    ssl.set_connect_state();
    let mut s = SslStream::new(ssl, tcp).map_err(io::Error::other)?;
    let sent_early = early && s.write_early_data(request).is_ok_and(|n| n == request.len());
    s.do_handshake().map_err(io::Error::other)?;
    t.mark("handshake");
    // SAFETY: plain getter on a live SSL.
    let early_accepted = sent_early && unsafe { SSL_get_early_data_status(s.ssl().as_ptr()) } == SSL_EARLY_DATA_ACCEPTED;
    if !early_accepted {
        s.write_all(request)?;
    }
    let resumed = s.ssl().session_reused();
    let result = frame::client_reply(&mut s)?;
    t.mark("rr");
    if resume != Resume::Off {
        pool_add(cache, fresh);
        t.mark("save-tickets");
    }
    Ok(Outcome {
        result,
        resumed,
        early_accepted,
    })
}
