//! Opt-in standalone HTTPS / loopback-HTTP Streamable HTTP MCP listener for `agent-memoryd`.
//!
//! Runs on its own dedicated listener (off by default, completely decoupled from the AMP v1
//! socket), using blocking `std::net` + `rustls` (zero async runtime, zero new crates).
//! Plaintext HTTP (`tls = false`) is fail-closed limited to loopback (`127.0.0.1` / `::1`) for
//! reverse-proxy termination (Caddy, Tailscale Serve, nginx).

pub mod keys;
pub mod protocol;

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs1KeyDer, PrivatePkcs8KeyDer, PrivateSec1KeyDer};

use crate::admit::Admission;
use crate::gateway::Gateway;
use crate::identity::TlsKey;

use protocol::{authenticate, handle_jsonrpc, oauth_protected_resource_json, AuthOutcome, McpSessions, SessionErr};

/// Maximum HTTP request header section size (32 KiB).
const MAX_HEADER_BYTES: usize = 32 * 1024;
/// Maximum HTTP request body size (4 MiB, aligned with Streamable HTTP MCP clients).
pub const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(15);
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// Configuration for the standalone Streamable HTTP MCP listener.
#[derive(Debug, Clone)]
pub struct McpHttpConfig {
    pub listen: SocketAddr,
    /// Present direct TLS (`rustls`). Setting `false` is permitted ONLY on loopback addresses.
    pub tls: bool,
    /// Optional PEM certificate chain (e.g. `tailscale cert` / Let's Encrypt fullchain).
    pub tls_cert: Option<PathBuf>,
    /// Optional PEM private key matching `tls_cert`.
    pub tls_key: Option<PathBuf>,
    /// Explicit CORS / DNS-rebinding allowed `Origin` values (exact string match).
    pub allowed_origins: Vec<String>,
    /// Public HTTPS origin (e.g. `https://memory.example.com`) for RFC 9728 metadata.
    pub public_url: Option<String>,
    /// Optional OAuth 2.1 issuer URL for RFC 9728 `/.well-known/oauth-protected-resource`.
    pub oauth_issuer: Option<String>,
    /// Maximum concurrent TCP connections handled by the MCP HTTP listener.
    pub max_connections: usize,
}

impl McpHttpConfig {
    /// Parses `[mcp_http]` from `config.toml`; returns `Ok(None)` when `mcp_http.listen` is unset or `"off"`.
    pub fn from_file(file: &crate::config_file::FileConfig) -> Result<Option<Self>, String> {
        let Some(raw) = file.str("mcp_http.listen").map(str::trim).filter(|s| !s.is_empty() && *s != "off") else {
            return Ok(None);
        };
        let listen: SocketAddr = raw.parse().map_err(|_| format!("mcp_http.listen {raw:?}: expected host:port"))?;
        let cfg = Self {
            listen,
            tls: file.bool("mcp_http.tls").unwrap_or(true),
            tls_cert: file.path("mcp_http.tls_cert"),
            tls_key: file.path("mcp_http.tls_key"),
            allowed_origins: file.strs("mcp_http.allowed_origins").unwrap_or_default(),
            public_url: file.str("mcp_http.public_url").map(str::to_string),
            oauth_issuer: file.str("mcp_http.oauth_issuer").map(str::to_string),
            max_connections: file.int("mcp_http.max_connections").unwrap_or(128) as usize,
        };
        cfg.validate()?;
        Ok(Some(cfg))
    }

    /// Fail-closed validation: plaintext HTTP is strictly restricted to loopback binds.
    pub fn validate(&self) -> Result<(), String> {
        if !self.tls && !self.listen.ip().is_loopback() {
            return Err(format!(
                "mcp_http.tls = false is only permitted on loopback (127.0.0.1 or ::1), refused {}",
                self.listen
            ));
        }
        if self.tls_cert.is_some() != self.tls_key.is_some() {
            return Err("mcp_http.tls_cert and mcp_http.tls_key must be set together".into());
        }
        Ok(())
    }
}

