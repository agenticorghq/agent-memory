//! Kernel keyring as the access-token cache (access §6.4): a `user`-type key per (server, agent)
//! holding the `amt_…` token, with a timeout equal to the token's remaining lifetime.
//!
//! Two builds: raw `add_key(2)` / `keyctl(2)` through `libc::syscall` (feature `keyring`; libc is
//! already in the light CLI), or the `linux-keyutils` crate (feature `keyring-crate`).
//!
//! Commands:
//!   kr-put DESC TTL_SECONDS RING [TOKEN]   store (replaces an existing key of that description)
//!   kr-get DESC RING                       fetch: the per-call hot path
//!   kr-del DESC RING                       invalidate
//! RING: u (user), us (user-session), s (session), p (process), persistent.

#[cfg(feature = "keyring")]
mod imp {
    use std::ffi::CString;
    use std::io;

    pub const KEY_SPEC_PROCESS_KEYRING: i32 = -2;
    pub const KEY_SPEC_SESSION_KEYRING: i32 = -3;
    pub const KEY_SPEC_USER_KEYRING: i32 = -4;
    pub const KEY_SPEC_USER_SESSION_KEYRING: i32 = -5;
    const KEYCTL_INVALIDATE: libc::c_long = 21;
    const KEYCTL_SEARCH: libc::c_long = 10;
    const KEYCTL_READ: libc::c_long = 11;
    const KEYCTL_SET_TIMEOUT: libc::c_long = 15;
    const KEYCTL_GET_PERSISTENT: libc::c_long = 22;

    fn rc(r: libc::c_long) -> io::Result<libc::c_long> {
        if r < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(r)
        }
    }

    fn keyctl(op: libc::c_long, a: libc::c_long, b: libc::c_long, c: libc::c_long, d: libc::c_long) -> io::Result<libc::c_long> {
        rc(unsafe { libc::syscall(libc::SYS_keyctl, op, a, b, c, d) })
    }

    pub fn ring(name: &str) -> io::Result<i32> {
        Ok(match name {
            "u" => KEY_SPEC_USER_KEYRING,
            "us" => KEY_SPEC_USER_SESSION_KEYRING,
            "s" => KEY_SPEC_SESSION_KEYRING,
            "p" => KEY_SPEC_PROCESS_KEYRING,
            // The per-uid persistent keyring, linked into this process's keyring for the lookup.
            "persistent" => keyctl(KEYCTL_GET_PERSISTENT, -1, KEY_SPEC_PROCESS_KEYRING as libc::c_long, 0, 0)? as i32,
            _ => return Err(io::Error::new(io::ErrorKind::InvalidInput, "ring: u|us|s|p|persistent")),
        })
    }

    pub fn put(desc: &str, ttl: u32, ring: i32, token: &[u8]) -> io::Result<i32> {
        let (ty, d) = (CString::new("user").unwrap(), CString::new(desc).unwrap());
        let id = rc(unsafe { libc::syscall(libc::SYS_add_key, ty.as_ptr(), d.as_ptr(), token.as_ptr(), token.len(), ring) })?;
        keyctl(KEYCTL_SET_TIMEOUT, id, ttl as libc::c_long, 0, 0)?;
        Ok(id as i32)
    }

    pub fn search(desc: &str, ring: i32) -> io::Result<i32> {
        let (ty, d) = (CString::new("user").unwrap(), CString::new(desc).unwrap());
        Ok(keyctl(KEYCTL_SEARCH, ring as libc::c_long, ty.as_ptr() as libc::c_long, d.as_ptr() as libc::c_long, 0)? as i32)
    }

    pub fn get(desc: &str, ring: i32) -> io::Result<Vec<u8>> {
        let id = search(desc, ring)?;
        let mut buf = vec![0u8; 128];
        loop {
            let n = keyctl(KEYCTL_READ, id as libc::c_long, buf.as_mut_ptr() as libc::c_long, buf.len() as libc::c_long, 0)? as usize;
            if n <= buf.len() {
                buf.truncate(n);
                return Ok(buf);
            }
            buf.resize(n, 0);
        }
    }

    pub fn del(desc: &str, ring: i32) -> io::Result<()> {
        let id = search(desc, ring)?;
        keyctl(KEYCTL_INVALIDATE, id as libc::c_long, 0, 0, 0).map(|_| ())
    }
}

