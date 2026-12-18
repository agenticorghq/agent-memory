//! Scoped SQLite VFS wrapper for bounded-memory maintenance `VACUUM` (M18).
//!
//! Non-temporary files (`main`, `-wal`, `-shm`) forward unchanged to SQLite's default VFS.
//! Every temporary or delete-on-close file is backed exclusively by an unlinked (`nlink == 0`),
//! private (`0600`) file descriptor verified before byte 0 is written. Any open, unlink,
//! verification, or guard failure fails closed (`SQLITE_CANTOPEN`), and disk-full writes map to
//! `SQLITE_FULL` so SQLite rolls `VACUUM` back cleanly.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use rusqlite::ffi;

use crate::AnonTempHook;

pub(super) const VFS_NAME: &str = "am_anon_temp";
const VFS_NAME_C: &CStr = c"am_anon_temp";

const TEMP_FLAGS: c_int = ffi::SQLITE_OPEN_DELETEONCLOSE
    | ffi::SQLITE_OPEN_TEMP_DB
    | ffi::SQLITE_OPEN_TEMP_JOURNAL
    | ffi::SQLITE_OPEN_TRANSIENT_DB
    | ffi::SQLITE_OPEN_SUBJOURNAL;

#[derive(Clone)]
struct ScratchCtx {
    dir: PathBuf,
    hook: Option<AnonTempHook>,
    opens: Arc<AtomicU64>,
}

thread_local! {
    static ACTIVE_SCRATCH: RefCell<Option<ScratchCtx>> = const { RefCell::new(None) };
}

pub(super) struct ScratchGuard {
    prev: Option<ScratchCtx>,
    #[cfg(test)]
    opens: Arc<AtomicU64>,
}

impl ScratchGuard {
    pub(super) fn arm(dir: PathBuf, hook: Option<AnonTempHook>) -> Self {
        let opens = Arc::new(AtomicU64::new(0));
        let ctx = ScratchCtx {
            dir,
            hook,
            opens: opens.clone(),
        };
        let prev = ACTIVE_SCRATCH.with(|cell| cell.borrow_mut().replace(ctx));
        Self {
            prev,
            #[cfg(test)]
            opens,
        }
    }

    #[cfg(test)]
    pub(super) fn opens(&self) -> u64 {
        self.opens.load(Ordering::Relaxed)
    }
}

impl Drop for ScratchGuard {
    fn drop(&mut self) {
        let prev = self.prev.take();
        ACTIVE_SCRATCH.with(|cell| {
            *cell.borrow_mut() = prev;
        });
    }
}

static FALLBACK_SEQ: AtomicU64 = AtomicU64::new(1);

fn default_open_anonymous(dir: &Path) -> io::Result<File> {
    let pid = std::process::id();
    for _ in 0..32 {
        let seq = FALLBACK_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!(".am-vac-scratch-{pid}-{seq:x}"));
        let file = match OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        // Zero bytes have been written; fail closed if unlinking fails.
        std::fs::remove_file(&path)?;
        return Ok(file);
    }
    Err(io::Error::new(ErrorKind::AlreadyExists, "exhausted scratch names"))
}

fn verify_unlinked_private(file: &File) -> io::Result<()> {
    let md = file.metadata()?;
    if !md.is_file() || md.nlink() != 0 || (md.permissions().mode() & 0o077) != 0 {
        return Err(io::Error::other("scratch file is not private and unlinked"));
    }
    Ok(())
}

fn open_verified_scratch() -> io::Result<File> {
    let ctx = ACTIVE_SCRATCH
        .with(|cell| cell.borrow().clone())
        .ok_or_else(|| io::Error::other("no active anonymous scratch guard"))?;
    let file = match &ctx.hook {
        Some(hook) => (hook.0)(&ctx.dir)?,
        None => default_open_anonymous(&ctx.dir)?,
    };
    verify_unlinked_private(&file)?;
    ctx.opens.fetch_add(1, Ordering::Relaxed);
    Ok(file)
}

#[repr(C)]
struct AnonFile {
    base: ffi::sqlite3_file,
    inner: *mut FileInner,
}

struct FileInner {
    file: File,
    lock: c_int,
}

fn is_disk_full(err: &io::Error) -> bool {
    err.kind() == ErrorKind::StorageFull || matches!(err.raw_os_error(), Some(28 | 69 | 122))
}

