//! The two transports of the light CLI (server and CLI §4): the Unix socket, and TCP with TLS 1.3
//! (`rustls` with the `ring` provider, blocking I/O, ALPN `amp/1`, no resumption, no early data).
//!
//! The server's key is pinned: the SHA-256 of its `SubjectPublicKeyInfo` must match a pin of the
//! identity file (or `AGENT_MEMORY_SERVER_PIN`) before any frame is sent. The pin replaces the CA
//! and name checks only; the handshake signature is still verified with the pinned key. There is
//! no root store and no plaintext TCP.

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_proto::proof;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::WebPkiSupportedAlgorithms;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, Error as TlsError, SignatureScheme};

/// Where to connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Unix(PathBuf),
    Tls {
        host: String,
        port: u16,
        /// SHA-256 pins of the server's key: one or two (current and next).
        pins: Vec<[u8; 32]>,
    },
}

impl Target {
    pub fn describe(&self) -> String {
        match self {
            Target::Unix(p) => format!("unix:{}", p.display()),
            Target::Tls { host, port, .. } => format!("tls://{host}:{port}"),
        }
    }
}

/// Why a connection could not be made.
#[derive(Debug)]
pub enum ConnectError {
    /// Nobody is serving: a missing socket, a refused connection (the offline rule).
    Offline(String),
    /// The server's key matches no pin: refused, nothing sent, nothing spooled.
    WrongServer(String),
    Other(String),
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    let d = ring::digest::digest(&ring::digest::SHA256, bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(d.as_ref());
    out
}

/// Accepts exactly the certificates whose public key matches a pin.
#[derive(Debug)]
struct Pinned {
    pins: Vec<[u8; 32]>,
    algs: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        let spki = proof::spki_of_certificate(end_entity).ok_or_else(|| TlsError::General("not an X.509 certificate".into()))?;
        let digest = sha256(spki);
        if self.pins.contains(&digest) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(TlsError::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        Err(TlsError::General("TLS 1.2 is not offered".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algs)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

fn client_config(pins: Vec<[u8; 32]>) -> Result<Arc<ClientConfig>, String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let algs = provider.signature_verification_algorithms;
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pinned { pins, algs }))
        .with_no_client_auth();
    config.alpn_protocols = vec![b"amp/1".to_vec()];
    // Every call is a full handshake: no resumption, no 0-RTT (S-1).
    config.resumption = rustls::client::Resumption::disabled();
    config.enable_early_data = false;
    config.enable_sni = false;
    Ok(Arc::new(config))
}

/// An open connection, either kind.
pub enum Wire {
    Unix(UnixStream),
    Tls { conn: Box<ClientConnection>, tcp: TcpStream },
}

/// One time budget, measured with the monotonic clock across socket operations.
#[derive(Clone, Copy)]
pub(crate) struct Deadline {
    start: Instant,
    budget: Duration,
}

impl Deadline {
    pub(crate) fn new(budget: Duration) -> Self {
        Self {
            start: Instant::now(),
            budget,
        }
    }

    pub(crate) fn limit(self, budget: Duration) -> Self {
        Self {
            budget: self.budget.min(self.start.elapsed().saturating_add(budget)),
            ..self
        }
    }

    pub(crate) fn remaining(self) -> io::Result<Duration> {
        let left = self.budget.saturating_sub(self.start.elapsed());
        if left.is_zero() {
            Err(io::Error::new(io::ErrorKind::TimedOut, "the route deadline expired"))
        } else {
            Ok(left)
        }
    }
}

/// Rechecks the remaining time on each syscall rustls makes.
struct TimedTcp<'a> {
    tcp: &'a mut TcpStream,
    deadline: Deadline,
}

impl Read for TimedTcp<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.tcp.set_read_timeout(Some(self.deadline.remaining()?))?;
        self.tcp.read(buf)
    }
}

