//! AMP frame over TCP + TLS 1.3 with rustls, blocking I/O (V2).
//!
//! The server certificate is pinned by its SHA-256 (from agent-memory.json); the handshake
//! signature is still verified with that certificate's key. The request is written before the
//! handshake completes, so rustls sends it in the same flight as the client `Finished`.
//!
//! Resumption: rustls keeps client session tickets in memory only. `Tls13ClientSessionValue`
//! has no public constructor or encoder (0.23.46 and 0.24.0-dev.3), so a ticket cannot be saved
//! to a file for the next process. `Resumption` and `enable_early_data` here serve the in-process
//! measurement in `am-bench tls-inproc`.

use crate::{cli::Trace, frame, pb};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::WebPkiSupportedAlgorithms;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, Error, SignatureScheme};
use std::io::{self, Write};
use std::net::TcpStream;
use std::sync::Arc;

#[cfg(feature = "rustls-awslc")]
pub use rustls::crypto::aws_lc_rs as provider;
#[cfg(not(feature = "rustls-awslc"))]
pub use rustls::crypto::ring as provider;

/// SHA-256 with the crypto provider already linked for TLS (no extra hash crate).
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let suite = provider::cipher_suite::TLS13_AES_128_GCM_SHA256.tls13().expect("tls13 suite");
    suite.common.hash_provider.hash(data).as_ref().try_into().expect("32 bytes")
}

/// Accepts exactly one end-entity certificate: the pinned one. No CA, no name or time checks.
#[derive(Debug)]
pub struct Pinned {
    sha256: [u8; 32],
    algs: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if sha256(end_entity) == self.sha256 {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(Error::InvalidCertificate(rustls::CertificateError::ApplicationVerificationFailure))
        }
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(Error::General("TLS 1.2 is not offered".into()))
    }
    fn verify_tls13_signature(
        &self,
        msg: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls13_signature(msg, cert, dss, &self.algs)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

/// TLS 1.3 only, pinned server certificate, optional ALPN (`h2` for gRPC).
pub fn client_config(pin: [u8; 32], alpn: Option<&[u8]>) -> ClientConfig {
    let prov = Arc::new(provider::default_provider());
    let algs = prov.signature_verification_algorithms;
    let mut c = ClientConfig::builder_with_provider(prov)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("TLS 1.3")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pinned { sha256: pin, algs }))
        .with_no_client_auth();
    c.alpn_protocols = alpn.map(|p| vec![p.to_vec()]).unwrap_or_default();
    c
}

pub struct Outcome {
    pub result: pb::Result,
    pub resumed: bool,
    pub early_accepted: bool,
}

/// One call on a fresh connection. With `early` (idempotent reads only) and a ticket that
/// allows it, the request goes in 0-RTT; if the server rejects early data it is re-sent.
pub fn call(cfg: &Arc<ClientConfig>, addr: &str, name: &str, request: &[u8], early: bool, t: &mut Trace) -> io::Result<Outcome> {
    let mut tcp = TcpStream::connect(addr)?;
    tcp.set_nodelay(true)?;
    t.mark("connect");
    let name = ServerName::try_from(name.to_string()).map_err(io::Error::other)?;
    let mut conn = ClientConnection::new(cfg.clone(), name).map_err(io::Error::other)?;
    let mut sent_early = false;
    if early {
        if let Some(mut ed) = conn.early_data() {
            if ed.bytes_left() >= request.len() {
                ed.write_all(request)?;
                sent_early = true;
            }
        }
    }
    if !sent_early {
        conn.writer().write_all(request)?; // buffered; leaves with the client Finished
    }
    while conn.is_handshaking() {
        conn.complete_io(&mut tcp)?;
    }
    t.mark("handshake");
    let early_accepted = sent_early && conn.is_early_data_accepted();
    if sent_early && !early_accepted {
        conn.writer().write_all(request)?;
    }
    let resumed = conn.handshake_kind() == Some(rustls::HandshakeKind::Resumed);
    let result = frame::client_reply(&mut rustls::Stream::new(&mut conn, &mut tcp))?;
    t.mark("rr");
    Ok(Outcome {
        result,
        resumed,
        early_accepted,
    })
}
