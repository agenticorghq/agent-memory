//! Device keys held by a TPM (access §6.2, the "Linux with TPM 2.0" row, P2 C8) and the one signing
//! interface the light CLI uses for every key.
//!
//! The light CLI links no TPM library: a TPM key is created and used by the `agent-memory-keys`
//! helper, spawned for the call (a renewal or an enrollment proof), never kept running. The key
//! never leaves the TPM: the file holds only its wrapped blob (the TPM's `TPM2B_PUBLIC` and
//! `TPM2B_PRIVATE`, the private part encrypted by the parent, a storage primary re-derived with
//! `CreatePrimary` from the fixed template the file names), and the public point, so the CLI reads
//! the point without the helper. Format version 2 of the key file (version 1 is the file key):
//!
//! ```text
//! "AMKEY" 0x02 0x00 0x00   magic and format version 2 (8 bytes)
//! u8                        the parent template (1: ECC P-256 storage primary, owner hierarchy)
//! u16 BE + bytes            TPM2B_PUBLIC, marshalled
//! u16 BE + bytes            TPM2B_PRIVATE (the wrapped key)
//! 65 bytes                  the public point (0x04 ‖ x ‖ y)
//! SHA-256                   over everything before it (32 bytes)
//! ```
//!
//! The same file checks as the file key apply (`0600`, ours, no symlink, a `0700` directory).
//! Every signature the helper returns is verified against the point before it is used.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::fs;
use crate::keystore::{self, Key, KeyError};

/// The magic and format version of a TPM-wrapped key file.
pub const MAGIC_TPM: &[u8; 8] = b"AMKEY\x02\x00\x00";
/// The parent template: an ECC P-256 storage primary in the owner hierarchy.
pub const TEMPLATE_ECC_P256: u8 = 1;
const MAX_FILE: u64 = 4096;

/// A TPM-wrapped key file's contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrapped {
    pub template: u8,
    pub public: Vec<u8>,
    pub private: Vec<u8>,
    pub point: Vec<u8>,
}

/// The file bytes of a wrapped key.
pub fn encode(w: &Wrapped) -> Vec<u8> {
    let mut v = Vec::with_capacity(8 + 1 + 4 + w.public.len() + w.private.len() + 65 + 32);
    v.extend_from_slice(MAGIC_TPM);
    v.push(w.template);
    for part in [&w.public, &w.private] {
        v.extend_from_slice(&(part.len() as u16).to_be_bytes());
        v.extend_from_slice(part);
    }
    v.extend_from_slice(&w.point);
    let h = keystore::sha256(&v);
    v.extend_from_slice(&h);
    v
}

/// A wrapped key from file bytes, after the magic, version, length and checksum checks.
pub fn decode(bytes: &[u8]) -> Result<Wrapped, KeyError> {
    if bytes.len() < 8 + 1 + 4 + 65 + 32 {
        return Err(KeyError::Corrupt("truncated"));
    }
    if &bytes[..8] != MAGIC_TPM {
        return Err(KeyError::Corrupt("not a TPM-wrapped key"));
    }
    let (body, sum) = bytes.split_at(bytes.len() - 32);
    if keystore::sha256(body) != sum {
        return Err(KeyError::Corrupt("checksum mismatch"));
    }
    let template = body[8];
    let mut pos = 9;
    let mut part = || -> Result<Vec<u8>, KeyError> {
        let n = body.get(pos..pos + 2).ok_or(KeyError::Corrupt("truncated"))?;
        let n = usize::from(u16::from_be_bytes([n[0], n[1]]));
        let p = body.get(pos + 2..pos + 2 + n).ok_or(KeyError::Corrupt("length mismatch"))?;
        pos += 2 + n;
        Ok(p.to_vec())
    };
    let public = part()?;
    let private = part()?;
    if body.len() != pos + 65 || body[pos] != 4 {
        return Err(KeyError::Corrupt("length mismatch"));
    }
    if template != TEMPLATE_ECC_P256 {
        return Err(KeyError::Corrupt("unknown parent template"));
    }
    Ok(Wrapped {
        template,
        public,
        private,
        point: body[pos..].to_vec(),
    })
}

