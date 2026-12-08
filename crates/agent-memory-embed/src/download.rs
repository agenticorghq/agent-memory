//! Download on demand (server and CLI §9.3, feature `download`): the manifest pinned in the binary,
//! streaming downloads with range resumes, size and blake3 checked while streaming (an overrun is
//! refused at once), the verified files installed atomically through [`ModelCache::promote`].
//! A mirror needs no trust: every byte is checked against the pinned hashes, and one that serves
//! other bytes is refused and the next mirror is tried.
//!
//! HTTP is blocking `ureq` with rustls and the bundled web roots, through the standard proxy
//! variables. HTTPS only, except to a loopback address (the test fixture server). This is the only
//! network access the server makes on its own; with `download = "manual"` nothing here runs.
//!
//! The light CLI never links this crate (its closure test stays).

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use ureq::tls::{Certificate, PemItem, RootCerts, TlsConfig};

use crate::cache::{cache_id, ModelCache};
use crate::manifest::{Manifest, ModelFile};

/// The upstream the default mirror points at; the file URL is `<mirror>/<repo>/resolve/<revision>/<file>`.
pub const DEFAULT_MIRROR: &str = "https://huggingface.co";

/// The environment variable overriding `embedding.mirrors` (one base URL, or several separated by
/// commas).
pub const MIRROR_ENV: &str = "AGENT_MEMORY_MODEL_MIRROR";

/// How to fetch.
#[derive(Debug, Clone)]
pub struct Options {
    /// Base URLs tried in order for every file.
    pub mirrors: Vec<String>,
    /// Retry backoff: from `.0` doubling up to `.1` (server and CLI §9.3: 5 s to 10 minutes).
    pub backoff: (Duration, Duration),
    /// Whole attempts (every mirror tried) before giving up; `None` retries until cancelled (the
    /// server's loader keeps trying, degraded).
    pub max_attempts: Option<u32>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            mirrors: mirrors_from_env().unwrap_or_else(|| vec![DEFAULT_MIRROR.into()]),
            backoff: (Duration::from_secs(5), Duration::from_secs(600)),
            max_attempts: None,
        }
    }
}

/// `AGENT_MEMORY_MODEL_MIRROR`, if set and not empty.
pub fn mirrors_from_env() -> Option<Vec<String>> {
    let v = std::env::var(MIRROR_ENV).ok()?;
    let list: Vec<String> = v
        .split(',')
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .collect();
    (!list.is_empty()).then_some(list)
}

/// Progress of a download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub done: u64,
    pub total: u64,
    pub file: &'static str,
    /// The latest failure being retried, if any.
    pub retrying: Option<String>,
}

