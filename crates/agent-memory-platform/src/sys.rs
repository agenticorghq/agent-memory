//! Every libc call of the platform crate, wrapped in a safe function. This is the crate's only
//! file with `unsafe` (listed in `.github/unsafe.allow`); each block carries its `SAFETY:` note.
#![allow(unsafe_code)]

use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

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

// ---- the kernel user keyring (access 6.4, AC-16) --------------------------------------------------
//
// Raw `add_key` and `keyctl` calls (no crate): a cache of access tokens in the user keyring `@u`,
// each key with a timeout equal to the token's remaining lifetime. Docker's default seccomp profile
// answers `EPERM`; a full quota answers `EDQUOT`; the callers fall back to a file.

/// `KEY_SPEC_USER_KEYRING`.
#[cfg(target_os = "linux")]
const KEY_SPEC_USER_KEYRING: libc::c_long = -4;
#[cfg(target_os = "linux")]
const KEYCTL_REVOKE: libc::c_long = 3;
#[cfg(target_os = "linux")]
const KEYCTL_SEARCH: libc::c_long = 10;
#[cfg(target_os = "linux")]
const KEYCTL_READ: libc::c_long = 11;
#[cfg(target_os = "linux")]
const KEYCTL_SET_TIMEOUT: libc::c_long = 15;

/// Adds (or replaces) a `user` key `desc` with `payload` in `@u`, expiring in `timeout_s` seconds.
#[cfg(target_os = "linux")]
pub fn keyring_add(desc: &str, payload: &[u8], timeout_s: u32) -> io::Result<()> {
    let desc = CString::new(desc).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    // SAFETY: add_key reads the NUL-terminated type and description and `payload.len()` bytes of
    // `payload`, all valid for the call; the keyring is a special id, not a pointer.
    let id = unsafe {
        libc::syscall(
            libc::SYS_add_key,
            c"user".as_ptr(),
            desc.as_ptr(),
            payload.as_ptr(),
            payload.len(),
            KEY_SPEC_USER_KEYRING,
        )
    };
    if id == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: keyctl(SET_TIMEOUT) takes a key id and a number of seconds; no pointers.
    let rc = unsafe { libc::syscall(libc::SYS_keyctl, KEYCTL_SET_TIMEOUT, id, libc::c_ulong::from(timeout_s)) };
    if rc == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The payload of the `user` key `desc` in `@u`; `Ok(None)` when there is none, or it expired or was
/// revoked (`ENOKEY`, `EKEYEXPIRED`, `EKEYREVOKED`).
#[cfg(target_os = "linux")]
pub fn keyring_read(desc: &str) -> io::Result<Option<Vec<u8>>> {
    let desc = CString::new(desc).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let gone = |e: &io::Error| matches!(e.raw_os_error(), Some(libc::ENOKEY | libc::EKEYEXPIRED | libc::EKEYREVOKED));
    // SAFETY: keyctl(SEARCH) reads two NUL-terminated strings valid for the call.
    let id = unsafe {
        libc::syscall(
            libc::SYS_keyctl,
            KEYCTL_SEARCH,
            KEY_SPEC_USER_KEYRING,
            c"user".as_ptr(),
            desc.as_ptr(),
            0 as libc::c_long,
        )
    };
    if id == -1 {
        let e = io::Error::last_os_error();
        return if gone(&e) { Ok(None) } else { Err(e) };
    }
    let mut buf = vec![0u8; 1024];
    // SAFETY: keyctl(READ) writes at most `buf.len()` bytes into `buf`.
    let n = unsafe { libc::syscall(libc::SYS_keyctl, KEYCTL_READ, id, buf.as_mut_ptr(), buf.len()) };
    if n == -1 {
        let e = io::Error::last_os_error();
        return if gone(&e) { Ok(None) } else { Err(e) };
    }
    buf.truncate((n as usize).min(1024));
    Ok(Some(buf))
}

/// Revokes the key `desc` (a missing key is not an error).
#[cfg(target_os = "linux")]
pub fn keyring_remove(desc: &str) -> io::Result<()> {
    let desc = CString::new(desc).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    // SAFETY: as in keyring_read.
    let id = unsafe {
        libc::syscall(
            libc::SYS_keyctl,
            KEYCTL_SEARCH,
            KEY_SPEC_USER_KEYRING,
            c"user".as_ptr(),
            desc.as_ptr(),
            0 as libc::c_long,
        )
    };
    if id == -1 {
        let e = io::Error::last_os_error();
        return if matches!(e.raw_os_error(), Some(libc::ENOKEY | libc::EKEYEXPIRED | libc::EKEYREVOKED)) {
            Ok(())
        } else {
            Err(e)
        };
    }
    // SAFETY: keyctl(REVOKE) takes a key id.
    let rc = unsafe { libc::syscall(libc::SYS_keyctl, KEYCTL_REVOKE, id) };
    cvt(if rc == -1 { -1 } else { 0 })
}

#[cfg(not(target_os = "linux"))]
pub fn keyring_add(_desc: &str, _payload: &[u8], _timeout_s: u32) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

#[cfg(not(target_os = "linux"))]
pub fn keyring_read(_desc: &str) -> io::Result<Option<Vec<u8>>> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

#[cfg(not(target_os = "linux"))]
pub fn keyring_remove(_desc: &str) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

/// `RLIMIT_NOFILE` as `(soft, hard)`; `u64::MAX` stands for unlimited.
#[allow(clippy::unnecessary_cast)] // rlim_t is u64 on 64-bit Linux and a narrower type elsewhere
pub fn nofile_limits() -> io::Result<(u64, u64)> {
    let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: getrlimit writes a `rlimit` through the pointer, which is valid for the call.
    cvt(unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) })?;
    let up = |v: libc::rlim_t| if v == libc::RLIM_INFINITY { u64::MAX } else { v as u64 };
    Ok((up(lim.rlim_cur), up(lim.rlim_max)))
}