/// Running Streamable HTTP MCP listener handle.
pub struct McpHttpListener {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl McpHttpListener {
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for McpHttpListener {
    fn drop(&mut self) {
        self.stop();
    }
}

struct SharedMcp {
    gateway: Arc<Gateway>,
    cfg: McpHttpConfig,
    keys: keys::McpKeyStore,
    sessions: McpSessions,
    tls: Option<Arc<rustls::ServerConfig>>,
    admission: Arc<Admission>,
}

/// Starts the standalone Streamable HTTP MCP listener.
pub fn start(gateway: Arc<Gateway>, cfg: McpHttpConfig, keys_path: PathBuf, fallback_key: &TlsKey) -> Result<McpHttpListener, String> {
    cfg.validate()?;
    let tls = if cfg.tls {
        Some(build_tls_config(cfg.tls_cert.as_deref(), cfg.tls_key.as_deref(), fallback_key)?)
    } else {
        None
    };
    let listener = TcpListener::bind(cfg.listen).map_err(|e| format!("cannot bind mcp_http {}: {e}", cfg.listen))?;
    let addr = listener.local_addr().map_err(|e| format!("mcp_http local_addr: {e}"))?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let max_conns = cfg.max_connections.max(1);
    let shared = Arc::new(SharedMcp {
        gateway,
        cfg,
        keys: keys::McpKeyStore::open(keys_path),
        sessions: McpSessions::default(),
        tls,
        admission: Admission::new(max_conns, max_conns.min(64)),
    });
    let thread = std::thread::Builder::new()
        .name("accept-mcp-http".into())
        .spawn(move || {
            for stream in listener.incoming() {
                if stop2.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let peer = stream.peer_addr().ok();
                let Some(permit) = shared.admission.admit(peer.map(|p| p.ip())) else {
                    continue;
                };
                let shared = shared.clone();
                let _ = std::thread::Builder::new().name("conn-mcp-http".into()).spawn(move || {
                    let _permit = permit;
                    handle_connection(shared, stream, peer);
                });
            }
        })
        .map_err(|e| format!("mcp_http accept thread: {e}"))?;
    Ok(McpHttpListener {
        addr,
        stop,
        thread: Some(thread),
    })
}

fn build_tls_config(cert_path: Option<&Path>, key_path: Option<&Path>, fallback: &TlsKey) -> Result<Arc<rustls::ServerConfig>, String> {
    let (certs, key) = match (cert_path, key_path) {
        (Some(cp), Some(kp)) => (load_pem_certs(cp)?, load_pem_key(kp)?),
        _ => (
            vec![CertificateDer::from(fallback.cert_der.clone())],
            PrivateKeyDer::from(PrivatePkcs8KeyDer::from(fallback.pkcs8.clone())),
        ),
    };
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("mcp_http TLS versions: {e}"))?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| format!("mcp_http TLS certificate/key: {e}"))?;
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(cfg))
}

fn load_pem_certs(path: &Path) -> Result<Vec<CertificateDer<'static>>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    let blocks = extract_pem_blocks(&text, "CERTIFICATE")?;
    if blocks.is_empty() {
        return Err(format!("{}: no CERTIFICATE PEM blocks found", path.display()));
    }
    Ok(blocks.into_iter().map(CertificateDer::from).collect())
}

fn load_pem_key(path: &Path) -> Result<PrivateKeyDer<'static>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    if let Some(der) = extract_pem_blocks(&text, "PRIVATE KEY")?.into_iter().next() {
        return Ok(PrivateKeyDer::from(PrivatePkcs8KeyDer::from(der)));
    }
    if let Some(der) = extract_pem_blocks(&text, "EC PRIVATE KEY")?.into_iter().next() {
        return Ok(PrivateKeyDer::from(PrivateSec1KeyDer::from(der)));
    }
    if let Some(der) = extract_pem_blocks(&text, "RSA PRIVATE KEY")?.into_iter().next() {
        return Ok(PrivateKeyDer::from(PrivatePkcs1KeyDer::from(der)));
    }
    Err(format!("{}: no supported PRIVATE KEY PEM block found", path.display()))
}

