//! agent-memory-platform: the only OS-conditional crate (plan §3). It holds the libc calls the
//! server and the light CLI need and nothing else: peer credentials of a Unix-domain socket
//! (`SO_PEERCRED`, `getpeereid`), the single-instance `flock`, `O_NOFOLLOW` opens with the
//! private-file and directory checks of access §6.2, atomic no-replace file creation, TCP
//! keepalive and the termination signals. Every `unsafe` block is in `sys.rs`, listed in
//! `.github/unsafe.allow`, each with a `SAFETY:` comment.
#![deny(unsafe_code)]

pub mod dirs;
pub mod fs;
pub mod keystore;
pub mod lock;
pub mod signer;
mod sys;

use std::io;
use std::os::fd::AsRawFd;

pub use sys::{
    effective_uid, fadvise_dontneed, fadvise_willneed, install_termination_handlers, keyring_add, keyring_read, keyring_remove,
    malloc_trim, nofile_limits, open_anonymous_temp, raise_nofile_to_hard, syncfs, termination_requests, yield_to_others,
};

/// The process on the other end of a Unix-domain socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerCredentials {
    pub uid: u32,
    pub gid: u32,
    /// The pid where the OS reports one (Linux; not macOS' `getpeereid`).
    pub pid: Option<i32>,
}

/// The credentials of the peer of a connected Unix-domain socket (`SO_PEERCRED` on Linux,
/// `getpeereid` on macOS).
pub fn peer_credentials(socket: &impl AsRawFd) -> io::Result<PeerCredentials> {
    let (uid, gid, pid) = sys::peer_cred(socket.as_raw_fd())?;
    Ok(PeerCredentials { uid, gid, pid })
}

/// Turns TCP keepalive on with the given idle time (protocol G8).
pub fn set_tcp_keepalive(socket: &impl AsRawFd, idle_seconds: u32) -> io::Result<()> {
    sys::tcp_keepalive(socket.as_raw_fd(), idle_seconds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    #[test]
    fn peer_credentials_of_a_socket_pair_are_ours() {
        let (a, b) = UnixStream::pair().unwrap();
        let cred = peer_credentials(&a).unwrap();
        assert_eq!(cred.uid, effective_uid());
        assert_eq!(peer_credentials(&b).unwrap().uid, effective_uid());
        #[cfg(target_os = "linux")]
        assert_eq!(cred.pid, Some(std::process::id() as i32));
    }

    #[test]
    fn nofile_limit_is_readable_and_raising_is_idempotent() {
        let (soft, hard) = nofile_limits().unwrap();
        assert!(soft >= 16 && soft <= hard);
        let raised = raise_nofile_to_hard().unwrap();
        assert!(raised >= soft);
        assert_eq!(raise_nofile_to_hard().unwrap(), raised);
    }

    #[test]
    fn trim_and_fadvise_are_safe_to_call() {
        let _ = malloc_trim();
        fadvise_willneed(std::path::Path::new("/nonexistent/x"), 4096);
        fadvise_willneed(std::env::current_exe().unwrap().as_path(), 4096);
    }

    #[test]
    fn keepalive_applies_to_a_tcp_socket() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let c = std::net::TcpStream::connect(l.local_addr().unwrap()).unwrap();
        set_tcp_keepalive(&c, 60).unwrap();
    }

    #[test]
    fn anonymous_temp_is_private_unlinked_and_fails_closed() {
        use std::io::{Read, Seek, SeekFrom, Write};
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let dir = std::env::temp_dir().join(format!("am-anon-temp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();

        let mut f = open_anonymous_temp(&dir).unwrap();
        let md = f.metadata().unwrap();
        assert!(md.is_file());
        assert_eq!(md.nlink(), 0);
        assert_eq!(md.permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);

        f.write_all(b"bounded-scratch-payload").unwrap();
        f.seek(SeekFrom::Start(0)).unwrap();
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).unwrap();
        assert_eq!(buf, b"bounded-scratch-payload");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        drop(f);

        assert!(open_anonymous_temp(&dir.join("missing")).is_err());
        let plain = dir.join("not-a-dir");
        std::fs::write(&plain, b"x").unwrap();
        assert!(open_anonymous_temp(&plain).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(all(test, target_os = "linux"))]
mod keyring_tests {
    use super::*;

    #[test]
    fn the_user_keyring_round_trips_expires_and_is_removed() {
        let desc = format!("agent-memory:test:{}", std::process::id());
        match keyring_add(&desc, b"1700\namt_token", 2) {
            // Docker's default seccomp profile, or a full quota: the CLI falls back to a file.
            Err(e) if matches!(e.raw_os_error(), Some(libc::EPERM | libc::EDQUOT | libc::ENOSYS)) => return,
            other => other.unwrap(),
        }
        assert_eq!(keyring_read(&desc).unwrap().unwrap(), b"1700\namt_token");
        keyring_remove(&desc).unwrap();
        assert_eq!(keyring_read(&desc).unwrap(), None);
        keyring_remove(&desc).unwrap();
        keyring_add(&desc, b"x", 1).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2200));
        assert_eq!(keyring_read(&desc).unwrap(), None, "a key expires with the token's lifetime");
    }
}