impl Write for TimedTcp<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.tcp.set_write_timeout(Some(self.deadline.remaining()?))?;
        self.tcp.write(buf)
    }

    fn write_vectored(&mut self, bufs: &[io::IoSlice<'_>]) -> io::Result<usize> {
        self.tcp.set_write_timeout(Some(self.deadline.remaining()?))?;
        self.tcp.write_vectored(bufs)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush()
    }
}

impl Wire {
    /// The TLS exporter value of the connection (`EXPORTER-agent-memory-auth`), for key proofs.
    pub fn exporter(&self) -> Option<[u8; 32]> {
        match self {
            Wire::Unix(_) => None,
            Wire::Tls { conn, .. } => {
                let mut out = [0u8; 32];
                conn.export_keying_material(&mut out[..], proof::EXPORTER_LABEL, None).ok()?;
                Some(out)
            }
        }
    }

    pub fn is_tls(&self) -> bool {
        matches!(self, Wire::Tls { .. })
    }

    pub fn set_read_timeout(&self, t: Option<Duration>) {
        let _ = match self {
            Wire::Unix(s) => s.set_read_timeout(t),
            Wire::Tls { tcp, .. } => tcp.set_read_timeout(t),
        };
    }

    pub(crate) fn read_before(&mut self, buf: &mut [u8], deadline: Deadline) -> io::Result<usize> {
        match self {
            Wire::Unix(s) => {
                s.set_read_timeout(Some(deadline.remaining()?))?;
                s.read(buf)
            }
            Wire::Tls { conn, tcp } => {
                let mut tcp = TimedTcp { tcp, deadline };
                read_tls(conn, &mut tcp, buf)
            }
        }
    }

    pub(crate) fn write_before(&mut self, mut bytes: &[u8], deadline: Deadline) -> io::Result<()> {
        match self {
            Wire::Unix(s) => {
                while !bytes.is_empty() {
                    s.set_write_timeout(Some(deadline.remaining()?))?;
                    match s.write(bytes) {
                        Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                        Ok(n) => bytes = &bytes[n..],
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                        Err(e) => return Err(e),
                    }
                }
                Ok(())
            }
            Wire::Tls { conn, tcp } => {
                let mut tcp = TimedTcp { tcp, deadline };
                let mut stream = rustls::Stream::new(&mut **conn, &mut tcp);
                stream.write_all(bytes)?;
                stream.flush()
            }
        }
    }
}

fn read_tls(conn: &mut ClientConnection, tcp: &mut (impl Read + Write), buf: &mut [u8]) -> io::Result<usize> {
    match rustls::Stream::new(conn, tcp).read(buf) {
        // The server closed the TCP connection without a close_notify.
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(0),
        other => other,
    }
}

impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Wire::Unix(s) => s.read(buf),
            Wire::Tls { conn, tcp } => read_tls(conn, tcp, buf),
        }
    }
}

impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Wire::Unix(s) => s.write(buf),
            Wire::Tls { conn, tcp } => rustls::Stream::new(&mut **conn, tcp).write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Wire::Unix(s) => s.flush(),
            Wire::Tls { conn, tcp } => rustls::Stream::new(&mut **conn, tcp).flush(),
        }
    }
}

/// Nothing is written to a Unix socket until its peer is this OS user and its directory is ours
/// and `0700`: anyone else serving the path could take the cached token or a signature.
fn check_unix_peer(path: &std::path::Path, s: &UnixStream) -> Result<(), ConnectError> {
    let wrong = |why: String| ConnectError::WrongServer(format!("{}: {why}", path.display()));
    let peer = agent_memory_platform::peer_credentials(s).map_err(|e| wrong(format!("the peer is unknown ({e})")))?;
    if peer.uid != agent_memory_platform::effective_uid() {
        return Err(wrong(format!("the socket is served by uid {}, not this user", peer.uid)));
    }
    if let Some(dir) = path.parent() {
        agent_memory_platform::fs::check_private_dir(dir).map_err(|e| wrong(format!("the socket's directory is unsafe ({e})")))?;
    }
    Ok(())
}