/// Reads and decodes a wrapped key file with the file keystore's checks.
pub fn read(path: &Path) -> Result<Wrapped, KeyError> {
    if let Some(dir) = path.parent() {
        fs::check_private_dir(dir)?;
    }
    decode(&fs::read_private(path, MAX_FILE)?)
}

/// Writes a wrapped key file (the directory created `0700`); never replaces a key.
pub fn write(path: &Path, w: &Wrapped) -> Result<(), KeyError> {
    let dir = path.parent().ok_or(KeyError::Corrupt("the path has no directory"))?;
    fs::ensure_private_dir(dir)?;
    fs::write_private_atomic(path, &encode(w), false)?;
    Ok(())
}

/// The helper binary: `AGENT_MEMORY_KEYS` (relative to the working directory unless absolute), else `agent-memory-keys` next to
/// the running executable.
pub fn helper_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("AGENT_MEMORY_KEYS") {
        let p = PathBuf::from(p);
        return if p.is_absolute() {
            Some(p)
        } else {
            std::env::current_dir().ok().map(|d| d.join(p))
        };
    }
    let exe = std::env::current_exe().ok()?;
    let p = exe.parent()?.join("agent-memory-keys");
    p.is_file().then_some(p)
}

/// How long a probe may take before the TPM counts as absent, and a create or a signature before
/// it fails: a TCTI that never answers must not hang the CLI.
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const HELPER_TIMEOUT: Duration = Duration::from_secs(15);