fn extract_pem_blocks(text: &str, label: &str) -> Result<Vec<Vec<u8>>, String> {
    let begin = format!("-----BEGIN {label}-----");
    let end = format!("-----END {label}-----");
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(s) = rest.find(&begin) {
        let after = &rest[s + begin.len()..];
        let Some(e) = after.find(&end) else {
            return Err(format!("unterminated PEM block {label}"));
        };
        let b64: String = after[..e].chars().filter(|c| !c.is_whitespace()).collect();
        let der = decode_base64(&b64)?;
        out.push(der);
        rest = &after[e + end.len()..];
    }
    Ok(out)
}

fn decode_base64(s: &str) -> Result<Vec<u8>, String> {
    let mut buf = Vec::with_capacity((s.len() * 3) / 4);
    let mut acc: u32 = 0;
    let mut bits: u8 = 0;
    for b in s.bytes() {
        if b == b'=' {
            break;
        }
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err("invalid base64 in PEM".into()),
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            buf.push(((acc >> bits) & 0xff) as u8);
        }
    }
    Ok(buf)
}

fn handle_connection(shared: Arc<SharedMcp>, mut tcp: TcpStream, peer: Option<SocketAddr>) {
    let _ = tcp.set_read_timeout(Some(READ_TIMEOUT));
    let _ = tcp.set_write_timeout(Some(WRITE_TIMEOUT));
    let _ = tcp.set_nodelay(true);
    let source = peer.map_or_else(|| "mcp-http".into(), |p| format!("mcp-http:{p}"));
    if let Some(tls_cfg) = &shared.tls {
        let Ok(mut conn) = rustls::ServerConnection::new(tls_cfg.clone()) else {
            return;
        };
        while conn.is_handshaking() {
            if conn.complete_io(&mut tcp).is_err() {
                return;
            }
        }
        {
            let mut tls_stream = rustls::Stream::new(&mut conn, &mut tcp);
            serve_http_once(&shared, &mut tls_stream, &source);
        }
        conn.send_close_notify();
        let _ = conn.complete_io(&mut tcp);
    } else {
        serve_http_once(&shared, &mut tcp, &source);
    }
}

struct HttpRequest {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl HttpRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

enum ParseErr {
    Eof,
    BadRequest(&'static str),
    TooLarge,
}

fn read_http_request<R: Read>(stream: R) -> Result<HttpRequest, ParseErr> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader.read_line(&mut line).map_err(|_| ParseErr::Eof)?;
    if n == 0 {
        return Err(ParseErr::Eof);
    }
    let mut header_bytes = n;
    let parts: Vec<&str> = line.trim_end_matches(['\r', '\n']).split_whitespace().collect();
    if parts.len() < 2 {
        return Err(ParseErr::BadRequest("malformed HTTP request line"));
    }
    let method = parts[0].to_string();
    let path = parts[1].split('?').next().unwrap_or(parts[1]).to_string();
    let mut headers = Vec::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).map_err(|_| ParseErr::BadRequest("header read error"))?;
        if n == 0 {
            return Err(ParseErr::BadRequest("unexpected EOF in headers"));
        }
        header_bytes += n;
        if header_bytes > MAX_HEADER_BYTES {
            return Err(ParseErr::BadRequest("headers too large"));
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        let Some((k, v)) = trimmed.split_once(':') else {
            return Err(ParseErr::BadRequest("malformed HTTP header"));
        };
        headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
    }