unsafe fn inner_mut<'a>(p_file: *mut ffi::sqlite3_file) -> Option<&'a mut FileInner> {
    if p_file.is_null() {
        return None;
    }
    let af = p_file.cast::<AnonFile>();
    // SAFETY: `p_file` was initialized by `vfs_open` with `ANON_IO_METHODS`, so it points to a valid `AnonFile`.
    let inner = unsafe { (*af).inner };
    if inner.is_null() {
        return None;
    }
    // SAFETY: `inner` was created by `Box::into_raw` in `vfs_open` and remains live until `io_close`.
    Some(unsafe { &mut *inner })
}

unsafe extern "C" fn io_close(p_file: *mut ffi::sqlite3_file) -> c_int {
    catch_unwind(AssertUnwindSafe(|| {
        if p_file.is_null() {
            return ffi::SQLITE_OK;
        }
        let af = p_file.cast::<AnonFile>();
        // SAFETY: `p_file` is an `AnonFile` initialized by `vfs_open`; taking `inner` once and clearing `pMethods` prevents double-free.
        let inner = unsafe {
            let ptr = (*af).inner;
            (*af).inner = ptr::null_mut();
            (*af).base.pMethods = ptr::null();
            ptr
        };
        if !inner.is_null() {
            // SAFETY: `inner` was allocated with `Box::into_raw` in `vfs_open` and is reclaimed here exactly once.
            let boxed = unsafe { Box::from_raw(inner) };
            let _ = boxed.file.set_len(0);
        }
        ffi::SQLITE_OK
    }))
    .unwrap_or(ffi::SQLITE_IOERR_CLOSE)
}

unsafe extern "C" fn io_read(p_file: *mut ffi::sqlite3_file, z_buf: *mut c_void, i_amt: c_int, i_ofst: ffi::sqlite3_int64) -> c_int {
    catch_unwind(AssertUnwindSafe(|| {
        if z_buf.is_null() || i_amt < 0 || i_ofst < 0 {
            return ffi::SQLITE_IOERR_READ;
        }
        // SAFETY: `p_file` is a live `AnonFile` passed by SQLite.
        let Some(inner) = (unsafe { inner_mut(p_file) }) else {
            return ffi::SQLITE_IOERR_READ;
        };
        let amt = i_amt as usize;
        // SAFETY: SQLite guarantees `z_buf` is valid for writing `i_amt` bytes.
        let buf = unsafe { std::slice::from_raw_parts_mut(z_buf.cast::<u8>(), amt) };
        let mut done = 0usize;
        let base = i_ofst as u64;
        while done < amt {
            match inner.file.read_at(&mut buf[done..], base + done as u64) {
                Ok(0) => {
                    buf[done..].fill(0);
                    return ffi::SQLITE_IOERR_SHORT_READ;
                }
                Ok(n) => done += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return ffi::SQLITE_IOERR_READ,
            }
        }
        ffi::SQLITE_OK
    }))
    .unwrap_or(ffi::SQLITE_IOERR_READ)
}

unsafe extern "C" fn io_write(p_file: *mut ffi::sqlite3_file, z_buf: *const c_void, i_amt: c_int, i_ofst: ffi::sqlite3_int64) -> c_int {
    catch_unwind(AssertUnwindSafe(|| {
        if z_buf.is_null() || i_amt < 0 || i_ofst < 0 {
            return ffi::SQLITE_IOERR_WRITE;
        }
        // SAFETY: `p_file` is a live `AnonFile` passed by SQLite.
        let Some(inner) = (unsafe { inner_mut(p_file) }) else {
            return ffi::SQLITE_IOERR_WRITE;
        };
        let amt = i_amt as usize;
        // SAFETY: SQLite guarantees `z_buf` is valid for reading `i_amt` bytes.
        let buf = unsafe { std::slice::from_raw_parts(z_buf.cast::<u8>(), amt) };
        let mut done = 0usize;
        let base = i_ofst as u64;
        while done < amt {
            match inner.file.write_at(&buf[done..], base + done as u64) {
                Ok(0) => return ffi::SQLITE_FULL,
                Ok(n) => done += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if is_disk_full(&e) => return ffi::SQLITE_FULL,
                Err(_) => return ffi::SQLITE_IOERR_WRITE,
            }
        }
        ffi::SQLITE_OK
    }))
    .unwrap_or(ffi::SQLITE_IOERR_WRITE)
}