#[derive(Debug)]
pub enum DownloadError {
    /// Cancelled by the caller.
    Cancelled,
    /// Gave up after `max_attempts`; the last reason.
    GaveUp(String),
    /// A mirror URL that is not HTTPS (and not loopback).
    BadMirror(String),
    Cache(crate::cache::CacheError),
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadError::Cancelled => write!(f, "the download was cancelled"),
            DownloadError::GaveUp(why) => write!(f, "the model download failed: {why}"),
            DownloadError::BadMirror(m) => write!(f, "mirror {m}: only https is allowed"),
            DownloadError::Cache(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for DownloadError {}

/// Why one fetch of one file from one mirror failed.
#[derive(Debug)]
enum FetchError {
    /// Network or HTTP failure: the partial file is kept for a resume.
    Transient(String),
    /// The bytes are wrong (overrun, size, hash): the partial file is deleted.
    Refused(String),
}

fn loopback(url: &str) -> bool {
    let rest = url.strip_prefix("http://").unwrap_or("");
    let host = rest.split('/').next().unwrap_or("");
    host.starts_with("127.0.0.1") || host.starts_with("localhost") || host.starts_with("[::1]")
}

fn check_mirror(m: &str) -> Result<(), DownloadError> {
    if m.starts_with("https://") || loopback(m) {
        Ok(())
    } else {
        Err(DownloadError::BadMirror(m.to_string()))
    }
}

/// Extra trust anchors from the environment (`SSL_CERT_FILE`, as curl reads it): a TLS-inspecting
/// proxy's CA is added to the bundled web roots, never replaces verification.
fn extra_roots() -> Vec<Certificate<'static>> {
    let Some(path) = std::env::var_os("SSL_CERT_FILE") else {
        return vec![];
    };
    let Ok(pem) = fs::read(path) else { return vec![] };
    ureq::tls::parse_pem(&pem)
        .filter_map(Result::ok)
        .filter_map(|i| match i {
            PemItem::Certificate(c) => Some(c),
            _ => None,
        })
        .collect()
}

/// Network attempts this process made (a connection to a mirror started): `download = "manual"`
/// must leave it at zero.
pub static CONNECTION_ATTEMPTS: AtomicU64 = AtomicU64::new(0);

fn agent() -> ureq::Agent {
    let mut tls = TlsConfig::builder();
    let extra = extra_roots();
    if !extra.is_empty() {
        tls = tls.root_certs(RootCerts::new_with_certs(&extra));
    }
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .timeout_recv_body(Some(Duration::from_secs(3600)))
        .tls_config(tls.build())
        .build();
    ureq::Agent::new_with_config(config)
}

fn url_for(mirror: &str, m: &Manifest, f: &ModelFile) -> String {
    format!("{}/{}/resolve/{}/{}", mirror.trim_end_matches('/'), m.repo, m.revision, f.name)
}

/// Hash of the bytes already in `path` (a partial file being resumed).
fn hash_existing(path: &Path) -> std::io::Result<(blake3::Hasher, u64)> {
    let mut h = blake3::Hasher::new();
    let mut f = File::open(path)?;
    let mut buf = vec![0u8; 1 << 20];
    let mut n = 0u64;
    loop {
        let k = f.read(&mut buf)?;
        if k == 0 {
            break;
        }
        h.update(&buf[..k]);
        n += k as u64;
    }
    Ok((h, n))
}

/// One file from one mirror into `<partial>/<name>`: resumes `<name>.part` by a range request.
fn fetch_file(
    agent: &ureq::Agent,
    url: &str,
    f: &ModelFile,
    partial: &Path,
    cancel: &AtomicBool,
    on_bytes: &mut dyn FnMut(u64),
) -> Result<(), FetchError> {
    let part = partial.join(format!("{}.part", f.name));
    let fin = partial.join(f.name);
    let transient = |e: std::io::Error| FetchError::Transient(format!("{}: {}", f.name, e.kind()));
    let (mut hasher, mut have) = match hash_existing(&part) {
        Ok(x) => x,
        Err(_) => (blake3::Hasher::new(), 0),
    };
    if have > f.size {
        let _ = fs::remove_file(&part);
        hasher = blake3::Hasher::new();
        have = 0;
    }
    if have == f.size {
        // Complete from an earlier run: check it below without a request.
        return finish_file(f, &part, &fin, hasher);
    }
    CONNECTION_ATTEMPTS.fetch_add(1, Ordering::SeqCst);
    let mut req = agent.get(url);
    if have > 0 {
        req = req.header("Range", format!("bytes={have}-"));
    }
    let mut resp = req.call().map_err(|e| FetchError::Transient(format!("{}: {e}", f.name)))?;
    let status = resp.status().as_u16();
    match status {
        200 => {
            // The server ignored the range (or there was none): start over.
            if have > 0 {
                hasher = blake3::Hasher::new();
                have = 0;
            }
        }
        206 => {
            let start = resp
                .headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("bytes "))
                .and_then(|v| v.split('-').next())
                .and_then(|v| v.trim().parse::<u64>().ok());
            if start != Some(have) {
                let _ = fs::remove_file(&part);
                return Err(FetchError::Refused(format!("{}: a range answer from the wrong offset", f.name)));
            }
        }
        416 => {
            let _ = fs::remove_file(&part);
            return Err(FetchError::Transient(format!("{}: range not satisfiable, starting over", f.name)));
        }
        s => return Err(FetchError::Transient(format!("{}: HTTP {s}", f.name))),
    }
    let mut out = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(have == 0)
        .append(have > 0)
        .open(&part)
        .map_err(transient)?;
    let mut body = resp.body_mut().as_reader();
    let mut buf = vec![0u8; 256 << 10];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(FetchError::Transient("cancelled".into()));
        }
        let n = match body.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                let _ = out.flush();
                return Err(transient(e));
            }
        };
        have += n as u64;
        if have > f.size {
            // An overrun is refused at once: nothing past the pinned size is ever written.
            drop(out);
            let _ = fs::remove_file(&part);
            return Err(FetchError::Refused(format!(
                "{}: the mirror sent more than {} bytes",
                f.name, f.size
            )));
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(transient)?;
        on_bytes(n as u64);
    }
    drop(out);
    if have != f.size {
        // A connection cut short: keep what arrived for the resume.
        return Err(FetchError::Transient(format!(
            "{}: the connection ended at {have} of {} bytes",
            f.name, f.size
        )));
    }
    finish_file(f, &part, &fin, hasher)
}