    let is_chunked = headers
        .iter()
        .any(|(k, v)| k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked"));
    let body = if is_chunked {
        read_chunked_body(&mut reader)?
    } else if let Some((_, raw_len)) = headers.iter().find(|(k, _)| k == "content-length") {
        let len: usize = raw_len.parse().map_err(|_| ParseErr::BadRequest("invalid Content-Length"))?;
        if len > MAX_BODY_BYTES {
            return Err(ParseErr::TooLarge);
        }
        let mut buf = vec![0u8; len];
        reader
            .read_exact(&mut buf)
            .map_err(|_| ParseErr::BadRequest("truncated HTTP body"))?;
        buf
    } else {
        Vec::new()
    };

    Ok(HttpRequest {
        method,
        path,
        headers,
        body,
    })
}

fn read_chunked_body<R: BufRead>(reader: &mut R) -> Result<Vec<u8>, ParseErr> {
    let mut out = Vec::new();
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|_| ParseErr::BadRequest("chunked read error"))?;
        if n == 0 {
            return Err(ParseErr::BadRequest("unexpected EOF in chunked body"));
        }
        let size_hex = line.trim().split(';').next().unwrap_or("");
        let size = usize::from_str_radix(size_hex, 16).map_err(|_| ParseErr::BadRequest("invalid chunk size"))?;
        if size == 0 {
            // Drain trailing CRLF / empty trailers.
            let _ = reader.read_line(&mut line);
            break;
        }
        if out.len().saturating_add(size) > MAX_BODY_BYTES {
            return Err(ParseErr::TooLarge);
        }
        let start = out.len();
        out.resize(start + size, 0);
        reader
            .read_exact(&mut out[start..])
            .map_err(|_| ParseErr::BadRequest("truncated chunk"))?;
        line.clear();
        let _ = reader.read_line(&mut line);
    }
    Ok(out)
}

fn origin_allowed(cfg: &McpHttpConfig, origin: Option<&str>) -> bool {
    let Some(origin) = origin.map(str::trim).filter(|o| !o.is_empty()) else {
        return true;
    };
    if cfg.allowed_origins.iter().any(|allowed| allowed == "*" || allowed == origin) {
        return true;
    }
    if cfg.listen.ip().is_loopback()
        && (origin.starts_with("http://127.0.0.1")
            || origin.starts_with("https://127.0.0.1")
            || origin.starts_with("http://localhost")
            || origin.starts_with("https://localhost")
            || origin.starts_with("http://[::1]")
            || origin.starts_with("https://[::1]"))
    {
        return true;
    }
    false
}

