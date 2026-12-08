//! Private files and directories (access §6.2, server and CLI §4.1): `0700` directories, `0600`
//! files, `O_NOFOLLOW` opens, atomic creation that never replaces an existing file, and the
//! checks that refuse another owner, a symlink, a wrong mode or a non-regular file.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::sys;

/// Why a private file or directory was refused.
#[derive(Debug)]
pub enum FsError {
    Io(io::Error),
    /// The file exists and was not to be replaced.
    Exists,
    /// A symlink, another owner, a group- or world-accessible mode, or the wrong kind of file.
    Unsafe(String),
}

impl std::fmt::Display for FsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FsError::Io(e) => write!(f, "{e}"),
            FsError::Exists => f.write_str("it already exists"),
            FsError::Unsafe(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for FsError {}

impl From<io::Error> for FsError {
    fn from(e: io::Error) -> Self {
        FsError::Io(e)
    }
}

/// Creates `dir` (and missing parents) and makes sure the leaf is a real directory, ours, mode
/// `0700`. Parents are created with the default mode; only the leaf is checked.
pub fn ensure_private_dir(dir: &Path) -> Result<(), FsError> {
    if let Some(parent) = dir.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {
            // The mode above is filtered by the umask; make it exactly 0700.
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    check_private_dir(dir)
}

/// Refuses a directory that is a symlink, not ours, or accessible to group or others.
pub fn check_private_dir(dir: &Path) -> Result<(), FsError> {
    let md = fs::symlink_metadata(dir)?;
    if md.file_type().is_symlink() {
        return Err(FsError::Unsafe(format!("{} is a symlink", dir.display())));
    }
    if !md.is_dir() {
        return Err(FsError::Unsafe(format!("{} is not a directory", dir.display())));
    }
    if md.uid() != sys::effective_uid() {
        return Err(FsError::Unsafe(format!("{} is owned by uid {}", dir.display(), md.uid())));
    }
    if md.mode() & 0o077 != 0 {
        return Err(FsError::Unsafe(format!(
            "{} has mode {:o}, want 0700",
            dir.display(),
            md.mode() & 0o7777
        )));
    }
    Ok(())
}

/// The mode bits of a path without following a symlink.
pub fn mode_of(path: &Path) -> io::Result<u32> {
    Ok(fs::symlink_metadata(path)?.mode() & 0o7777)
}

/// Opens an existing file for reading with `O_NOFOLLOW`, refusing anything that is not a regular
/// file of ours with mode `0600` or stricter, or that is larger than `max_len` (like ssh's
/// `StrictModes`).
pub fn open_private_read(path: &Path, max_len: u64) -> Result<File, FsError> {
    let f = OpenOptions::new().read(true).custom_flags(libc_nofollow()).open(path)?;
    check_private_file(&f, path, max_len)?;
    Ok(f)
}

/// Reads a private file whole (see [`open_private_read`]).
pub fn read_private(path: &Path, max_len: u64) -> Result<Vec<u8>, FsError> {
    let mut f = open_private_read(path, max_len)?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    Ok(buf)
}

fn check_private_file(f: &File, path: &Path, max_len: u64) -> Result<(), FsError> {
    let md = f.metadata()?;
    if !md.is_file() {
        return Err(FsError::Unsafe(format!("{} is not a regular file", path.display())));
    }
    if md.uid() != sys::effective_uid() {
        return Err(FsError::Unsafe(format!("{} is owned by uid {}", path.display(), md.uid())));
    }
    if md.mode() & 0o077 != 0 {
        return Err(FsError::Unsafe(format!(
            "{} has mode {:o}, want 0600",
            path.display(),
            md.mode() & 0o7777
        )));
    }
    if md.len() > max_len {
        return Err(FsError::Unsafe(format!("{} is larger than {max_len} bytes", path.display())));
    }
    Ok(())
}

/// `O_NOFOLLOW | O_CLOEXEC`.
pub(crate) fn libc_nofollow() -> i32 {
    libc::O_NOFOLLOW | libc::O_CLOEXEC
}

/// Creates a file `0600`, atomically: a temporary file in the same directory (`O_CREAT|O_EXCL|
/// O_NOFOLLOW`, `fchmod 0600`), write, `fsync`, rename (`replace = false`: `RENAME_NOREPLACE`,
/// an existing file is never replaced and answers [`FsError::Exists`]), then `fsync` of the
/// directory. A crash leaves at most a temporary file. The directory must be private already.
pub fn write_private_atomic(path: &Path, bytes: &[u8], replace: bool) -> Result<(), FsError> {
    let dir = path.parent().ok_or_else(|| FsError::Unsafe("the path has no directory".into()))?;
    let name = path
        .file_name()
        .ok_or_else(|| FsError::Unsafe("the path has no file name".into()))?;
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(format!(".tmp.{}.{}", std::process::id(), next_tmp()));
    let tmp: PathBuf = dir.join(tmp_name);
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc_nofollow())
        .open(&tmp)?;
    f.set_permissions(fs::Permissions::from_mode(0o600))?;
    let result = (|| -> Result<(), FsError> {
        f.write_all(bytes)?;
        f.sync_all()?;
        if replace {
            fs::rename(&tmp, path)?;
        } else if let Err(e) = sys::rename_noreplace(&tmp, path) {
            return Err(if e.kind() == io::ErrorKind::AlreadyExists {
                FsError::Exists
            } else {
                FsError::Io(e)
            });
        }
        fsync_dir(dir)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn next_tmp() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

/// Creates a new file `0600` (`O_CREAT|O_EXCL|O_NOFOLLOW`, then `fchmod`): the temporary file of a
/// maildir delivery. It fails if the name exists.
pub fn create_new_private(path: &Path) -> io::Result<File> {
    let f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc_nofollow())
        .open(path)?;
    f.set_permissions(fs::Permissions::from_mode(0o600))?;
    Ok(f)
}

/// `fsync` of a directory, so a created or renamed entry is durable.
pub fn fsync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

/// Whether a file descriptor is a regular file (for tests of the checks).
pub fn is_regular(f: &File) -> bool {
    f.metadata().map(|m| m.is_file()).unwrap_or(false) && f.as_raw_fd() >= 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("am-platform-{name}-{}-{}", std::process::id(), next_tmp()));
        let _ = fs::remove_dir_all(&p);
        p
    }

    #[test]
    fn private_dir_is_created_0700_and_checked() {
        let d = tmp("dir");
        ensure_private_dir(&d).unwrap();
        assert_eq!(mode_of(&d).unwrap(), 0o700);
        ensure_private_dir(&d).unwrap();
        fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(check_private_dir(&d), Err(FsError::Unsafe(_))));
        assert!(
            matches!(ensure_private_dir(&d), Err(FsError::Unsafe(_))),
            "an existing wide directory is refused"
        );
        let link = tmp("link");
        symlink(&d, &link).unwrap();
        assert!(matches!(check_private_dir(&link), Err(FsError::Unsafe(_))), "a symlink is refused");
        let _ = fs::remove_dir_all(&d);
        let _ = fs::remove_file(&link);
    }

    #[test]
    fn files_are_created_0600_never_replaced_and_checked_on_read() {
        let d = tmp("file");
        ensure_private_dir(&d).unwrap();
        let p = d.join("k");
        write_private_atomic(&p, b"one", false).unwrap();
        assert_eq!(mode_of(&p).unwrap(), 0o600);
        assert!(matches!(write_private_atomic(&p, b"two", false), Err(FsError::Exists)));
        assert_eq!(read_private(&p, 16).unwrap(), b"one");
        write_private_atomic(&p, b"three", true).unwrap();
        assert_eq!(read_private(&p, 16).unwrap(), b"three");
        assert!(matches!(read_private(&p, 2), Err(FsError::Unsafe(_))), "too large");
        // No temporary file is left behind.
        let leftovers: Vec<_> = fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(leftovers.len(), 1, "{leftovers:?}");
        // A group-readable file is refused.
        fs::set_permissions(&p, fs::Permissions::from_mode(0o640)).unwrap();
        assert!(matches!(read_private(&p, 16), Err(FsError::Unsafe(_))));
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        // A symlink is refused (O_NOFOLLOW), a directory is not a regular file.
        let link = d.join("l");
        symlink(&p, &link).unwrap();
        assert!(read_private(&link, 16).is_err());
        assert!(matches!(read_private(&d, 16), Err(FsError::Unsafe(_)) | Err(FsError::Io(_))));
        let _ = fs::remove_dir_all(&d);
    }
}
