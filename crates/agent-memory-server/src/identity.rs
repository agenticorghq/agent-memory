//! The server's identity (server and CLI §4.3, access §9): the server id and the TLS key pairs
//! (ECDSA P-256, self-signed certificates, a current and a next one for rotation) under
//! `<data root>/server/`, files `0600`, and the TLS 1.3 server configuration: `rustls` with the
//! `ring` provider, ALPN `amp/1`, no session tickets, no resumption, no early data.

use std::path::PathBuf;
use std::sync::Arc;

use agent_memory_platform::fs::{self, FsError};
use agent_memory_proto::proof;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

use crate::layout::Layout;
use crate::util;

/// The ALPN protocol of the AMP frame.
pub const ALPN_AMP: &[u8] = b"amp/1";

/// One TLS key pair with its self-signed certificate.
#[derive(Clone)]
pub struct TlsKey {
    pub pkcs8: Vec<u8>,
    pub cert_der: Vec<u8>,
}

impl TlsKey {
    fn generate() -> Result<TlsKey, String> {
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(|e| format!("TLS key: {e}"))?;
        let params = rcgen::CertificateParams::new(vec!["agent-memoryd".to_string(), "localhost".to_string()])
            .map_err(|e| format!("TLS certificate: {e}"))?;
        let cert = params.self_signed(&key).map_err(|e| format!("TLS certificate: {e}"))?;
        Ok(TlsKey {
            pkcs8: key.serialize_der(),
            cert_der: cert.der().to_vec(),
        })
    }

    /// SHA-256 of the certificate's `SubjectPublicKeyInfo`: the pin.
    pub fn pin(&self) -> Option<[u8; 32]> {
        let spki = proof::spki_of_certificate(&self.cert_der)?;
        let d = ring::digest::digest(&ring::digest::SHA256, spki);
        let mut out = [0u8; 32];
        out.copy_from_slice(d.as_ref());
        Some(out)
    }
}

/// The server's id and keys.
#[derive(Clone)]
pub struct ServerIdentity {
    pub server_id: String,
    pub current: TlsKey,
    pub next: TlsKey,
}

fn key_paths(layout: &Layout, which: &str) -> (PathBuf, PathBuf) {
    (
        layout.server_dir().join(format!("tls-{which}.key")),
        layout.server_dir().join(format!("tls-{which}.crt")),
    )
}

impl ServerIdentity {
    /// Whether a server id exists under the data root (the root is initialized).
    pub fn exists(layout: &Layout) -> bool {
        layout.server_id_path().exists()
    }

    /// Creates the server id and both TLS key pairs. Never replaces an existing identity.
    pub fn create(layout: &Layout, now_ms: i64) -> Result<ServerIdentity, String> {
        fs::ensure_private_dir(&layout.root).map_err(|e| format!("{}: {e}", layout.root.display()))?;
        fs::ensure_private_dir(&layout.server_dir()).map_err(|e| format!("server directory: {e}"))?;
        let id = ServerIdentity {
            server_id: util::new_id("srv", now_ms),
            current: TlsKey::generate()?,
            next: TlsKey::generate()?,
        };
        let write = |path: PathBuf, bytes: &[u8]| {
            fs::write_private_atomic(&path, bytes, false).map_err(|e| match e {
                FsError::Exists => format!("{} already exists: this data root is initialized", path.display()),
                e => format!("{}: {e}", path.display()),
            })
        };
        write(layout.server_id_path(), id.server_id.as_bytes())?;
        for (which, key) in [("current", &id.current), ("next", &id.next)] {
            let (k, c) = key_paths(layout, which);
            write(k, &key.pkcs8)?;
            write(c, &key.cert_der)?;
        }
        Ok(id)
    }

    pub fn load(layout: &Layout) -> Result<ServerIdentity, String> {
        let read = |p: PathBuf| fs::read_private(&p, 64 * 1024).map_err(|e| format!("{}: {e}", p.display()));
        let server_id = String::from_utf8(read(layout.server_id_path())?).map_err(|_| "server-id is not UTF-8".to_string())?;
        let mut keys = Vec::new();
        for which in ["current", "next"] {
            let (k, c) = key_paths(layout, which);
            keys.push(TlsKey {
                pkcs8: read(k)?,
                cert_der: read(c)?,
            });
        }
        let next = keys.pop().ok_or("no next key")?;
        let current = keys.pop().ok_or("no current key")?;
        Ok(ServerIdentity {
            server_id: server_id.trim().to_string(),
            current,
            next,
        })
    }

    /// The pins identity files carry: the current key's, then the next key's (access §3.1).
    pub fn pins(&self) -> Vec<String> {
        [&self.current, &self.next]
            .iter()
            .filter_map(|k| k.pin())
            .map(|p| proof::pin_string(&p))
            .collect()
    }

    /// The TLS 1.3 server configuration of the AMP listener.
    pub fn tls_config(&self) -> Result<Arc<rustls::ServerConfig>, String> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut config = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| format!("TLS 1.3: {e}"))?
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(self.current.cert_der.clone())],
                PrivateKeyDer::from(PrivatePkcs8KeyDer::from(self.current.pkcs8.clone())),
            )
            .map_err(|e| format!("TLS key: {e}"))?;
        config.alpn_protocols = vec![ALPN_AMP.to_vec()];
        // SC-12: full handshakes only: no tickets, no resumption, no 0-RTT.
        config.send_tls13_tickets = 0;
        config.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
        config.max_early_data_size = 0;
        Ok(Arc::new(config))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_is_created_once_and_loads_back_with_matching_pins() {
        let root = std::env::temp_dir().join(format!("am-ident-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let layout = Layout::new(&root);
        assert!(!ServerIdentity::exists(&layout));
        let id = ServerIdentity::create(&layout, 1_772_355_600_000).unwrap();
        assert!(id.server_id.starts_with("srv_") && id.server_id.len() == 30);
        assert!(ServerIdentity::exists(&layout));
        let again = ServerIdentity::load(&layout).unwrap();
        assert_eq!(again.server_id, id.server_id);
        assert_eq!(again.pins(), id.pins());
        assert_eq!(id.pins().len(), 2);
        assert_ne!(id.pins()[0], id.pins()[1]);
        assert!(ServerIdentity::create(&layout, 1).is_err(), "never replaced");
        id.tls_config().unwrap();
        // The pin is the SHA-256 of the SPKI built from the key's public point.
        let rng = ring::rand::SystemRandom::new();
        let pair =
            ring::signature::EcdsaKeyPair::from_pkcs8(&ring::signature::ECDSA_P256_SHA256_ASN1_SIGNING, &id.current.pkcs8, &rng).unwrap();
        let spki = proof::spki_from_point(ring::signature::KeyPair::public_key(&pair).as_ref()).unwrap();
        let d = ring::digest::digest(&ring::digest::SHA256, &spki);
        assert_eq!(id.current.pin().unwrap().as_slice(), d.as_ref());
        for e in std::fs::read_dir(layout.server_dir()).unwrap().flatten() {
            assert_eq!(fs::mode_of(&e.path()).unwrap(), 0o600);
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