/// Raises the soft `RLIMIT_NOFILE` to the hard limit (the server does at start, storage §7.2);
/// returns the soft limit in force afterwards. On macOS the soft limit is capped at `OPEN_MAX`.
#[allow(clippy::unnecessary_cast)]
pub fn raise_nofile_to_hard() -> io::Result<u64> {
    let (soft, hard) = nofile_limits()?;
    if soft >= hard {
        return Ok(soft);
    }
    #[cfg(target_os = "macos")]
    let target = hard.min(10_240);
    #[cfg(not(target_os = "macos"))]
    let target = hard;
    let lim = libc::rlimit {
        rlim_cur: target as libc::rlim_t,
        rlim_max: hard as libc::rlim_t,
    };
    // SAFETY: setrlimit reads a `rlimit` through the pointer, which is valid for the call.
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &lim) } == -1 {
        return Ok(soft);
    }
    Ok(nofile_limits()?.0)
}

/// Lets the other threads of the machine go first, for the rest of this thread's life. On a machine without a free
/// core it still gets about a tenth of what they get (nice 10): work that never comes to an end only piles up.
/// Best effort: a no-op off Linux, where the call would lower the whole process.
pub fn yield_to_others() {
    #[cfg(target_os = "linux")]
    // SAFETY: setpriority takes three integers. On Linux, id 0 is the calling thread alone, and a thread may
    // always lower its own priority.
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
    }
}

/// Gives freed heap back to the OS after store evictions (`malloc_trim(0)`, glibc); a no-op
/// elsewhere. Returns whether memory was released.
pub fn malloc_trim() -> bool {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // SAFETY: malloc_trim takes a padding size and returns 0 or 1; it is safe to call at any time.
        unsafe { libc::malloc_trim(0) == 1 }
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    {
        false
    }
}

/// `posix_fadvise(WILLNEED)` on the first `len` bytes of a file (the store manager's prefetch of a
/// store's schema and FTS pages on open); best effort, a no-op where the call does not exist.
pub fn fadvise_willneed(path: &Path, len: u64) {
    #[cfg(target_os = "linux")]
    {
        if let Ok(f) = std::fs::File::open(path) {
            // SAFETY: posix_fadvise takes a descriptor open for the call, an offset and a length.
            let _ = unsafe { libc::posix_fadvise(f.as_raw_fd(), 0, len as libc::off_t, libc::POSIX_FADV_WILLNEED) };
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (path, len);
    }
}

/// Drops a file's pages from the OS page cache (`posix_fadvise(DONTNEED)` after an `fdatasync`,
/// since dirty pages stay): the fleet bench's cold opens (evaluation §5). Best effort; returns
/// whether the call was made. A no-op where the call does not exist.
pub fn fadvise_dontneed(path: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        if let Ok(f) = std::fs::File::open(path) {
            let _ = f.sync_data();
            // SAFETY: posix_fadvise takes a descriptor open for the call; offset and length 0 mean the whole file.
            return unsafe { libc::posix_fadvise(f.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) } == 0;
        }
        false
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        false
    }
}

