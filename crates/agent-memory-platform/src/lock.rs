//! The single-instance lock (server and CLI §6.2): `flock` on `run/serve.lock`. The holder writes
//! its listeners into the file, so a second `serve` can say where the first one is.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use crate::sys;

/// Why the lock was not taken.
#[derive(Debug)]
pub enum LockError {
    /// Another process (or another open of this file) holds it; the text it recorded, if any.
    Held(String),
    Io(io::Error),
}

impl std::fmt::Display for LockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LockError::Held(info) if info.is_empty() => f.write_str("already serving"),
            LockError::Held(info) => write!(f, "already serving at {info}"),
            LockError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for LockError {}

/// An exclusive lock on a file, released when dropped (or when the process dies).
#[derive(Debug)]
pub struct InstanceLock {
    file: File,
}

impl InstanceLock {
    /// Takes the lock without waiting. The file is created `0600` and opened with `O_NOFOLLOW`.
    pub fn acquire(path: &Path) -> Result<InstanceLock, LockError> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(crate::fs::libc_nofollow())
            .open(path)
            .map_err(LockError::Io)?;
        match sys::flock_exclusive_nonblocking(sys::raw_fd(&file)) {
            Ok(true) => Ok(InstanceLock { file }),
            Ok(false) => {
                let mut info = String::new();
                let _ = file.read_to_string(&mut info);
                Err(LockError::Held(info.trim().to_string()))
            }
            Err(e) => Err(LockError::Io(e)),
        }
    }

    /// Records what this instance serves (the listeners), replacing what the file held.
    pub fn set_info(&mut self, text: &str) -> io::Result<()> {
        self.file.set_len(0)?;
        self.file.rewind()?;
        self.file.write_all(text.as_bytes())?;
        self.file.sync_data()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_holder_is_refused_and_told_where_the_first_serves() {
        let p = std::env::temp_dir().join(format!("am-lock-{}", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let mut first = InstanceLock::acquire(&p).unwrap();
        first.set_info("unix:/tmp/x.sock tls://127.0.0.1:7720").unwrap();
        match InstanceLock::acquire(&p) {
            Err(LockError::Held(info)) => assert_eq!(info, "unix:/tmp/x.sock tls://127.0.0.1:7720"),
            other => panic!("{other:?}"),
        }
        drop(first);
        InstanceLock::acquire(&p).unwrap();
        let _ = std::fs::remove_file(&p);
    }
}