unsafe extern "C" fn io_truncate(p_file: *mut ffi::sqlite3_file, size: ffi::sqlite3_int64) -> c_int {
    catch_unwind(AssertUnwindSafe(|| {
        if size < 0 {
            return ffi::SQLITE_IOERR_TRUNCATE;
        }
        // SAFETY: `p_file` is a live `AnonFile` passed by SQLite.
        let Some(inner) = (unsafe { inner_mut(p_file) }) else {
            return ffi::SQLITE_IOERR_TRUNCATE;
        };
        match inner.file.set_len(size as u64) {
            Ok(()) => ffi::SQLITE_OK,
            Err(_) => ffi::SQLITE_IOERR_TRUNCATE,
        }
    }))
    .unwrap_or(ffi::SQLITE_IOERR_TRUNCATE)
}

unsafe extern "C" fn io_sync(_p_file: *mut ffi::sqlite3_file, _flags: c_int) -> c_int {
    ffi::SQLITE_OK
}

unsafe extern "C" fn io_file_size(p_file: *mut ffi::sqlite3_file, p_size: *mut ffi::sqlite3_int64) -> c_int {
    catch_unwind(AssertUnwindSafe(|| {
        if p_size.is_null() {
            return ffi::SQLITE_IOERR_FSTAT;
        }
        // SAFETY: `p_file` is a live `AnonFile` passed by SQLite.
        let Some(inner) = (unsafe { inner_mut(p_file) }) else {
            return ffi::SQLITE_IOERR_FSTAT;
        };
        let Ok(md) = inner.file.metadata() else {
            return ffi::SQLITE_IOERR_FSTAT;
        };
        let Ok(len) = ffi::sqlite3_int64::try_from(md.len()) else {
            return ffi::SQLITE_IOERR_FSTAT;
        };
        // SAFETY: `p_size` was checked non-null and points to SQLite's output slot.
        unsafe { *p_size = len };
        ffi::SQLITE_OK
    }))
    .unwrap_or(ffi::SQLITE_IOERR_FSTAT)
}

unsafe extern "C" fn io_lock(p_file: *mut ffi::sqlite3_file, lock: c_int) -> c_int {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `p_file` is a live `AnonFile` passed by SQLite.
        if let Some(inner) = unsafe { inner_mut(p_file) } {
            inner.lock = lock;
            ffi::SQLITE_OK
        } else {
            ffi::SQLITE_IOERR_LOCK
        }
    }))
    .unwrap_or(ffi::SQLITE_IOERR_LOCK)
}

unsafe extern "C" fn io_unlock(p_file: *mut ffi::sqlite3_file, lock: c_int) -> c_int {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `p_file` is a live `AnonFile` passed by SQLite.
        if let Some(inner) = unsafe { inner_mut(p_file) } {
            inner.lock = lock;
            ffi::SQLITE_OK
        } else {
            ffi::SQLITE_IOERR_UNLOCK
        }
    }))
    .unwrap_or(ffi::SQLITE_IOERR_UNLOCK)
}

unsafe extern "C" fn io_check_reserved_lock(_p_file: *mut ffi::sqlite3_file, p_res_out: *mut c_int) -> c_int {
    if !p_res_out.is_null() {
        // SAFETY: `p_res_out` was checked non-null and points to SQLite's output `c_int`.
        unsafe { *p_res_out = 0 };
    }
    ffi::SQLITE_OK
}

unsafe extern "C" fn io_file_control(_p_file: *mut ffi::sqlite3_file, op: c_int, _p_arg: *mut c_void) -> c_int {
    match op {
        ffi::SQLITE_FCNTL_SIZE_HINT | ffi::SQLITE_FCNTL_CHUNK_SIZE | ffi::SQLITE_FCNTL_SYNC | ffi::SQLITE_FCNTL_COMMIT_PHASETWO => {
            ffi::SQLITE_OK
        }
        _ => ffi::SQLITE_NOTFOUND,
    }
}

unsafe extern "C" fn io_sector_size(_p_file: *mut ffi::sqlite3_file) -> c_int {
    4096
}

unsafe extern "C" fn io_device_characteristics(_p_file: *mut ffi::sqlite3_file) -> c_int {
    0
}

static ANON_IO_METHODS: ffi::sqlite3_io_methods = ffi::sqlite3_io_methods {
    iVersion: 1,
    xClose: Some(io_close),
    xRead: Some(io_read),
    xWrite: Some(io_write),
    xTruncate: Some(io_truncate),
    xSync: Some(io_sync),
    xFileSize: Some(io_file_size),
    xLock: Some(io_lock),
    xUnlock: Some(io_unlock),
    xCheckReservedLock: Some(io_check_reserved_lock),
    xFileControl: Some(io_file_control),
    xSectorSize: Some(io_sector_size),
    xDeviceCharacteristics: Some(io_device_characteristics),
    xShmMap: None,
    xShmLock: None,
    xShmBarrier: None,
    xShmUnmap: None,
    xFetch: None,
    xUnfetch: None,
};