fn serve_http_once<S: Read + Write>(shared: &SharedMcp, stream: &mut S, source: &str) {
    let req = match read_http_request(&mut *stream) {
        Ok(r) => r,
        Err(ParseErr::Eof) => return,
        Err(ParseErr::TooLarge) => {
            let _ = write_response(
                stream,
                413,
                "Payload Too Large",
                &[("Content-Type", "application/json")],
                br#"{"error":"payload_too_large"}"#,
            );
            return;
        }
        Err(ParseErr::BadRequest(msg)) => {
            let body = serde_json::json!({"error": "bad_request", "message": msg}).to_string();
            let _ = write_response(stream, 400, "Bad Request", &[("Content-Type", "application/json")], body.as_bytes());
            return;
        }
    };

    let origin = req.header("origin").map(str::to_string);
    if !origin_allowed(&shared.cfg, origin.as_deref()) {
        let _ = write_response(
            stream,
            403,
            "Forbidden",
            &[("Content-Type", "application/json")],
            br#"{"error":"origin_not_allowed"}"#,
        );
        return;
    }

    let mut cors: Vec<(&str, String)> = Vec::new();
    if let Some(orig) = &origin {
        cors.push(("Access-Control-Allow-Origin", orig.clone()));
        cors.push(("Vary", "Origin".into()));
        cors.push(("Access-Control-Expose-Headers", "mcp-session-id, mcp-protocol-version".into()));
    }

    if req.method == "OPTIONS" {
        let mut hdrs = vec![
            ("Access-Control-Allow-Methods".to_string(), "POST, DELETE, OPTIONS".to_string()),
            (
                "Access-Control-Allow-Headers".to_string(),
                "Authorization, Content-Type, Accept, mcp-session-id, mcp-protocol-version".to_string(),
            ),
            ("Access-Control-Max-Age".to_string(), "600".to_string()),
        ];
        for (k, v) in cors {
            hdrs.push((k.to_string(), v));
        }
        let _ = write_response_owned(stream, 204, "No Content", &hdrs, b"");
        return;
    }

    if req.method == "GET" && req.path == "/healthz" {
        let _ = write_response(
            stream,
            200,
            "OK",
            &[("Content-Type", "application/json")],
            br#"{"ok":true,"protocol":"mcp-streamable-http"}"#,
        );
        return;
    }

    if req.method == "GET" && req.path == "/.well-known/oauth-protected-resource" {
        if let (Some(pub_url), Some(issuer)) = (&shared.cfg.public_url, &shared.cfg.oauth_issuer) {
            let doc = oauth_protected_resource_json(pub_url, issuer);
            let _ = write_response(stream, 200, "OK", &[("Content-Type", "application/json")], doc.as_bytes());
        } else {
            let _ = write_response(
                stream,
                404,
                "Not Found",
                &[("Content-Type", "application/json")],
                br#"{"error":"not_configured"}"#,
            );
        }
        return;
    }

    if req.path != "/mcp" {
        let _ = write_response(
            stream,
            404,
            "Not Found",
            &[("Content-Type", "application/json")],
            br#"{"error":"not_found"}"#,
        );
        return;
    }

    if req.method == "GET" {
        let _ = write_response(
            stream,
            405,
            "Method Not Allowed",
            &[("Allow", "POST, DELETE, OPTIONS"), ("Content-Type", "application/json")],
            br#"{"error":"method_not_allowed","message":"use POST /mcp for JSON-RPC requests or DELETE /mcp to close a session"}"#,
        );
        return;
    }

    // Authenticate Bearer token or revocable MCP API key for POST /mcp and DELETE /mcp.
    let auth = match authenticate(&shared.gateway, &shared.keys, req.header("authorization")) {
        AuthOutcome::Ok(a) => a,
        AuthOutcome::Unauthorized(msg) => {
            let www = match (&shared.cfg.public_url, &shared.cfg.oauth_issuer) {
                (Some(pub_url), Some(_)) => format!(
                    "Bearer realm=\"agent-memory\", resource_metadata=\"{}/.well-known/oauth-protected-resource\"",
                    pub_url.trim_end_matches('/')
                ),
                _ => "Bearer realm=\"agent-memory\"".to_string(),
            };
            let body = serde_json::json!({"error": "unauthorized", "message": msg}).to_string();
            let mut hdrs = vec![
                ("WWW-Authenticate".to_string(), www),
                ("Content-Type".to_string(), "application/json".to_string()),
            ];
            for (k, v) in cors {
                hdrs.push((k.to_string(), v));
            }
            let _ = write_response_owned(stream, 401, "Unauthorized", &hdrs, body.as_bytes());
            return;
        }
        AuthOutcome::Forbidden(msg) => {
            let body = serde_json::json!({"error": "forbidden", "message": msg}).to_string();
            let _ = write_response(stream, 403, "Forbidden", &[("Content-Type", "application/json")], body.as_bytes());
            return;
        }
    };

    if req.method == "DELETE" {
        let Some(sid) = req.header("mcp-session-id").map(str::trim).filter(|s| !s.is_empty()) else {
            let _ = write_response(
                stream,
                400,
                "Bad Request",
                &[("Content-Type", "application/json")],
                br#"{"error":"missing_session_id"}"#,
            );
            return;
        };
        match shared.sessions.delete(sid, &auth) {
            Ok(()) => {
                let _ = write_response(stream, 204, "No Content", &[], b"");
            }
            Err(SessionErr::NotFound) => {
                let _ = write_response(
                    stream,
                    404,
                    "Not Found",
                    &[("Content-Type", "application/json")],
                    br#"{"error":"session_not_found"}"#,
                );
            }
            Err(SessionErr::Forbidden) => {
                let _ = write_response(
                    stream,
                    403,
                    "Forbidden",
                    &[("Content-Type", "application/json")],
                    br#"{"error":"session_forbidden"}"#,
                );
            }
        }
        return;
    }

    if req.method != "POST" {
        let _ = write_response(stream, 405, "Method Not Allowed", &[("Allow", "POST, DELETE, OPTIONS")], b"");
        return;
    }

    let ctype = req.header("content-type").unwrap_or("").to_ascii_lowercase();
    if !ctype.starts_with("application/json") {
        let _ = write_response(
            stream,
            415,
            "Unsupported Media Type",
            &[("Content-Type", "application/json")],
            br#"{"error":"unsupported_media_type","message":"Content-Type must be application/json"}"#,
        );
        return;
    }

    let accept = req.header("accept").unwrap_or("application/json").to_ascii_lowercase();
    let wants_sse = accept.contains("text/event-stream") && !accept.contains("application/json") && !accept.contains("*/*");
    let hdr_sid = req.header("mcp-session-id");
    let hdr_ver = req.header("mcp-protocol-version");
    let outcome = handle_jsonrpc(&shared.gateway, &shared.sessions, &auth, source, hdr_sid, hdr_ver, &req.body);

    let mut hdrs: Vec<(String, String)> = vec![
        ("mcp-protocol-version".to_string(), outcome.protocol_version),
        ("Cache-Control".to_string(), "no-store".to_string()),
    ];
    if let Some(sid) = outcome.new_session_id {
        hdrs.push(("mcp-session-id".to_string(), sid));
    } else if let Some(sid) = hdr_sid.filter(|s| !s.is_empty()) {
        hdrs.push(("mcp-session-id".to_string(), sid.to_string()));
    }
    for (k, v) in cors {
        hdrs.push((k.to_string(), v));
    }

    let reason = status_reason(outcome.status);
    if let Some(json_body) = outcome.body {
        if wants_sse && outcome.status == 200 {
            hdrs.push(("Content-Type".to_string(), "text/event-stream".to_string()));
            let sse = format!("event: message\ndata: {json_body}\n\n");
            let _ = write_response_owned(stream, 200, "OK", &hdrs, sse.as_bytes());
        } else {
            hdrs.push(("Content-Type".to_string(), "application/json".to_string()));
            let _ = write_response_owned(stream, outcome.status, reason, &hdrs, json_body.as_bytes());
        }
    } else {
        let _ = write_response_owned(stream, outcome.status, reason, &hdrs, b"");
    }
}

