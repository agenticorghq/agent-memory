//! The HTTP/1.1 transport of the opt-in browser and web doors (`mcp_http`, `inspect_http`): a
//! dedicated listener on blocking `std::net` with `rustls`, one request per connection. It binds,
//! presents TLS, reads a bounded request, checks its `Origin` and answers preflights; a door
//! brings its routes as one handler. Plaintext is accepted on loopback only.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs1KeyDer, PrivatePkcs8KeyDer, PrivateSec1KeyDer};
use serde_json::{json, Value};

use crate::admit::Admission;
use crate::config_file::FileConfig;
use crate::identity::TlsKey;

/// Maximum request line and header section (32 KiB).
const MAX_HEADER_BYTES: u64 = 32 * 1024;
/// Maximum request body (4 MiB, as on the AMP doors).
pub const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(15);
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// Where a door listens and who may call it from a browser.
#[derive(Debug, Clone)]
pub struct HttpConfig {
    pub listen: SocketAddr,
    /// Present TLS. `false` is permitted on loopback addresses only.
    pub tls: bool,
    /// PEM certificate chain and key; without them the server's own self-signed identity.
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
    /// `Origin` values admitted beside loopback ones (exact match, or `*`).
    pub allowed_origins: Vec<String>,
    pub max_connections: usize,
}

impl HttpConfig {
    pub fn new(listen: SocketAddr) -> Self {
        Self {
            listen,
            tls: true,
            tls_cert: None,
            tls_key: None,
            allowed_origins: Vec::new(),
            max_connections: 128,
        }
    }

    /// The `[<table>]` of the configuration file; `None` when its `listen` is unset or `off`.
    pub fn from_file(file: &FileConfig, table: &str) -> Result<Option<Self>, String> {
        let key = |k: &str| format!("{table}.{k}");
        let Some(raw) = file.str(&key("listen")).map(str::trim).filter(|s| !s.is_empty() && *s != "off") else {
            return Ok(None);
        };
        let listen = raw.parse().map_err(|_| format!("{table}.listen {raw:?}: expected host:port"))?;
        let defaults = Self::new(listen);
        let cfg = Self {
            tls: file.bool(&key("tls")).unwrap_or(defaults.tls),
            tls_cert: file.path(&key("tls_cert")),
            tls_key: file.path(&key("tls_key")),
            allowed_origins: file.strs(&key("allowed_origins")).unwrap_or_default(),
            max_connections: file.int(&key("max_connections")).map_or(defaults.max_connections, |n| n as usize),
            listen,
        };
        cfg.validate(table)?;
        Ok(Some(cfg))
    }

    /// Fails closed: no plaintext beyond loopback, no half-configured certificate.
    pub fn validate(&self, table: &str) -> Result<(), String> {
        if !self.tls && !self.listen.ip().is_loopback() {
            return Err(format!(
                "{table}.tls = false is only permitted on loopback (127.0.0.1 or ::1), refused {}",
                self.listen
            ));
        }
        if self.tls_cert.is_some() != self.tls_key.is_some() {
            return Err(format!("{table}.tls_cert and {table}.tls_key must be set together"));
        }
        Ok(())
    }

    fn admits(&self, origin: &str) -> bool {
        self.allowed_origins.iter().any(|a| a == "*" || a == origin) || (self.listen.ip().is_loopback() && is_loopback_origin(origin))
    }
}

/// `http(s)://` on exactly `localhost`, `127.0.0.1` or `[::1]`, with any port.
fn is_loopback_origin(origin: &str) -> bool {
    let Some(rest) = origin.strip_prefix("http://").or_else(|| origin.strip_prefix("https://")) else {
        return false;
    };
    ["localhost", "127.0.0.1", "[::1]"].iter().any(|host| {
        rest.strip_prefix(host).is_some_and(|port| {
            port.is_empty()
                || port
                    .strip_prefix(':')
                    .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        })
    })
}

/// What a door tells browsers of other origins.
#[derive(Debug, Clone, Copy)]
pub struct Cors {
    /// Whether the door serves a page of its own, which then may call it at any address.
    pub own_page: bool,
    pub methods: &'static str,
    pub headers: &'static str,
    pub expose: &'static str,
}

#[derive(Debug, Default)]
pub struct Request {
    pub method: String,
    /// The path as sent, without the query.
    pub path: String,
    pub query: String,
    /// Names in lower case.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// A query parameter, decoded; `None` when absent, empty or not UTF-8.
    pub fn param(&self, name: &str) -> Option<String> {
        self.query
            .split('&')
            .filter_map(|kv| kv.split_once('='))
            .find(|(k, _)| *k == name)
            .and_then(|(_, v)| percent_decode(&v.replace('+', " ")))
            .filter(|v| !v.is_empty())
    }