unsafe fn parent_vfs(vfs: *mut ffi::sqlite3_vfs) -> *mut ffi::sqlite3_vfs {
    // SAFETY: `vfs` is our registered `sqlite3_vfs`, whose `pAppData` holds the parent `sqlite3_vfs` pointer.
    unsafe { (*vfs).pAppData.cast::<ffi::sqlite3_vfs>() }
}

unsafe extern "C" fn vfs_open(
    vfs: *mut ffi::sqlite3_vfs,
    z_name: ffi::sqlite3_filename,
    p_file: *mut ffi::sqlite3_file,
    flags: c_int,
    p_out_flags: *mut c_int,
) -> c_int {
    catch_unwind(AssertUnwindSafe(|| {
        if p_file.is_null() {
            return ffi::SQLITE_CANTOPEN;
        }
        // SAFETY: `z_name` is either null or a valid NUL-terminated C string supplied by SQLite.
        let empty_name = z_name.is_null() || unsafe { *z_name } == 0;
        let is_temp = empty_name || (flags & TEMP_FLAGS) != 0;
        if !is_temp {
            // SAFETY: `vfs` is our registered VFS and its parent VFS pointer lives in `pAppData`.
            let parent = unsafe { parent_vfs(vfs) };
            // SAFETY: `parent` is SQLite's live default VFS; read its `xOpen` function pointer.
            let open = unsafe { (*parent).xOpen };
            return match open {
                // SAFETY: forwarding non-temp opens directly to the parent VFS with identical SQLite arguments.
                Some(open) => unsafe { open(parent, z_name, p_file, flags, p_out_flags) },
                None => ffi::SQLITE_CANTOPEN,
            };
        }
        // SAFETY: SQLite requires `pMethods = NULL` on failed opens so `xClose` is not invoked.
        unsafe { (*p_file).pMethods = ptr::null() };
        let Ok(file) = open_verified_scratch() else {
            return ffi::SQLITE_CANTOPEN;
        };
        let inner = Box::into_raw(Box::new(FileInner { file, lock: 0 }));
        let af = p_file.cast::<AnonFile>();
        // SAFETY: `szOsFile >= size_of::<AnonFile>()`, so `p_file` has room for `AnonFile`.
        unsafe {
            (*af).inner = inner;
            (*af).base.pMethods = &ANON_IO_METHODS;
            if !p_out_flags.is_null() {
                *p_out_flags = flags & (ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_CREATE | TEMP_FLAGS);
            }
        }
        ffi::SQLITE_OK
    }))
    .unwrap_or(ffi::SQLITE_CANTOPEN)
}

unsafe extern "C" fn vfs_delete(vfs: *mut ffi::sqlite3_vfs, z_name: *const c_char, sync_dir: c_int) -> c_int {
    // SAFETY: forwarding to the parent VFS stored in `pAppData`.
    let parent = unsafe { parent_vfs(vfs) };
    // SAFETY: reading `xDelete` from SQLite's live default VFS.
    let f = unsafe { (*parent).xDelete };
    match f {
        // SAFETY: invoking parent's `xDelete` with valid SQLite arguments.
        Some(f) => unsafe { f(parent, z_name, sync_dir) },
        None => ffi::SQLITE_OK,
    }
}

unsafe extern "C" fn vfs_access(vfs: *mut ffi::sqlite3_vfs, z_name: *const c_char, flags: c_int, p_res_out: *mut c_int) -> c_int {
    // SAFETY: forwarding to the parent VFS stored in `pAppData`.
    let parent = unsafe { parent_vfs(vfs) };
    // SAFETY: reading `xAccess` from SQLite's live default VFS.
    let f = unsafe { (*parent).xAccess };
    match f {
        // SAFETY: invoking parent's `xAccess` with valid SQLite arguments.
        Some(f) => unsafe { f(parent, z_name, flags, p_res_out) },
        None => ffi::SQLITE_IOERR_ACCESS,
    }
}