/// `syncfs(2)`: flushes every dirty page and the metadata of the file system holding `file`
/// (design B's `syncfs` round, storage §7.3). Linux only.
pub fn syncfs(file: &std::fs::File) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: syncfs takes a descriptor that is open for the call.
        cvt(unsafe { libc::syncfs(file.as_raw_fd()) })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = file;
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(1);

fn verify_anonymous_file(file: &File) -> io::Result<()> {
    let mut st: libc::stat = {
        // SAFETY: `libc::stat` is a plain C struct; zero-initialization is valid before `fstat`.
        unsafe { std::mem::zeroed() }
    };
    // SAFETY: `file` is an open descriptor and `st` is a valid mutable `libc::stat`.
    cvt(unsafe { libc::fstat(file.as_raw_fd(), &mut st) })?;
    let is_reg = (st.st_mode & libc::S_IFMT) == libc::S_IFREG;
    let mode_ok = (st.st_mode & 0o777) == 0o600;
    if !is_reg || st.st_nlink != 0 || !mode_ok {
        return Err(io::Error::other("anonymous scratch verification failed"));
    }
    Ok(())
}

fn open_unlinked_in_dir(dir_fd: &OwnedFd) -> io::Result<File> {
    let pid = std::process::id();
    for _ in 0..32 {
        let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
        let name = format!(".am-scratch-{pid}-{seq:x}");
        let c_name = CString::new(name).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let flags = libc::O_CREAT | libc::O_EXCL | libc::O_RDWR | libc::O_CLOEXEC | libc::O_NOFOLLOW;
        // SAFETY: `dir_fd` is an open directory fd and `c_name` is a NUL-terminated path component.
        let fd = unsafe { libc::openat(dir_fd.as_raw_fd(), c_name.as_ptr(), flags, 0o600 as libc::c_uint) };
        if fd == -1 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EEXIST) {
                continue;
            }
            return Err(err);
        }
        // SAFETY: `fd` was just returned as a fresh owned file descriptor by `openat`.
        let file = unsafe { File::from_raw_fd(fd) };
        // SAFETY: `dir_fd` is open and `c_name` is the NUL-terminated entry just created with zero bytes written.
        let rc = unsafe { libc::unlinkat(dir_fd.as_raw_fd(), c_name.as_ptr(), 0) };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        verify_anonymous_file(&file)?;
        return Ok(file);
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "exhausted scratch names"))
}

/// Opens a private (`0600`), unlinked (`st_nlink == 0`) scratch file in `dir` before any byte is
/// written. On Linux uses `O_TMPFILE | O_EXCL` first and falls back to `O_CREAT | O_EXCL | O_NOFOLLOW`
/// plus mandatory `unlinkat` and `fstat` verification only when the filesystem reports `O_TMPFILE`
/// unsupported (`EOPNOTSUPP`, `EINVAL`, `EISDIR`, `ENOSYS`). Fails closed on every other error.
pub fn open_anonymous_temp(dir: &Path) -> io::Result<File> {
    let c_dir = CString::new(dir.as_os_str().as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    // SAFETY: `c_dir` is a valid NUL-terminated path; `O_DIRECTORY | O_CLOEXEC` requires no mode arg.
    let raw_dir = unsafe { libc::open(c_dir.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) };
    if raw_dir == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `raw_dir` is a fresh owned directory descriptor from `open`.
    let dir_fd = unsafe { OwnedFd::from_raw_fd(raw_dir) };

    #[cfg(target_os = "linux")]
    {
        let flags = libc::O_TMPFILE | libc::O_EXCL | libc::O_RDWR | libc::O_CLOEXEC;
        // SAFETY: `dir_fd` is an open directory fd and `c"."` is a static NUL-terminated string.
        let fd = unsafe { libc::openat(dir_fd.as_raw_fd(), c".".as_ptr(), flags, 0o600 as libc::c_uint) };
        if fd >= 0 {
            // SAFETY: `fd` is a fresh owned file descriptor returned by `openat(O_TMPFILE)`.
            let file = unsafe { File::from_raw_fd(fd) };
            verify_anonymous_file(&file)?;
            return Ok(file);
        }
        let err = io::Error::last_os_error();
        if !matches!(
            err.raw_os_error(),
            Some(libc::EOPNOTSUPP | libc::EINVAL | libc::EISDIR | libc::ENOSYS)
        ) {
            return Err(err);
        }
    }

    open_unlinked_in_dir(&dir_fd)
}