    pub fn is_json(&self) -> bool {
        let ctype = self.header("content-type").unwrap_or("").to_ascii_lowercase();
        ctype.split(';').next().is_some_and(|t| t.trim() == "application/json")
    }

    /// Whether the page that sent this was served by this same host and port. A request without
    /// `Origin` counts when the browser says so itself, or when no browser sent it.
    pub fn same_origin(&self) -> bool {
        match (self.header("origin"), self.header("host")) {
            (Some(origin), Some(host)) => origin.split_once("://").is_some_and(|(_, authority)| authority == host),
            (Some(_), None) => false,
            (None, _) => matches!(self.header("sec-fetch-site"), None | Some("same-origin" | "none")),
        }
    }
}

/// `%XX` decoding; `None` for a broken escape or bytes that are not UTF-8.
pub fn percent_decode(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let hex = [bytes.next()?, bytes.next()?];
        if !hex.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
    }
    String::from_utf8(out).ok()
}

#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn empty(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    pub fn body(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            body: body.into(),
            ..Self::empty(status).with("Content-Type", content_type)
        }
    }

    pub fn json(status: u16, value: &Value) -> Self {
        Self::body(status, "application/json", value.to_string())
    }

    /// `{"error": code, "message": …}`.
    pub fn error(status: u16, code: &str, message: &str) -> Self {
        Self::json(status, &json!({"error": code, "message": message}))
    }

    pub fn with(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }

    fn write<W: Write>(&self, w: &mut W) -> io::Result<()> {
        let mut head = format!(
            "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
            self.status,
            reason(self.status),
            self.body.len()
        );
        for (k, v) in &self.headers {
            // A value never carries a line break into the header section.
            let v: String = v.chars().filter(|c| !c.is_control()).collect();
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        w.write_all(head.as_bytes())?;
        w.write_all(&self.body)?;
        w.flush()
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        204 => "No Content",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

/// A door's routes: the request and where it came from, for audits.
pub type Handler = Box<dyn Fn(&Request, &str) -> Response + Send + Sync>;

struct Shared {
    name: &'static str,
    cfg: HttpConfig,
    cors: Cors,
    tls: Option<Arc<rustls::ServerConfig>>,
    handler: Handler,
}

/// A running door; it stops when dropped.
pub struct HttpListener {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl HttpListener {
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

impl Drop for HttpListener {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A bound socket that serves nothing yet: its port is known before the routes are built.
pub struct Bound {
    name: &'static str,
    cfg: HttpConfig,
    tls: Option<Arc<rustls::ServerConfig>>,
    listener: TcpListener,
    addr: SocketAddr,
}

/// Checks the configuration and binds. `name` is the door's configuration table.
pub fn bind(name: &'static str, cfg: HttpConfig, fallback: &TlsKey) -> Result<Bound, String> {
    cfg.validate(name)?;
    let tls = match cfg.tls {
        true => Some(tls_config(&cfg, fallback).map_err(|e| format!("{name}: {e}"))?),
        false => None,
    };
    let listener = TcpListener::bind(cfg.listen).map_err(|e| format!("cannot bind {name} {}: {e}", cfg.listen))?;
    let addr = listener.local_addr().map_err(|e| format!("{name}: {e}"))?;
    Ok(Bound {
        name,
        cfg,
        tls,
        listener,
        addr,
    })
}

impl Bound {
    /// `https://host:port` as this machine reaches it.
    pub fn base_url(&self) -> String {
        let mut addr = self.addr;
        if addr.ip().is_unspecified() {
            addr.set_ip(std::net::Ipv4Addr::LOCALHOST.into());
        }
        format!("{}://{addr}", if self.tls.is_some() { "https" } else { "http" })
    }

    pub fn serve(self, cors: Cors, handler: Handler) -> Result<HttpListener, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let max = self.cfg.max_connections.max(1);
        let admission = Admission::new(max, max.min(64));
        let (name, addr, listener) = (self.name, self.addr, self.listener);
        let shared = Arc::new(Shared {
            name,
            cfg: self.cfg,
            cors,
            tls: self.tls,
            handler,
        });
        let thread = std::thread::Builder::new()
            .name(format!("accept-{name}"))
            .spawn(move || {
                for stream in listener.incoming() {
                    if stopped.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let peer = stream.peer_addr().ok();
                    let Some(permit) = admission.admit(peer.map(|p| p.ip())) else {
                        continue;
                    };
                    let shared = shared.clone();
                    let _ = std::thread::Builder::new().name(format!("conn-{name}")).spawn(move || {
                        let _permit = permit;
                        shared.connection(stream, peer);
                    });
                }
            })
            .map_err(|e| format!("{name} accept thread: {e}"))?;
        Ok(HttpListener {
            addr,
            stop,
            thread: Some(thread),
        })
    }
}

impl Shared {
    fn connection(&self, mut tcp: TcpStream, peer: Option<SocketAddr>) {
        let _ = tcp.set_read_timeout(Some(READ_TIMEOUT));
        let _ = tcp.set_write_timeout(Some(WRITE_TIMEOUT));
        let _ = tcp.set_nodelay(true);
        let source = peer.map_or_else(|| self.name.to_string(), |p| format!("{}:{p}", self.name));
        let Some(tls) = &self.tls else {
            self.serve(&mut tcp, &source);
            return;
        };
        let Ok(mut conn) = rustls::ServerConnection::new(tls.clone()) else {
            return;
        };
        while conn.is_handshaking() {
            if conn.complete_io(&mut tcp).is_err() {
                return;
            }
        }
        self.serve(&mut rustls::Stream::new(&mut conn, &mut tcp), &source);
        conn.send_close_notify();
        let _ = conn.complete_io(&mut tcp);
    }

    fn serve<S: Read + Write>(&self, stream: &mut S, source: &str) {
        let response = match read_request(&mut *stream) {
            Ok(request) => self.respond(&request, source),
            Err(ParseErr::Eof) => return,
            Err(ParseErr::TooLarge) => Response::error(413, "payload_too_large", "the body is over 4 MiB"),
            Err(ParseErr::Bad(why)) => Response::error(400, "bad_request", why),
        };
        let _ = response.write(stream);
    }

    fn respond(&self, req: &Request, source: &str) -> Response {
        let origin = req.header("origin").filter(|o| !o.is_empty());
        if origin.is_some_and(|o| !self.cfg.admits(o) && !(self.cors.own_page && req.same_origin())) {
            return Response::error(403, "origin_not_allowed", "add the page's origin to allowed_origins");
        }
        let response = if req.method == "OPTIONS" {
            Response::empty(204)
                .with("Access-Control-Allow-Methods", self.cors.methods)
                .with("Access-Control-Allow-Headers", self.cors.headers)
                .with("Access-Control-Max-Age", "600")
        } else {
            (self.handler)(req, source)
        };
        match origin {
            Some(o) => response
                .with("Access-Control-Allow-Origin", o)
                .with("Vary", "Origin")
                .with("Access-Control-Expose-Headers", self.cors.expose),
            None => response,
        }
    }
}

enum ParseErr {
    Eof,
    Bad(&'static str),
    TooLarge,
}

fn read_request<R: Read>(stream: R) -> Result<Request, ParseErr> {
    let mut reader = BufReader::new(stream);
    let mut head = reader.by_ref().take(MAX_HEADER_BYTES);
    let mut line = String::new();
    if head.read_line(&mut line).map_err(|_| ParseErr::Eof)? == 0 {
        return Err(ParseErr::Eof);
    }
    let mut parts = line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return Err(ParseErr::Bad("malformed HTTP request line"));
    };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut req = Request {
        method: method.to_string(),
        path: path.to_string(),
        query: query.to_string(),
        ..Default::default()
    };
    loop {
        line.clear();
        head.read_line(&mut line).map_err(|_| ParseErr::Bad("header read error"))?;
        if !line.ends_with('\n') {
            return Err(ParseErr::Bad("headers truncated or over 32 KiB"));
        }
        let field = line.trim_end_matches(['\r', '\n']);
        if field.is_empty() {
            break;
        }
        let Some((k, v)) = field.split_once(':') else {
            return Err(ParseErr::Bad("malformed HTTP header"));
        };
        req.headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
    }
    let chunked = req
        .header("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    if chunked {
        req.body = read_chunked(&mut reader)?;
    } else if let Some(raw) = req.header("content-length") {
        let len: usize = raw.parse().map_err(|_| ParseErr::Bad("invalid Content-Length"))?;
        if len > MAX_BODY_BYTES {
            return Err(ParseErr::TooLarge);
        }
        let mut body = vec![0u8; len];
        reader.read_exact(&mut body).map_err(|_| ParseErr::Bad("truncated HTTP body"))?;
        req.body = body;
    }
    Ok(req)
}

fn read_chunked<R: BufRead>(reader: &mut R) -> Result<Vec<u8>, ParseErr> {
    /// A chunk-size line with its extensions, or a trailer.
    const MAX_LINE: u64 = 1024;
    let mut out = Vec::new();
    let mut line = String::new();
    let next_line = |reader: &mut R, line: &mut String| {
        line.clear();
        match reader.by_ref().take(MAX_LINE).read_line(line) {
            Ok(n) if n > 0 => Ok(()),
            _ => Err(ParseErr::Bad("truncated chunked body")),
        }
    };
    loop {
        next_line(reader, &mut line)?;
        let size = line.trim().split(';').next().unwrap_or("");
        let size = usize::from_str_radix(size, 16).map_err(|_| ParseErr::Bad("invalid chunk size"))?;
        if size == 0 {
            let _ = next_line(reader, &mut line);
            return Ok(out);
        }
        if out.len().saturating_add(size) > MAX_BODY_BYTES {
            return Err(ParseErr::TooLarge);
        }
        let start = out.len();
        out.resize(start + size, 0);
        reader.read_exact(&mut out[start..]).map_err(|_| ParseErr::Bad("truncated chunk"))?;
        next_line(reader, &mut line)?;
    }
}

fn tls_config(cfg: &HttpConfig, fallback: &TlsKey) -> Result<Arc<rustls::ServerConfig>, String> {
    let (certs, key) = match (&cfg.tls_cert, &cfg.tls_key) {
        (Some(cert), Some(key)) => (load_pem_certs(cert)?, load_pem_key(key)?),
        _ => (
            vec![CertificateDer::from(fallback.cert_der.clone())],
            PrivateKeyDer::from(PrivatePkcs8KeyDer::from(fallback.pkcs8.clone())),
        ),
    };
    let mut tls = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS versions: {e}"))?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| format!("TLS certificate/key: {e}"))?;
    tls.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(tls))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn request(raw: &str) -> Result<Request, ParseErr> {
        read_request(raw.as_bytes())
    }

    #[test]
    fn plaintext_is_refused_beyond_loopback() {
        let open = HttpConfig {
            tls: false,
            ..HttpConfig::new("0.0.0.0:7721".parse().unwrap())
        };
        assert!(open.validate("x").is_err());
        let local = HttpConfig {
            listen: "127.0.0.1:7721".parse().unwrap(),
            ..open
        };
        assert!(local.validate("x").is_ok());
        let half = HttpConfig {
            tls_cert: Some("cert.pem".into()),
            ..local
        };
        assert!(half.validate("x").is_err());
    }

    #[test]
    fn a_loopback_origin_is_the_whole_host() {
        for ok in ["http://localhost", "http://127.0.0.1:5173", "https://[::1]:8444"] {
            assert!(is_loopback_origin(ok), "{ok}");
        }
        for evil in [
            "http://127.0.0.1.evil.example",
            "http://localhost.evil.example",
            "http://localhost:80@evil.example",
            "http://localhost:",
            "ftp://localhost",
            "null",
        ] {
            assert!(!is_loopback_origin(evil), "{evil}");
        }
    }

    #[test]
    fn requests_parse_bounded() {
        let r = request("GET /a%2Fb?q=caf%C3%A9+au&x=&bad=%zz HTTP/1.1\r\nHost: h:1\r\nOrigin: http://h:1\r\n\r\n")
            .ok()
            .unwrap();
        assert_eq!(
            (r.path.as_str(), r.param("q").as_deref(), r.param("x"), r.param("bad")),
            ("/a%2Fb", Some("café au"), None, None)
        );
        assert!(r.same_origin());
        let r = request("POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x=1\r\nde\r\n0\r\n\r\n");
        assert_eq!(r.ok().unwrap().body, b"abcde");
        let long = format!("GET / HTTP/1.1\r\nx: {}\r\n\r\n", "y".repeat(40_000));
        assert!(matches!(request(&long), Err(ParseErr::Bad(_))));
        assert!(matches!(
            request("POST / HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n"),
            Err(ParseErr::TooLarge)
        ));
        assert!(matches!(request(""), Err(ParseErr::Eof)));
    }

    #[test]
    fn a_header_value_cannot_split_the_response() {
        let mut out = Vec::new();
        Response::empty(200).with("X-A", "b\r\nX-Evil: 1").write(&mut out).unwrap();
        assert!(!String::from_utf8(out).unwrap().contains("\r\nX-Evil"));
    }
}
