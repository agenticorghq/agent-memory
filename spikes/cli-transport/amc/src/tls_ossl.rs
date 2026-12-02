//! AMP frame over TCP + TLS 1.3 with OpenSSL (V2-ossl). Exists because OpenSSL can save a
//! TLS 1.3 session to a file (`i2d_SSL_SESSION`) so the next process resumes; rustls cannot.
//!
//! `AGENT_MEMORY_TLS_RESUME` = `off` (full handshake), `on` (resume from the cache file) or
//! `0rtt` (resume, and send idempotent reads as 0-RTT early data). The cache file holds the
//! resumption secret: it is written `0600` and replaced atomically.

use crate::{cli::Trace, frame, pb};
use foreign_types::ForeignTypeRef;
use openssl::hash::MessageDigest;
use openssl::ssl::{Ssl, SslContext, SslContextBuilder, SslMethod, SslSession, SslSessionCacheMode, SslStream, SslVerifyMode, SslVersion};
use std::io::{self, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};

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

/// TLS 1.3 only; the pinned leaf replaces CA and name checks (no default verify paths are
/// loaded); new session tickets are saved to `cache`.
pub fn context(pin: [u8; 32], cache: Option<PathBuf>) -> io::Result<SslContext> {
    let mut b = SslContextBuilder::new(SslMethod::tls_client()).map_err(io::Error::other)?;
    b.set_min_proto_version(Some(SslVersion::TLS1_3)).map_err(io::Error::other)?;
    b.set_verify_callback(SslVerifyMode::PEER, move |_preverified, ctx| {
        // Called per certificate; the decision is the leaf's (depth 0) fingerprint.
        ctx.error_depth() > 0 || ctx.current_cert().and_then(|c| c.digest(MessageDigest::sha256()).ok()).is_some_and(|d| *d == pin)
    });
    if let Some(path) = cache {
        b.set_session_cache_mode(SslSessionCacheMode::CLIENT | SslSessionCacheMode::NO_INTERNAL);
        b.set_new_session_callback(move |_ssl, session| {
            if let Ok(der) = session.to_der() {
                let _ = save_private(&path, &der);
            }
        });
    }
    Ok(b.build())
}

fn save_private(path: &Path, data: &[u8]) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    f.write_all(data)?;
    std::fs::rename(tmp, path)
}

pub struct Outcome {
    pub result: pb::Result,
    pub resumed: bool,
    pub early_accepted: bool,
}

pub fn call(ctx: &SslContext, addr: &str, name: &str, request: &[u8], resume: Resume, cache: &Path, early_ok: bool, t: &mut Trace) -> io::Result<Outcome> {
    let tcp = TcpStream::connect(addr)?;
    tcp.set_nodelay(true)?;
    t.mark("connect");
    let mut ssl = Ssl::new(ctx).map_err(io::Error::other)?;
    ssl.set_hostname(name).map_err(io::Error::other)?;
    let mut early = false;
    if resume != Resume::Off {
        // A ticket is single use on the stub server: whoever loses a race does a full handshake.
        if let Some(s) = std::fs::read(cache).ok().and_then(|d| SslSession::from_der(&d).ok()) {
            early = resume == Resume::ZeroRtt && early_ok && s.max_early_data() as usize >= request.len();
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
    Ok(Outcome { result, resumed, early_accepted })
}