unsafe extern "C" fn vfs_full_pathname(vfs: *mut ffi::sqlite3_vfs, z_name: *const c_char, n_out: c_int, z_out: *mut c_char) -> c_int {
    // SAFETY: forwarding to the parent VFS stored in `pAppData`.
    let parent = unsafe { parent_vfs(vfs) };
    // SAFETY: reading `xFullPathname` from SQLite's live default VFS.
    let f = unsafe { (*parent).xFullPathname };
    match f {
        // SAFETY: invoking parent's `xFullPathname` with valid SQLite arguments.
        Some(f) => unsafe { f(parent, z_name, n_out, z_out) },
        None => ffi::SQLITE_CANTOPEN,
    }
}

unsafe extern "C" fn vfs_dlopen(vfs: *mut ffi::sqlite3_vfs, z_filename: *const c_char) -> *mut c_void {
    // SAFETY: forwarding to the parent VFS stored in `pAppData`.
    let parent = unsafe { parent_vfs(vfs) };
    // SAFETY: reading `xDlOpen` from SQLite's live default VFS.
    let f = unsafe { (*parent).xDlOpen };
    match f {
        // SAFETY: invoking parent's `xDlOpen` with valid SQLite arguments.
        Some(f) => unsafe { f(parent, z_filename) },
        None => ptr::null_mut(),
    }
}

unsafe extern "C" fn vfs_dlerror(vfs: *mut ffi::sqlite3_vfs, n_byte: c_int, z_err_msg: *mut c_char) {
    // SAFETY: forwarding to the parent VFS stored in `pAppData`.
    let parent = unsafe { parent_vfs(vfs) };
    // SAFETY: reading `xDlError` from SQLite's live default VFS.
    if let Some(f) = unsafe { (*parent).xDlError } {
        // SAFETY: parent's `xDlError` receives valid SQLite buffer parameters.
        unsafe { f(parent, n_byte, z_err_msg) };
    }
}

unsafe extern "C" fn vfs_dlsym(
    vfs: *mut ffi::sqlite3_vfs,
    handle: *mut c_void,
    z_symbol: *const c_char,
) -> Option<unsafe extern "C" fn(*mut ffi::sqlite3_vfs, *mut c_void, *const c_char)> {
    // SAFETY: forwarding to the parent VFS stored in `pAppData`.
    let parent = unsafe { parent_vfs(vfs) };
    // SAFETY: reading `xDlSym` from SQLite's live default VFS.
    let f = unsafe { (*parent).xDlSym };
    match f {
        // SAFETY: invoking parent's `xDlSym` with valid SQLite arguments.
        Some(f) => unsafe { f(parent, handle, z_symbol) },
        None => None,
    }
}

unsafe extern "C" fn vfs_dlclose(vfs: *mut ffi::sqlite3_vfs, handle: *mut c_void) {
    // SAFETY: forwarding to the parent VFS stored in `pAppData`.
    let parent = unsafe { parent_vfs(vfs) };
    // SAFETY: reading `xDlClose` from SQLite's live default VFS.
    if let Some(f) = unsafe { (*parent).xDlClose } {
        // SAFETY: parent's `xDlClose` receives valid handle.
        unsafe { f(parent, handle) };
    }
}

unsafe extern "C" fn vfs_randomness(vfs: *mut ffi::sqlite3_vfs, n_byte: c_int, z_out: *mut c_char) -> c_int {
    // SAFETY: forwarding to the parent VFS stored in `pAppData`.
    let parent = unsafe { parent_vfs(vfs) };
    // SAFETY: reading `xRandomness` from SQLite's live default VFS.
    let f = unsafe { (*parent).xRandomness };
    match f {
        // SAFETY: invoking parent's `xRandomness` with valid SQLite arguments.
        Some(f) => unsafe { f(parent, n_byte, z_out) },
        None => 0,
    }
}

unsafe extern "C" fn vfs_sleep(vfs: *mut ffi::sqlite3_vfs, microseconds: c_int) -> c_int {
    // SAFETY: forwarding to the parent VFS stored in `pAppData`.
    let parent = unsafe { parent_vfs(vfs) };
    // SAFETY: reading `xSleep` from SQLite's live default VFS.
    let f = unsafe { (*parent).xSleep };
    match f {
        // SAFETY: invoking parent's `xSleep` with valid SQLite arguments.
        Some(f) => unsafe { f(parent, microseconds) },
        None => 0,
    }
}

unsafe extern "C" fn vfs_current_time(vfs: *mut ffi::sqlite3_vfs, p_time: *mut f64) -> c_int {
    // SAFETY: forwarding to the parent VFS stored in `pAppData`.
    let parent = unsafe { parent_vfs(vfs) };
    // SAFETY: reading `xCurrentTime` from SQLite's live default VFS.
    let f = unsafe { (*parent).xCurrentTime };
    match f {
        // SAFETY: invoking parent's `xCurrentTime` with valid SQLite arguments.
        Some(f) => unsafe { f(parent, p_time) },
        None => ffi::SQLITE_ERROR,
    }
}