fn status_reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        _ => "Error",
    }
}

fn write_response<W: Write>(w: &mut W, code: u16, reason: &str, headers: &[(&str, &str)], body: &[u8]) -> io::Result<()> {
    let owned: Vec<(String, String)> = headers.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect();
    write_response_owned(w, code, reason, &owned, body)
}

fn write_response_owned<W: Write>(w: &mut W, code: u16, reason: &str, headers: &[(String, String)], body: &[u8]) -> io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in headers {
        head.push_str(k);
        head.push_str(": ");
        head.push_str(v);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    w.write_all(head.as_bytes())?;
    if !body.is_empty() {
        w.write_all(body)?;
    }
    w.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_loopback_plaintext_is_refused_fail_closed() {
        let cfg = McpHttpConfig {
            listen: "0.0.0.0:7721".parse().unwrap(),
            tls: false,
            tls_cert: None,
            tls_key: None,
            allowed_origins: vec![],
            public_url: None,
            oauth_issuer: None,
            max_connections: 16,
        };
        assert!(cfg.validate().is_err());

        let loopback = McpHttpConfig {
            listen: "127.0.0.1:7721".parse().unwrap(),
            ..cfg
        };
        assert!(loopback.validate().is_ok());
    }

    #[test]
    fn negotiate_version_handles_all_supported_mcp_versions() {
        for &v in protocol::SUPPORTED_VERSIONS {
            assert_eq!(protocol::negotiate_version(Some(v)), v);
        }
        assert_eq!(protocol::negotiate_version(Some("1999-01-01")), protocol::DEFAULT_VERSION);
        assert_eq!(protocol::negotiate_version(None), protocol::DEFAULT_VERSION);
    }
}