fn offline_kind(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::NotFound
            | io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::TimedOut
            | io::ErrorKind::WouldBlock
            | io::ErrorKind::AddrNotAvailable
            | io::ErrorKind::NotConnected
    ) || matches!(e.raw_os_error(), Some(101 | 113))
}

/// Connects. For TLS, `first_write` (the preface, `Hello` and `Call` of a token call) is buffered
/// before the handshake finishes, so it leaves in the same flight as the client's `Finished`.
pub fn connect(target: &Target, first_write: Option<&[u8]>, timeout: Duration) -> Result<Wire, ConnectError> {
    connect_before(target, first_write, Deadline::new(timeout))
}

pub(crate) fn connect_before(target: &Target, first_write: Option<&[u8]>, deadline: Deadline) -> Result<Wire, ConnectError> {
    let remaining = || deadline.remaining().map_err(|e| ConnectError::Offline(e.to_string()));
    remaining()?;
    match target {
        Target::Unix(path) => {
            let s = UnixStream::connect(path).map_err(|e| {
                if offline_kind(&e) {
                    ConnectError::Offline(format!("{}: {e}", path.display()))
                } else {
                    ConnectError::Other(format!("{}: {e}", path.display()))
                }
            })?;
            check_unix_peer(path, &s)?;
            remaining()?;
            Ok(Wire::Unix(s))
        }
        Target::Tls { host, port, pins } => {
            if pins.is_empty() {
                return Err(ConnectError::WrongServer(
                    "no TLS pin is known for this server (identity file or AGENT_MEMORY_SERVER_PIN)".into(),
                ));
            }
            let addr = (host.as_str(), *port)
                .to_socket_addrs()
                .map_err(|e| ConnectError::Offline(format!("{host}:{port}: {e}")))?
                .next()
                .ok_or_else(|| ConnectError::Offline(format!("{host}:{port}: no address")))?;
            let mut tcp = TcpStream::connect_timeout(&addr, remaining()?).map_err(|e| {
                if offline_kind(&e) {
                    ConnectError::Offline(format!("{host}:{port}: {e}"))
                } else {
                    ConnectError::Other(format!("{host}:{port}: {e}"))
                }
            })?;
            let _ = tcp.set_nodelay(true);
            let config = client_config(pins.clone()).map_err(ConnectError::Other)?;
            let name = ServerName::try_from("agent-memoryd").map_err(|e| ConnectError::Other(e.to_string()))?;
            let mut conn = ClientConnection::new(config, name).map_err(|e| ConnectError::Other(e.to_string()))?;
            if let Some(bytes) = first_write {
                conn.writer().write_all(bytes).map_err(|e| ConnectError::Other(e.to_string()))?;
            }
            let mut timed = TimedTcp { tcp: &mut tcp, deadline };
            while conn.is_handshaking() {
                if let Err(e) = conn.complete_io(&mut timed) {
                    return Err(handshake_error(host, *port, &e));
                }
            }
            // Flush what the handshake left to write (the buffered first flight).
            while conn.wants_write() {
                conn.write_tls(&mut timed).map_err(|e| handshake_error(host, *port, &e))?;
            }
            if conn.alpn_protocol() != Some(b"amp/1") {
                return Err(ConnectError::Other(format!("{host}:{port} does not speak amp/1")));
            }
            Ok(Wire::Tls { conn: Box::new(conn), tcp })
        }
    }
}

fn handshake_error(host: &str, port: u16, e: &io::Error) -> ConnectError {
    let text = e.to_string();
    // rustls reports the verifier's refusal as an InvalidCertificate alert.
    let pin = text.contains("ApplicationVerificationFailure") || text.contains("invalid peer certificate");
    if pin {
        ConnectError::WrongServer(format!("{host}:{port}: the server's key matches no pin"))
    } else if offline_kind(e) || e.kind() == io::ErrorKind::UnexpectedEof {
        ConnectError::Offline(format!("{host}:{port}: {e}"))
    } else {
        ConnectError::Other(format!("{host}:{port}: TLS: {e}"))
    }
}