#[cfg(all(feature = "keyring-crate", not(feature = "keyring")))]
mod imp {
    use linux_keyutils::{KeyRing, KeyRingIdentifier};
    use std::io;

    fn e(x: linux_keyutils::KeyError) -> io::Error {
        io::Error::other(format!("{x:?}"))
    }

    pub fn ring(name: &str) -> io::Result<KeyRing> {
        let id = match name {
            "u" => KeyRingIdentifier::User,
            "us" => KeyRingIdentifier::UserSession,
            "s" => KeyRingIdentifier::Session,
            "p" => KeyRingIdentifier::Process,
            "persistent" => {
                return KeyRing::get_persistent(KeyRingIdentifier::Process).map_err(e);
            }
            _ => return Err(io::Error::new(io::ErrorKind::InvalidInput, "ring: u|us|s|p|persistent")),
        };
        KeyRing::from_special_id(id, false).map_err(e)
    }

    pub fn put(desc: &str, ttl: u32, ring: KeyRing, token: &[u8]) -> io::Result<i32> {
        let k = ring.add_key(desc, token).map_err(e)?;
        k.set_timeout(ttl as usize).map_err(e)?;
        Ok(k.get_id().0)
    }

    pub fn get(desc: &str, ring: KeyRing) -> io::Result<Vec<u8>> {
        let k = ring.search(desc).map_err(e)?;
        let mut buf = [0u8; 256];
        let n = k.read(&mut buf).map_err(e)?;
        Ok(buf[..n].to_vec())
    }

    pub fn del(desc: &str, ring: KeyRing) -> io::Result<()> {
        ring.search(desc).map_err(e)?.invalidate().map_err(e)
    }
}

pub fn cli(cmd: &str, args: &[String], t: &mut crate::Trace) -> i32 {
    let desc = args.first().map(String::as_str).unwrap_or_else(|| crate::die(cmd, "need a key description"));
    match cmd {
        "kr-put" => {
            let ttl: u32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or_else(|| crate::die(cmd, "need TTL_SECONDS"));
            let ring = imp::ring(args.get(2).map(String::as_str).unwrap_or("u")).unwrap_or_else(|e| crate::die(cmd, e));
            // A token shaped like the real one: amt_ + base64url of 32 bytes (43 characters).
            let token = args.get(3).cloned().unwrap_or_else(|| format!("amt_{}", "A".repeat(43)));
            let id = imp::put(desc, ttl, ring, token.as_bytes()).unwrap_or_else(|e| crate::die(cmd, e));
            t.mark("put");
            crate::out(&id.to_string());
            0
        }
        "kr-get" => {
            let ring = imp::ring(args.get(1).map(String::as_str).unwrap_or("u")).unwrap_or_else(|e| crate::die(cmd, e));
            match imp::get(desc, ring) {
                Ok(tok) => {
                    t.mark("get");
                    crate::out(&String::from_utf8_lossy(&tok));
                    0
                }
                Err(e) => {
                    let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("agent-memory: kr-get: {e}\n").as_bytes());
                    3
                }
            }
        }
        "kr-del" => {
            let ring = imp::ring(args.get(1).map(String::as_str).unwrap_or("u")).unwrap_or_else(|e| crate::die(cmd, e));
            imp::del(desc, ring).unwrap_or_else(|e| crate::die(cmd, e));
            0
        }
        _ => crate::die(cmd, "unknown keyring command"),
    }
}
