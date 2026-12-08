//! The server's identity (server and CLI §4.3, access §9): the server id and the TLS key pairs
//! (ECDSA P-256, self-signed certificates, a current and a next one for rotation) under
//! `<data root>/server/`, files `0600`, and the TLS 1.3 server configuration: `rustls` with the
//! `ring` provider, ALPN `amp/1`, no session tickets, no resumption, no early data.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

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
        Ok(self.tls_rotation(Layout::new(""))?.0)
    }

    /// The configuration and the handle `tls rotate` uses to swap the certificate of a running
    /// listener (new connections use the new key; open ones keep theirs).
    pub fn tls_rotation(&self, layout: Layout) -> Result<(Arc<rustls::ServerConfig>, Arc<TlsRotation>), String> {
        let last = std::fs::read_to_string(layout.server_dir().join(ROTATED_AT))
            .ok()
            .and_then(|t| t.trim().parse::<i64>().ok());
        // The minimum time between two rotations: `AGENT_MEMORY_TLS_ROTATE_WINDOW_S` (seconds; 0
        // allows any), 24 hours by default. The settings file takes it with the rest of the
        // configuration (architecture §12, F2).
        let window_ms = std::env::var("AGENT_MEMORY_TLS_ROTATE_WINDOW_S")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map_or(DEFAULT_ROTATE_WINDOW_MS, |s| s.saturating_mul(1000));
        let rotation = Arc::new(TlsRotation {
            layout,
            cell: Arc::new(CertCell(RwLock::new(Some(self.current.certified()?)))),
            identity: Mutex::new(self.clone()),
            last_rotated_ms: Mutex::new(last),
            window_ms: AtomicU64::new(window_ms),
        });
        Ok((rotation.config()?, rotation))
    }
}

impl TlsKey {
    fn certified(&self) -> Result<Arc<rustls::sign::CertifiedKey>, String> {
        let key = rustls::crypto::ring::sign::any_supported_type(&PrivateKeyDer::from(PrivatePkcs8KeyDer::from(self.pkcs8.clone())))
            .map_err(|e| format!("TLS key: {e}"))?;
        Ok(Arc::new(rustls::sign::CertifiedKey::new(
            vec![CertificateDer::from(self.cert_der.clone())],
            key,
        )))
    }
}

/// The certificate a listener presents, swappable while it runs.
#[derive(Debug)]
struct CertCell(RwLock<Option<Arc<rustls::sign::CertifiedKey>>>);

impl rustls::server::ResolvesServerCert for CertCell {
    fn resolve(&self, _hello: rustls::server::ClientHello<'_>) -> Option<Arc<rustls::sign::CertifiedKey>> {
        self.0.read().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

/// `tls rotate` (server and CLI §4.3): promotes the next key to current, makes a new next one, and
/// swaps the running listener's certificate. The pins identity files carry are the current key's
/// and the next key's, so a file written before the rotation still matches through its second pin.
pub struct TlsRotation {
    layout: Layout,
    cell: Arc<CertCell>,
    identity: Mutex<ServerIdentity>,
    /// When the keys were last rotated, by the server's clock (kept in `server/tls-rotated-at`).
    last_rotated_ms: Mutex<Option<i64>>,
    /// The least time between two rotations unless forced.
    window_ms: AtomicU64,
}

/// The file in `server/` that holds the time of the last rotation, in milliseconds.
const ROTATED_AT: &str = "tls-rotated-at";
/// Two rotations less than this apart strand clients that were not updated in between.
pub const DEFAULT_ROTATE_WINDOW_MS: u64 = 24 * 3600 * 1000;

impl TlsRotation {
    fn config(&self) -> Result<Arc<rustls::ServerConfig>, String> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut config = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| format!("TLS 1.3: {e}"))?
            .with_no_client_auth()
            .with_cert_resolver(self.cell.clone());
        config.alpn_protocols = vec![ALPN_AMP.to_vec()];
        // SC-12: full handshakes only: no tickets, no resumption, no 0-RTT.
        config.send_tls13_tickets = 0;
        config.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
        config.max_early_data_size = 0;
        Ok(Arc::new(config))
    }

    /// The current pins: the current key's, then the next key's.
    pub fn pins(&self) -> Vec<String> {
        self.identity.lock().unwrap_or_else(|p| p.into_inner()).pins()
    }

    /// When the keys were last rotated (the server's clock), if they ever were.
    pub fn last_rotated_ms(&self) -> Option<i64> {
        *self.last_rotated_ms.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The least time between two rotations without `--force`.
    pub fn window(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.window_ms.load(Ordering::Relaxed))
    }

    pub fn set_window(&self, window: std::time::Duration) {
        self.window_ms
            .store(window.as_millis().min(u128::from(u64::MAX)) as u64, Ordering::Relaxed);
    }

    /// Records a rotation at `now_ms`; a failure to write the file only forgets it at a restart.
    pub fn note_rotated(&self, now_ms: i64) {
        *self.last_rotated_ms.lock().unwrap_or_else(|p| p.into_inner()) = Some(now_ms);
        let _ = fs::write_private_atomic(&self.layout.server_dir().join(ROTATED_AT), format!("{now_ms}\n").as_bytes(), true);
    }

    /// Rotates the keys on disk and in the running listener; returns the new pins.
    pub fn rotate(&self) -> Result<Vec<String>, String> {
        let mut id = self.identity.lock().unwrap_or_else(|p| p.into_inner());
        let fresh = TlsKey::generate()?;
        let promoted = id.next.clone();
        let write = |which: &str, key: &TlsKey| -> Result<(), String> {
            let (k, c) = key_paths(&self.layout, which);
            fs::write_private_atomic(&k, &key.pkcs8, true).map_err(|e| format!("{}: {e}", k.display()))?;
            fs::write_private_atomic(&c, &key.cert_der, true).map_err(|e| format!("{}: {e}", c.display()))
        };
        // Current first: a crash between the two leaves current == next, and a second rotate repairs it.
        write("current", &promoted)?;
        write("next", &fresh)?;
        *self.cell.0.write().unwrap_or_else(|p| p.into_inner()) = Some(promoted.certified()?);
        id.current = promoted;
        id.next = fresh;
        Ok(id.pins())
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