unsafe extern "C" fn vfs_get_last_error(vfs: *mut ffi::sqlite3_vfs, n_buf: c_int, z_buf: *mut c_char) -> c_int {
    // SAFETY: forwarding to the parent VFS stored in `pAppData`.
    let parent = unsafe { parent_vfs(vfs) };
    // SAFETY: reading `xGetLastError` from SQLite's live default VFS.
    let f = unsafe { (*parent).xGetLastError };
    match f {
        // SAFETY: invoking parent's `xGetLastError` with valid SQLite arguments.
        Some(f) => unsafe { f(parent, n_buf, z_buf) },
        None => 0,
    }
}

unsafe extern "C" fn vfs_current_time_int64(vfs: *mut ffi::sqlite3_vfs, p_time: *mut ffi::sqlite3_int64) -> c_int {
    // SAFETY: forwarding to the parent VFS stored in `pAppData`.
    let parent = unsafe { parent_vfs(vfs) };
    // SAFETY: reading `xCurrentTimeInt64` from SQLite's live default VFS.
    let f = unsafe { (*parent).xCurrentTimeInt64 };
    match f {
        // SAFETY: invoking parent's `xCurrentTimeInt64` with valid SQLite arguments.
        Some(f) => unsafe { f(parent, p_time) },
        None => ffi::SQLITE_ERROR,
    }
}

/// Registers the scoped `"am_anon_temp"` VFS once (non-default, so ordinary connections are unaffected).
pub(super) fn register() -> Result<(), rusqlite::Error> {
    static REGISTERED: OnceLock<Result<(), c_int>> = OnceLock::new();
    let res = *REGISTERED.get_or_init(|| {
        // SAFETY: `sqlite3_initialize` is idempotent and prepares SQLite's built-in default VFS.
        let init_rc = unsafe { ffi::sqlite3_initialize() };
        if init_rc != ffi::SQLITE_OK {
            return Err(init_rc);
        }
        // SAFETY: passing null queries SQLite's default VFS pointer, which lives for the process lifetime.
        let parent = unsafe { ffi::sqlite3_vfs_find(ptr::null()) };
        if parent.is_null() {
            return Err(ffi::SQLITE_ERROR);
        }
        // SAFETY: `parent` was checked non-null and points to SQLite's static default VFS descriptor.
        let (parent_ver, parent_sz, parent_mx) = unsafe { ((*parent).iVersion, (*parent).szOsFile, (*parent).mxPathname) };
        let vfs = Box::new(ffi::sqlite3_vfs {
            iVersion: parent_ver.min(2),
            szOsFile: parent_sz.max(std::mem::size_of::<AnonFile>() as c_int),
            mxPathname: parent_mx,
            pNext: ptr::null_mut(),
            zName: VFS_NAME_C.as_ptr(),
            pAppData: parent.cast::<c_void>(),
            xOpen: Some(vfs_open),
            xDelete: Some(vfs_delete),
            xAccess: Some(vfs_access),
            xFullPathname: Some(vfs_full_pathname),
            xDlOpen: Some(vfs_dlopen),
            xDlError: Some(vfs_dlerror),
            xDlSym: Some(vfs_dlsym),
            xDlClose: Some(vfs_dlclose),
            xRandomness: Some(vfs_randomness),
            xSleep: Some(vfs_sleep),
            xCurrentTime: Some(vfs_current_time),
            xGetLastError: Some(vfs_get_last_error),
            xCurrentTimeInt64: (parent_ver >= 2).then_some(vfs_current_time_int64),
            xSetSystemCall: None,
            xGetSystemCall: None,
            xNextSystemCall: None,
        });
        let raw = Box::into_raw(vfs);
        // SAFETY: `raw` is a leaked heap allocation that stays valid for the lifetime of the process; `makeDflt = 0`.
        let rc = unsafe { ffi::sqlite3_vfs_register(raw, 0) };
        if rc != ffi::SQLITE_OK {
            // SAFETY: registration failed, so SQLite retains no pointer to `raw`.
            let _ = unsafe { Box::from_raw(raw) };
            return Err(rc);
        }
        Ok(())
    });
    res.map_err(|code| rusqlite::Error::SqliteFailure(ffi::Error::new(code), Some("register am_anon_temp VFS".into())))
}
