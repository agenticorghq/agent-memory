//! The `0600` file keystore (access §6.2, the P0 fallback row, spike S-5): one ECDSA P-256 key per
//! file, `$XDG_CONFIG_HOME/agent-memory/keys/<server id>/<agent id>.key`, directories `0700`.
//!
//! The format is 180 bytes for a `ring` P-256 key (8 + 2 + 138 + 32):
//!
//! ```text
//! "AMKEY" 0x01 0x00 0x00   magic and format version 1 (8 bytes)
//! u16 BE                    length of the PKCS#8 document
//! PKCS#8 v1 (RFC 5958)      ring's P-256 document: the private scalar and the public point
//! SHA-256                   over everything before it (32 bytes)
//! ```
//!
//! Corruption is caught three ways: the magic, version and length; the SHA-256 trailer (any
//! flipped bit or truncation); and `ring`'s PKCS#8 parser, which rejects a document whose public
//! point does not match its private scalar. Loading refuses a file that is not `0600`, not ours,
//! a symlink, or in a directory that is not ours and `0700`. An existing key is never replaced.
//! Signatures are the fixed 64-byte `r ‖ s` form the protocol requires (never DER).

use std::path::Path;

use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};

use crate::fs::{self, FsError};

/// The magic and format version.
pub const MAGIC: &[u8; 8] = b"AMKEY\x01\x00\x00";
const MAX_FILE: u64 = 4096;

/// Why a key could not be created, loaded or used.
#[derive(Debug)]
pub enum KeyError {
    Io(std::io::Error),
    /// A key already exists at this path (it is never replaced).
    Exists,
    /// The file or its directory has the wrong owner, mode or kind.
    Permissions(String),
    /// The file is damaged.
    Corrupt(&'static str),
    /// `ring` refused the key.
    Rejected,
    /// The `agent-memory-keys` helper (a TPM key) is missing or failed.
    Helper(String),
}

impl std::fmt::Display for KeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KeyError::Io(e) => write!(f, "{e}"),
            KeyError::Exists => f.write_str("a key already exists at this path"),
            KeyError::Permissions(s) => write!(f, "unsafe permissions: {s}"),
            KeyError::Corrupt(s) => write!(f, "corrupt key file: {s}"),
            KeyError::Rejected => f.write_str("the key was rejected"),
            KeyError::Helper(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for KeyError {}

impl From<FsError> for KeyError {
    fn from(e: FsError) -> Self {
        match e {
            FsError::Io(e) => KeyError::Io(e),
            FsError::Exists => KeyError::Exists,
            FsError::Unsafe(s) => KeyError::Permissions(s),
        }
    }
}

impl From<std::io::Error> for KeyError {
    fn from(e: std::io::Error) -> Self {
        KeyError::Io(e)
    }
}

/// SHA-256 (the key files' checksum).
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let d = ring::digest::digest(&ring::digest::SHA256, bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(d.as_ref());
    out
}

/// The file bytes of a PKCS#8 document.
pub fn encode(pkcs8: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(8 + 2 + pkcs8.len() + 32);
    v.extend_from_slice(MAGIC);
    v.extend_from_slice(&(pkcs8.len() as u16).to_be_bytes());
    v.extend_from_slice(pkcs8);
    let h = sha256(&v);
    v.extend_from_slice(&h);
    v
}

/// The PKCS#8 document inside file bytes, after the magic, version, length and checksum checks.
pub fn decode(bytes: &[u8]) -> Result<&[u8], KeyError> {
    if bytes.len() < 8 + 2 + 32 {
        return Err(KeyError::Corrupt("truncated"));
    }
    if &bytes[..5] != b"AMKEY" {
        return Err(KeyError::Corrupt("bad magic"));
    }
    if bytes[5..8] != MAGIC[5..8] {
        return Err(KeyError::Corrupt("unknown format version"));
    }
    let n = usize::from(u16::from_be_bytes([bytes[8], bytes[9]]));
    if bytes.len() != 10 + n + 32 {
        return Err(KeyError::Corrupt("length mismatch"));
    }
    let (body, sum) = bytes.split_at(10 + n);
    if sha256(body) != sum {
        return Err(KeyError::Corrupt("checksum mismatch"));
    }
    Ok(&body[10..])
}

/// A loaded device or admin key.
pub struct Key {
    pair: EcdsaKeyPair,
    rng: SystemRandom,
}

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(..)")
    }
}