fn finish_file(f: &ModelFile, part: &Path, fin: &Path, hasher: blake3::Hasher) -> Result<(), FetchError> {
    if hasher.finalize().to_hex().as_str() != f.blake3 {
        let _ = fs::remove_file(part);
        return Err(FetchError::Refused(format!("{}: blake3 does not match the manifest", f.name)));
    }
    fs::rename(part, fin).map_err(|e| FetchError::Transient(format!("{}: {}", f.name, e.kind())))
}

/// Downloads the model into the cache and returns its directory. Resumes what an earlier run left
/// in the partial directory; `progress` is called as bytes arrive and on failures; `cancel` stops it.
pub fn download(
    m: &Manifest,
    cache: &ModelCache,
    opts: &Options,
    progress: &mut dyn FnMut(&Progress),
    cancel: &AtomicBool,
) -> Result<std::path::PathBuf, DownloadError> {
    for mirror in &opts.mirrors {
        check_mirror(mirror)?;
    }
    if cache.is_installed(m) {
        return Ok(cache.dir_for(m));
    }
    let partial = cache.partial_dir_for(m);
    fs::create_dir_all(&partial)
        .map_err(|e| DownloadError::Cache(crate::cache::CacheError::Io(format!("partial directory: {}", e.kind()))))?;
    let total: u64 = m.files.iter().map(|f| f.size).sum();
    let agent = agent();
    let mut wait = opts.backoff.0;
    let mut attempt = 0u32;
    let mut last = String::from("no mirror");
    loop {
        attempt += 1;
        // Bytes already on disk (finished files and `.part` files).
        let mut done = cache.partial_bytes(m);
        progress(&Progress {
            done,
            total,
            file: "",
            retrying: (attempt > 1).then(|| last.clone()),
        });
        let mut all = true;
        for f in m.files {
            if cancel.load(Ordering::Relaxed) {
                return Err(DownloadError::Cancelled);
            }
            if fs::metadata(partial.join(f.name)).is_ok_and(|x| x.len() == f.size) {
                continue;
            }
            let mut got = false;
            for mirror in &opts.mirrors {
                let url = url_for(mirror, m, f);
                let before = fs::metadata(partial.join(format!("{}.part", f.name))).map(|x| x.len()).unwrap_or(0);
                let mut this = 0u64;
                let r = fetch_file(&agent, &url, f, &partial, cancel, &mut |n| {
                    this += n;
                    done += n;
                    progress(&Progress {
                        done,
                        total,
                        file: f.name,
                        retrying: None,
                    });
                });
                match r {
                    Ok(()) => {
                        got = true;
                        break;
                    }
                    Err(FetchError::Transient(why)) => {
                        last = why;
                        // What this attempt wrote is kept; resume from there next time.
                        let _ = before;
                    }
                    Err(FetchError::Refused(why)) => {
                        last = why;
                        // The bytes were rejected and deleted: take them out of the progress.
                        done = done.saturating_sub(this + before);
                    }
                }
                if cancel.load(Ordering::Relaxed) {
                    return Err(DownloadError::Cancelled);
                }
            }
            if !got {
                all = false;
                break;
            }
        }
        if all {
            return cache.promote(m).map_err(DownloadError::Cache);
        }
        progress(&Progress {
            done: cache.partial_bytes(m),
            total,
            file: "",
            retrying: Some(last.clone()),
        });
        if opts.max_attempts.is_some_and(|n| attempt >= n) {
            return Err(DownloadError::GaveUp(last));
        }
        // Back off in short steps so a cancel is noticed.
        let mut left = wait;
        while !left.is_zero() {
            if cancel.load(Ordering::Relaxed) {
                return Err(DownloadError::Cancelled);
            }
            let step = left.min(Duration::from_millis(50));
            std::thread::sleep(step);
            left -= step;
        }
        wait = (wait * 2).min(opts.backoff.1);
    }
}

/// The cache id of the model a download fills (for status lines).
pub fn target_id(m: &Manifest) -> &'static str {
    cache_id(m)
}
