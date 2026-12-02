//! The `0600` file keystore (access §6.2, fallback row): one ECDSA P-256 device key per file at
//! `$XDG_CONFIG_HOME/agent-memory/keys/<server id>/<agent id>.key`, directories `0700`.
//!
//! File format (binary, 180 bytes for a ring P-256 key: 8 + 2 + 138 + 32):
//!
//! ```text
//! "AMKEY" 0x01 0x00 0x00   magic + format version 1 (8 bytes)
//! u16 BE                    length of the PKCS#8 document
//! PKCS#8 v1 (RFC 5958)      ring's P-256 document: private scalar and public point
//! SHA-256                   over everything before it (32 bytes)
//! ```
//!
//! Corruption is detected three ways: the magic/version/length, the SHA-256 trailer (any flipped
//! bit or truncation), and ring's PKCS#8 parser, which rejects a document whose public point does
//! not match its private scalar (a consistent-looking but wrong file).

use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub const MAGIC: &[u8; 8] = b"AMKEY\x01\x00\x00";
const MAX_FILE: u64 = 4096;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Exists,
    Permissions(String),
    Corrupt(&'static str),
    Rejected(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "io: {e}"),
            Error::Exists => write!(f, "a key already exists at this path"),
            Error::Permissions(s) => write!(f, "unsafe permissions: {s}"),
            Error::Corrupt(s) => write!(f, "corrupt key file: {s}"),
            Error::Rejected(s) => write!(f, "key rejected by ring: {s}"),
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

fn sha256(b: &[u8]) -> [u8; 32] {
    let d = ring::digest::digest(&ring::digest::SHA256, b);
    let mut o = [0u8; 32];
    o.copy_from_slice(d.as_ref());
    o
}

pub fn encode(pkcs8: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(8 + 2 + pkcs8.len() + 32);
    v.extend_from_slice(MAGIC);
    v.extend_from_slice(&(pkcs8.len() as u16).to_be_bytes());
    v.extend_from_slice(pkcs8);
    let h = sha256(&v);
    v.extend_from_slice(&h);
    v
}

pub fn decode(b: &[u8]) -> Result<&[u8], Error> {
    if b.len() < 8 + 2 + 32 {
        return Err(Error::Corrupt("truncated"));
    }
    if &b[..5] != b"AMKEY" {
        return Err(Error::Corrupt("bad magic"));
    }
    if b[5..8] != MAGIC[5..8] {
        return Err(Error::Corrupt("unknown format version"));
    }
    let n = u16::from_be_bytes([b[8], b[9]]) as usize;
    if b.len() != 10 + n + 32 {
        return Err(Error::Corrupt("length mismatch"));
    }
    let (body, sum) = b.split_at(10 + n);
    if sha256(body) != sum {
        return Err(Error::Corrupt("checksum mismatch"));
    }
    Ok(&body[10..])
}

fn euid() -> u32 {
    unsafe { libc::geteuid() }
}

/// Create the key directory (and missing parents) `0700`, and check that the leaf is ours and
/// not group/world accessible.
pub fn ensure_dir(dir: &Path) -> Result<(), Error> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let md = fs::symlink_metadata(dir)?;
    if !md.is_dir() {
        return Err(Error::Permissions(format!("{} is not a directory", dir.display())));
    }
    if md.uid() != euid() {
        return Err(Error::Permissions(format!("{} is owned by uid {}", dir.display(), md.uid())));
    }
    if md.mode() & 0o077 != 0 {
        return Err(Error::Permissions(format!("{} has mode {:o}, want 0700", dir.display(), md.mode() & 0o7777)));
    }
    Ok(())
}

