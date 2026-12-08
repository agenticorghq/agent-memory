//! Every libc call of the platform crate, wrapped in a safe function. This is the crate's only
//! file with `unsafe` (listed in `.github/unsafe.allow`); each block carries its `SAFETY:` note.
#![allow(unsafe_code)]

use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

fn cvt(rc: libc::c_int) -> io::Result<()> {
    if rc == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// The effective user id of this process.
pub fn effective_uid() -> u32 {
    // SAFETY: geteuid has no arguments and cannot fail.
    unsafe { libc::geteuid() }
}

/// Who is on the other end of a Unix-domain socket: `(uid, gid, pid)`.
#[cfg(target_os = "linux")]
pub fn peer_cred(fd: RawFd) -> io::Result<(u32, u32, Option<i32>)> {
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: getsockopt writes at most `len` bytes into `cred`, a properly sized and aligned
    // `ucred`; `fd` is a socket the caller keeps open for the call.
    let rc = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            std::ptr::addr_of_mut!(cred).cast::<libc::c_void>(),
            &mut len,
        )
    };
    cvt(rc)?;
    Ok((cred.uid, cred.gid, Some(cred.pid)))
}

/// Who is on the other end of a Unix-domain socket: `(uid, gid, pid)`.
#[cfg(target_os = "macos")]
pub fn peer_cred(fd: RawFd) -> io::Result<(u32, u32, Option<i32>)> {
    let (mut uid, mut gid): (libc::uid_t, libc::gid_t) = (0, 0);
    // SAFETY: getpeereid writes one uid and one gid through valid pointers; `fd` is a socket the
    // caller keeps open for the call.
    let rc = unsafe { libc::getpeereid(fd, &mut uid, &mut gid) };
    cvt(rc)?;
    Ok((uid, gid, None))
}

/// `flock(LOCK_EX | LOCK_NB)`: `Ok(true)` when taken, `Ok(false)` when another holder has it.
pub fn flock_exclusive_nonblocking(fd: RawFd) -> io::Result<bool> {
    // SAFETY: flock takes a file descriptor and flags; `fd` is open for the call.
    let rc = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        return Ok(true);
    }
    let e = io::Error::last_os_error();
    if e.raw_os_error() == Some(libc::EWOULDBLOCK) {
        Ok(false)
    } else {
        Err(e)
    }
}

/// Renames `from` to `to` and fails with `AlreadyExists` when `to` exists (`renameat2` with
/// `RENAME_NOREPLACE`, `renamex_np` with `RENAME_EXCL` on macOS), atomically.
pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    let a = CString::new(from.as_os_str().as_bytes()).map_err(|_| io::ErrorKind::InvalidInput)?;
    let b = CString::new(to.as_os_str().as_bytes()).map_err(|_| io::ErrorKind::InvalidInput)?;
    #[cfg(target_os = "linux")]
    // SAFETY: both pointers are NUL-terminated C strings that outlive the call.
    let rc = unsafe { libc::renameat2(libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), libc::RENAME_NOREPLACE) };
    #[cfg(target_os = "macos")]
    // SAFETY: both pointers are NUL-terminated C strings that outlive the call.
    let rc = unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_EXCL) };
    if rc == 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    if e.raw_os_error() == Some(libc::EEXIST) {
        Err(io::ErrorKind::AlreadyExists.into())
    } else {
        Err(e)
    }
}

/// `SO_KEEPALIVE` with the given idle time in seconds (protocol G8: 60 s on TLS connections).
pub fn tcp_keepalive(fd: RawFd, idle_s: u32) -> io::Result<()> {
    fn set(fd: RawFd, level: libc::c_int, name: libc::c_int, value: libc::c_int) -> io::Result<()> {
        // SAFETY: setsockopt reads `size_of::<c_int>()` bytes from `value`, a live local.
        let rc = unsafe {
            libc::setsockopt(
                fd,
                level,
                name,
                std::ptr::addr_of!(value).cast::<libc::c_void>(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        cvt(rc)
    }
    set(fd, libc::SOL_SOCKET, libc::SO_KEEPALIVE, 1)?;
    #[cfg(target_os = "linux")]
    set(fd, libc::IPPROTO_TCP, libc::TCP_KEEPIDLE, idle_s as libc::c_int)?;
    #[cfg(target_os = "macos")]
    set(fd, libc::IPPROTO_TCP, libc::TCP_KEEPALIVE, idle_s as libc::c_int)?;
    Ok(())
}

/// How many SIGTERM or SIGINT have arrived.
static TERMINATIONS: AtomicU32 = AtomicU32::new(0);

extern "C" fn on_termination(_signal: libc::c_int) {
    // Only an atomic add: async-signal-safe.
    TERMINATIONS.fetch_add(1, Ordering::SeqCst);
}

/// Installs the SIGTERM and SIGINT handlers that count requests (see [`termination_requests`]).
pub fn install_termination_handlers() -> io::Result<()> {
    for signal in [libc::SIGTERM, libc::SIGINT] {
        // SAFETY: a zeroed `sigaction` is a valid starting value; the handler is an
        // `extern "C" fn(c_int)` that only performs an atomic add, which is async-signal-safe;
        // the mask is initialised by sigemptyset before sigaction reads it.
        let rc = unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_termination as extern "C" fn(libc::c_int) as usize;
            action.sa_flags = 0;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(signal, &action, std::ptr::null_mut())
        };
        cvt(rc)?;
    }
    Ok(())
}

/// The number of termination signals received since the handlers were installed.
pub fn termination_requests() -> u32 {
    TERMINATIONS.load(Ordering::SeqCst)
}

/// A raw descriptor of anything the caller keeps open (for the wrappers above).
pub fn raw_fd(f: &impl AsRawFd) -> RawFd {
    f.as_raw_fd()
}