/// Runs the helper with `input` on stdin, killing it after `timeout`; its exit status and output.
fn run_helper(args: &[&std::ffi::OsStr], input: &[u8], timeout: Duration) -> Result<std::process::Output, KeyError> {
    let h = helper_path().ok_or_else(|| KeyError::Helper("agent-memory-keys is not installed".into()))?;
    let mut child = Command::new(h)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        // A helper that exits before reading (a failure at start) closes the pipe: its own
        // message, read below, says why.
        let _ = stdin.write_all(input);
    }
    let end = Instant::now() + timeout;
    loop {
        if child.try_wait()?.is_some() {
            return Ok(child.wait_with_output()?);
        }
        if Instant::now() >= end {
            let _ = child.kill();
            let _ = child.wait();
            return Err(KeyError::Helper(format!(
                "agent-memory-keys did not answer within {} s",
                timeout.as_secs()
            )));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn helper_error(what: &str, out: &std::process::Output) -> KeyError {
    let msg = String::from_utf8_lossy(&out.stderr);
    let msg = msg.trim();
    KeyError::Helper(format!("{what}: {}", if msg.is_empty() { "the helper failed" } else { msg }))
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if s.len() & 1 == 1 {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Whether the helper is here and reaches a usable TPM (`agent-memory-keys probe`).
pub fn tpm_available() -> bool {
    helper_path().is_some() && run_helper(&["probe".as_ref()], b"", PROBE_TIMEOUT).is_ok_and(|o| o.status.success())
}

/// Creates a TPM key through the helper and stores its wrapped blob at `path`; returns the public
/// point. Fails with [`KeyError::Exists`] when a key is already there.
pub fn create_tpm(path: &Path) -> Result<Vec<u8>, KeyError> {
    if path.exists() {
        return Err(KeyError::Exists);
    }
    let out = run_helper(&["create".as_ref(), path.as_os_str()], b"", HELPER_TIMEOUT)?;
    if !out.status.success() {
        return Err(helper_error("creating the TPM key", &out));
    }
    let point = read(path)?.point;
    if unhex(&String::from_utf8_lossy(&out.stdout)).as_deref() != Some(point.as_slice()) {
        return Err(KeyError::Helper("the helper reported another public point".into()));
    }
    Ok(point)
}

/// A device key held by the TPM, used through the helper.
#[derive(Debug, Clone)]
pub struct TpmKey {
    path: PathBuf,
    point: Vec<u8>,
}

impl TpmKey {
    pub fn sign(&self, message: &[u8]) -> Result<[u8; 64], KeyError> {
        let out = run_helper(&["sign".as_ref(), self.path.as_os_str()], message, HELPER_TIMEOUT)?;
        if !out.status.success() {
            return Err(helper_error("signing with the TPM key", &out));
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let sig = unhex(&stdout)
            .filter(|s| s.len() == 64)
            .ok_or_else(|| KeyError::Helper("the helper's signature is malformed".into()))?;
        let ok = ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, &self.point)
            .verify(message, &sig)
            .is_ok();
        if !ok {
            return Err(KeyError::Helper("the helper's signature does not verify".into()));
        }
        let mut s = [0u8; 64];
        s.copy_from_slice(&sig);
        Ok(s)
    }
}

/// Any device or admin key: the `0600` file key or a TPM key through the helper.
#[derive(Debug)]
pub enum Signer {
    File(Key),
    Tpm(TpmKey),
}

impl Signer {
    /// The uncompressed SEC1 public point (65 bytes, leading `0x04`).
    pub fn public_point(&self) -> Vec<u8> {
        match self {
            Signer::File(k) => k.public_point(),
            Signer::Tpm(k) => k.point.clone(),
        }
    }

    /// ECDSA P-256 / SHA-256, fixed 64-byte `r ‖ s`.
    pub fn sign(&self, message: &[u8]) -> Result<[u8; 64], KeyError> {
        match self {
            Signer::File(k) => k.sign(message),
            Signer::Tpm(k) => k.sign(message),
        }
    }

    /// Whether the key is bound to this machine's hardware.
    pub fn hardware(&self) -> bool {
        matches!(self, Signer::Tpm(_))
    }
}

/// Loads either kind of key file, by its format version.
pub fn load(path: &Path) -> Result<Signer, KeyError> {
    if let Some(dir) = path.parent() {
        fs::check_private_dir(dir)?;
    }
    let bytes = fs::read_private(path, MAX_FILE)?;
    if bytes.starts_with(MAGIC_TPM) {
        let w = decode(&bytes)?;
        return Ok(Signer::Tpm(TpmKey {
            path: path.to_path_buf(),
            point: w.point,
        }));
    }
    Ok(Signer::File(keystore::load(path)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Wrapped {
        Wrapped {
            template: TEMPLATE_ECC_P256,
            public: vec![1; 90],
            private: vec![2; 126],
            point: std::iter::once(4).chain(std::iter::repeat_n(7, 64)).collect(),
        }
    }

    #[test]
    fn the_wrapped_format_round_trips_and_catches_damage() {
        let w = sample();
        let b = encode(&w);
        assert_eq!(decode(&b).unwrap(), w);
        for i in [0, 8, 9, 50, b.len() - 1] {
            let mut x = b.clone();
            x[i] ^= 1;
            assert!(decode(&x).is_err(), "flip at {i}");
        }
        assert!(decode(&b[..b.len() - 1]).is_err());
        assert!(
            matches!(keystore::decode(&b), Err(KeyError::Corrupt(_))),
            "the file keystore refuses it"
        );
    }

    #[test]
    fn load_tells_the_two_kinds_apart() {
        let d = std::env::temp_dir().join(format!("am-signer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let file = d.join("a.key");
        let point = keystore::create(&file).unwrap();
        let s = load(&file).unwrap();
        assert!(!s.hardware());
        assert_eq!(s.public_point(), point);
        let tpm = d.join("b.key");
        write(&tpm, &sample()).unwrap();
        assert_eq!(crate::fs::mode_of(&tpm).unwrap(), 0o600);
        let s = load(&tpm).unwrap();
        assert!(s.hardware());
        assert_eq!(s.public_point(), sample().point);
        assert!(matches!(write(&tpm, &sample()), Err(KeyError::Exists)), "never replaces a key");
        let _ = std::fs::remove_dir_all(&d);
    }
}