/// Write `bytes` to `path` atomically: a `0600` temporary file in the same directory (O_EXCL,
/// O_NOFOLLOW), fsync, then rename. `replace = false` refuses to overwrite an existing key
/// (renameat2 RENAME_NOREPLACE). The directory is fsynced so the new name is durable.
pub fn write_atomic(path: &Path, bytes: &[u8], replace: bool) -> Result<(), Error> {
    let dir = path.parent().ok_or(Error::Corrupt("path has no directory"))?;
    let name = path.file_name().ok_or(Error::Corrupt("path has no file name"))?;
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(format!(".tmp.{}", std::process::id()));
    let tmp: PathBuf = dir.join(tmp_name);
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&tmp)?;
    // The mode above is filtered by the umask; set it explicitly (fchmod) so it is exactly 0600.
    f.set_permissions(fs::Permissions::from_mode(0o600))?;
    let r = (|| -> Result<(), Error> {
        f.write_all(bytes)?;
        f.sync_all()?;
        let (a, b) = (CString::new(tmp.as_os_str().as_bytes()).unwrap(), CString::new(path.as_os_str().as_bytes()).unwrap());
        let flags = if replace { 0 } else { libc::RENAME_NOREPLACE };
        let rc = unsafe { libc::renameat2(libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), flags) };
        if rc != 0 {
            let e = io::Error::last_os_error();
            return Err(if e.raw_os_error() == Some(libc::EEXIST) { Error::Exists } else { Error::Io(e) });
        }
        File::open(dir)?.sync_all()?;
        Ok(())
    })();
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}

/// Generate a P-256 key and store it. Returns the public key (uncompressed SEC1, 65 bytes).
pub fn create(path: &Path) -> Result<Vec<u8>, Error> {
    ensure_dir(path.parent().ok_or(Error::Corrupt("path has no directory"))?)?;
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).map_err(|e| Error::Rejected(e.to_string()))?;
    let kp = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).map_err(|e| Error::Rejected(e.to_string()))?;
    write_atomic(path, &encode(pkcs8.as_ref()), false)?;
    Ok(kp.public_key().as_ref().to_vec())
}

/// Read a key file, refusing anything that is not a regular file owned by us with mode 0600
/// (or stricter), like ssh's StrictModes.
pub fn read_file(path: &Path) -> Result<Vec<u8>, Error> {
    let mut f = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC).open(path)?;
    let md = f.metadata()?;
    if !md.is_file() {
        return Err(Error::Corrupt("not a regular file"));
    }
    if md.uid() != euid() {
        return Err(Error::Permissions(format!("owned by uid {}", md.uid())));
    }
    if md.mode() & 0o077 != 0 {
        return Err(Error::Permissions(format!("mode {:o}, want 0600", md.mode() & 0o7777)));
    }
    if md.len() > MAX_FILE {
        return Err(Error::Corrupt("too large"));
    }
    let mut buf = Vec::with_capacity(md.len() as usize);
    f.read_to_end(&mut buf)?;
    Ok(buf)
}

pub fn parse(pkcs8: &[u8], rng: &SystemRandom) -> Result<EcdsaKeyPair, Error> {
    EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8, rng).map_err(|e| Error::Rejected(e.to_string()))
}

pub fn load(path: &Path, rng: &SystemRandom) -> Result<EcdsaKeyPair, Error> {
    let buf = read_file(path)?;
    parse(decode(&buf)?, rng)
}

pub fn cli(cmd: &str, args: &[String], t: &mut crate::Trace) -> i32 {
    let path = Path::new(args.first().map(String::as_str).unwrap_or_else(|| crate::die(cmd, "need a key path")));
    match cmd {
        // ks-create PATH: generate and store; print the public key.
        "ks-create" => {
            let pk = create(path).unwrap_or_else(|e| crate::die("ks-create", e));
            t.mark("create");
            crate::out(&crate::hex(&pk));
            0
        }
        // ks-sign PATH [CHALLENGE]: the per-renewal hot path. Load, check, parse, sign 32 bytes.
        "ks-sign" => {
            let chal = crate::challenge(args.get(1));
            let rng = SystemRandom::new();
            let buf = read_file(path).unwrap_or_else(|e| crate::die("ks-sign", e));
            t.mark("read");
            let pkcs8 = decode(&buf).unwrap_or_else(|e| crate::die("ks-sign", e));
            t.mark("check");
            let kp = parse(pkcs8, &rng).unwrap_or_else(|e| crate::die("ks-sign", e));
            t.mark("parse");
            let sig = kp.sign(&rng, &chal).unwrap_or_else(|e| crate::die("ks-sign", e));
            t.mark("sign");
            crate::out(&crate::hex(sig.as_ref()));
            t.mark("print");
            0
        }
        // ks-pub PATH: print the public key (what enrollment sends).
        "ks-pub" => {
            let kp = load(path, &SystemRandom::new()).unwrap_or_else(|e| crate::die("ks-pub", e));
            crate::out(&crate::hex(kp.public_key().as_ref()));
            0
        }
        _ => crate::die(cmd, "unknown keystore command"),
    }
}