impl Key {
    fn from_pkcs8(pkcs8: &[u8]) -> Result<Key, KeyError> {
        let rng = SystemRandom::new();
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8, &rng).map_err(|_| KeyError::Rejected)?;
        Ok(Key { pair, rng })
    }

    /// The uncompressed SEC1 public point (65 bytes, leading `0x04`).
    pub fn public_point(&self) -> Vec<u8> {
        self.pair.public_key().as_ref().to_vec()
    }

    /// ECDSA P-256 / SHA-256, fixed 64-byte `r ‖ s`.
    pub fn sign(&self, message: &[u8]) -> Result<[u8; 64], KeyError> {
        let sig = self.pair.sign(&self.rng, message).map_err(|_| KeyError::Rejected)?;
        let mut out = [0u8; 64];
        if sig.as_ref().len() != 64 {
            return Err(KeyError::Rejected);
        }
        out.copy_from_slice(sig.as_ref());
        Ok(out)
    }
}

/// Generates a key and stores it at `path` (the directory is created `0700`); returns the public
/// point. Fails with [`KeyError::Exists`] when a key is already there.
pub fn create(path: &Path) -> Result<Vec<u8>, KeyError> {
    let dir = path.parent().ok_or(KeyError::Corrupt("the path has no directory"))?;
    fs::ensure_private_dir(dir)?;
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).map_err(|_| KeyError::Rejected)?;
    let key = Key::from_pkcs8(pkcs8.as_ref())?;
    fs::write_private_atomic(path, &encode(pkcs8.as_ref()), false)?;
    Ok(key.public_point())
}

/// Loads a key, refusing a wrong mode or owner, a symlink, a bad directory and any corruption.
pub fn load(path: &Path) -> Result<Key, KeyError> {
    if let Some(dir) = path.parent() {
        fs::check_private_dir(dir)?;
    }
    let bytes = fs::read_private(path, MAX_FILE)?;
    Key::from_pkcs8(decode(&bytes)?)
}

/// Deletes a key file (logout). A missing file is not an error.
pub fn delete(path: &Path) -> Result<(), KeyError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(KeyError::Io(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    fn dir(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("am-keys-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        p
    }

    fn verify(point: &[u8], msg: &[u8], sig: &[u8]) -> bool {
        ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, point)
            .verify(msg, sig)
            .is_ok()
    }

    #[test]
    fn create_load_sign_verify_and_the_format_size() {
        let d = dir("ok");
        let p = d.join("srv").join("agt.key");
        let point = create(&p).unwrap();
        assert_eq!(point.len(), 65);
        let len = std::fs::metadata(&p).unwrap().len();
        assert_eq!(len, 180, "the S-5 format: 8 + 2 + 138 + 32");
        assert_eq!(crate::fs::mode_of(&p).unwrap(), 0o600);
        assert_eq!(crate::fs::mode_of(p.parent().unwrap()).unwrap(), 0o700);
        let key = load(&p).unwrap();
        assert_eq!(key.public_point(), point);
        let sig = key.sign(b"message").unwrap();
        assert!(verify(&point, b"message", &sig));
        assert!(!verify(&point, b"other", &sig));
        assert!(matches!(create(&p), Err(KeyError::Exists)), "an existing key is never replaced");
        assert_eq!(load(&p).unwrap().public_point(), point);
        delete(&p).unwrap();
        delete(&p).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn unsafe_files_and_directories_are_refused() {
        let d = dir("perm");
        let p = d.join("a.key");
        create(&p).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o640)).unwrap();
        assert!(matches!(load(&p), Err(KeyError::Permissions(_))), "group-readable");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o604)).unwrap();
        assert!(matches!(load(&p), Err(KeyError::Permissions(_))), "world-readable");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        load(&p).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o750)).unwrap();
        assert!(matches!(load(&p), Err(KeyError::Permissions(_))), "a directory that is not 0700");
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
        let link = d.join("link.key");
        std::os::unix::fs::symlink(&p, &link).unwrap();
        assert!(load(&link).is_err(), "a symlink");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn corruption_is_detected() {
        let d = dir("bad");
        let p = d.join("a.key");
        create(&p).unwrap();
        let good = std::fs::read(&p).unwrap();
        let write = |bytes: &[u8]| {
            std::fs::write(&p, bytes).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        };
        // A flipped bit anywhere, a truncation, a wrong magic and a wrong version.
        for i in [0usize, 6, 9, 20, 60, 100, 150, 179] {
            let mut b = good.clone();
            b[i] ^= 0x01;
            write(&b);
            assert!(load(&p).is_err(), "bit flip at {i}");
        }
        write(&good[..179]);
        assert!(load(&p).is_err(), "truncated");
        write(&[]);
        assert!(load(&p).is_err(), "empty");
        let mut b = good.clone();
        b[5] = 2;
        write(&b);
        assert!(matches!(load(&p), Err(KeyError::Corrupt(_))), "unknown version");
        // A consistent file whose public point does not match its private scalar: rebuild the
        // checksum around a PKCS#8 document with a tampered point.
        let pkcs8 = decode(&good).unwrap().to_vec();
        let mut tampered = pkcs8.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        write(&encode(&tampered));
        assert!(
            matches!(load(&p), Err(KeyError::Rejected)),
            "a public point that does not match the scalar"
        );
        write(&good);
        load(&p).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }
}
