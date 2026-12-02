//! A minimal blocking D-Bus client over `std::os::unix::net::UnixStream`: SASL EXTERNAL, `Hello`,
//! method calls and their replies. Little-endian only; no unix fds; enough marshalling for the
//! Secret Service calls in `ss.rs` (s, o, g, b, u, ay, ao, a{ss}, a{sv}, (oayays), v).
//! Written to measure whether a Secret Service client can live in the light CLI with no new crates.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;

fn bad(m: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("dbus: {m}"))
}

/// Writer. Alignment is relative to the start of the buffer; a body starts 8-aligned in a message,
/// so a separate buffer per body is correct.
#[derive(Default)]
pub struct W {
    pub b: Vec<u8>,
}

impl W {
    pub fn pad(&mut self, a: usize) {
        while self.b.len() % a != 0 {
            self.b.push(0)
        }
    }
    pub fn y(&mut self, v: u8) {
        self.b.push(v)
    }
    pub fn u(&mut self, v: u32) {
        self.pad(4);
        self.b.extend_from_slice(&v.to_le_bytes())
    }
    /// s or o
    pub fn s(&mut self, v: &str) {
        self.u(v.len() as u32);
        self.b.extend_from_slice(v.as_bytes());
        self.b.push(0)
    }
    pub fn g(&mut self, v: &str) {
        self.y(v.len() as u8);
        self.b.extend_from_slice(v.as_bytes());
        self.b.push(0)
    }
    pub fn ay(&mut self, v: &[u8]) {
        self.u(v.len() as u32);
        self.b.extend_from_slice(v)
    }
    /// An array whose elements are written by `f`; `ea` is the element alignment (8 for structs
    /// and dict entries). The length excludes the padding before the first element.
    pub fn a(&mut self, ea: usize, f: impl FnOnce(&mut W)) {
        self.pad(4);
        let at = self.b.len();
        self.b.extend_from_slice(&[0; 4]);
        self.pad(ea);
        let start = self.b.len();
        f(self);
        let n = (self.b.len() - start) as u32;
        self.b[at..at + 4].copy_from_slice(&n.to_le_bytes());
    }
    pub fn dict_ss(&mut self, kv: &[(&str, &str)]) {
        self.a(8, |w| {
            for (k, v) in kv {
                w.pad(8);
                w.s(k);
                w.s(v);
            }
        })
    }
}

/// Reader over a message body (which starts 8-aligned).
pub struct R<'a> {
    pub b: &'a [u8],
    pub p: usize,
}

impl<'a> R<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        R { b, p: 0 }
    }
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let s = self.b.get(self.p..self.p + n).ok_or_else(|| bad("short body"))?;
        self.p += n;
        Ok(s)
    }
    pub fn align(&mut self, a: usize) {
        self.p = self.p.div_ceil(a) * a;
    }
    pub fn y(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn u(&mut self) -> io::Result<u32> {
        self.align(4);
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    pub fn s(&mut self) -> io::Result<String> {
        let n = self.u()? as usize;
        let s = self.take(n + 1)?;
        String::from_utf8(s[..n].to_vec()).map_err(|_| bad("utf8"))
    }
    pub fn g(&mut self) -> io::Result<String> {
        let n = self.y()? as usize;
        let s = self.take(n + 1)?;
        String::from_utf8(s[..n].to_vec()).map_err(|_| bad("utf8"))
    }
    pub fn ay(&mut self) -> io::Result<Vec<u8>> {
        let n = self.u()? as usize;
        Ok(self.take(n)?.to_vec())
    }
    pub fn ao(&mut self) -> io::Result<Vec<String>> {
        let n = self.u()? as usize;
        let end = self.p + n;
        let mut v = Vec::new();
        while self.p < end {
            v.push(self.s()?);
        }
        Ok(v)
    }
    /// Skip one value of a basic type (what the calls here can receive inside a variant).
    pub fn skip_basic(&mut self, sig: &str) -> io::Result<()> {
        match sig {
            "s" | "o" => self.s().map(|_| ()),
            "g" => self.g().map(|_| ()),
            "b" | "u" | "i" => self.u().map(|_| ()),
            "y" => self.y().map(|_| ()),
            "ay" => self.ay().map(|_| ()),
            _ => Err(bad("unsupported variant type")),
        }
    }
}

pub struct Reply {
    pub sig: String,
    pub body: Vec<u8>,
}

pub struct Conn {
    s: UnixStream,
    serial: u32,
}

fn connect_addr(addr: &str) -> io::Result<UnixStream> {
    for part in addr.split(';') {
        let Some(rest) = part.strip_prefix("unix:") else { continue };
        for kv in rest.split(',') {
            if let Some(p) = kv.strip_prefix("path=") {
                return UnixStream::connect(unescape(p));
            }
            if let Some(p) = kv.strip_prefix("abstract=") {
                use std::os::linux::net::SocketAddrExt;
                let a = std::os::unix::net::SocketAddr::from_abstract_name(unescape(p).as_bytes())?;
                return UnixStream::connect_addr(&a);
            }
        }
    }
    Err(io::Error::new(io::ErrorKind::NotFound, "no usable unix: address in DBUS_SESSION_BUS_ADDRESS"))
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() + 1 {
            if let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                o.push(v);
                i += 3;
                continue;
            }
        }
        o.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&o).into_owned()
}

impl Conn {
    /// Connect to the session bus named by DBUS_SESSION_BUS_ADDRESS, or the systemd default
    /// `$XDG_RUNTIME_DIR/bus`.
    pub fn session() -> io::Result<Conn> {
        let addr = match std::env::var("DBUS_SESSION_BUS_ADDRESS") {
            Ok(a) => a,
            Err(_) => {
                let rt = std::env::var("XDG_RUNTIME_DIR").map_err(|_| io::Error::new(io::ErrorKind::NotFound, "no session bus address"))?;
                format!("unix:path={rt}/bus")
            }
        };
        let mut s = connect_addr(&addr)?;
        // SASL EXTERNAL with our uid, then BEGIN; pipelined (the server replies OK first).
        let uid = unsafe { libc::geteuid() }.to_string();
        let mut hexuid = String::new();
        for c in uid.bytes() {
            hexuid += &format!("{c:02x}");
        }
        s.write_all(format!("\0AUTH EXTERNAL {hexuid}\r\n").as_bytes())?;
        let mut line = Vec::new();
        let mut one = [0u8; 1];
        while !line.ends_with(b"\r\n") {
            if s.read(&mut one)? == 0 {
                return Err(bad("auth: eof"));
            }
            line.push(one[0]);
            if line.len() > 512 {
                return Err(bad("auth: long line"));
            }
        }
        if !line.starts_with(b"OK ") {
            return Err(bad("auth rejected"));
        }
        s.write_all(b"BEGIN\r\n")?;
        let mut c = Conn { s, serial: 0 };
        c.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "Hello", "", &[])?;
        Ok(c)
    }

    pub fn call(&mut self, dest: &str, path: &str, iface: &str, member: &str, sig: &str, body: &[u8]) -> io::Result<Reply> {
        self.serial += 1;
        let serial = self.serial;
        let mut h = W::default();
        for v in [b'l', 1, 0, 1] {
            h.y(v);
        }
        h.u(body.len() as u32);
        h.u(serial);
        h.a(8, |h| {
            let mut field = |code: u8, ty: &str, v: &str| {
                h.pad(8);
                h.y(code);
                h.g(ty);
                if ty == "g" {
                    h.g(v)
                } else {
                    h.s(v)
                }
            };
            field(1, "o", path);
            field(2, "s", iface);
            field(3, "s", member);
            field(6, "s", dest);
            if !sig.is_empty() {
                field(8, "g", sig);
            }
        });
        h.pad(8);
        h.b.extend_from_slice(body);
        self.s.write_all(&h.b)?;
        loop {
            let (ty, reply_to, err, rsig, rbody) = self.read_msg()?;
            if reply_to != Some(serial) {
                continue; // signals (NameAcquired) and anything else
            }
            if ty == 3 {
                let msg = if rsig.starts_with('s') { R::new(&rbody).s().unwrap_or_default() } else { String::new() };
                return Err(io::Error::other(format!("{}: {msg}", err.unwrap_or_default())));
            }
            return Ok(Reply { sig: rsig, body: rbody });
        }
    }

    #[allow(clippy::type_complexity)]
    fn read_msg(&mut self) -> io::Result<(u8, Option<u32>, Option<String>, String, Vec<u8>)> {
        let mut fixed = [0u8; 16];
        self.s.read_exact(&mut fixed)?;
        if fixed[0] != b'l' {
            return Err(bad("big-endian message"));
        }
        let ty = fixed[1];
        let body_len = u32::from_le_bytes(fixed[4..8].try_into().unwrap()) as usize;
        let fields_len = u32::from_le_bytes(fixed[12..16].try_into().unwrap()) as usize;
        let hdr_rest = (16 + fields_len).div_ceil(8) * 8 - 16;
        if hdr_rest + body_len > 64 << 20 {
            return Err(bad("message too large"));
        }
        let mut rest = vec![0u8; hdr_rest + body_len];
        self.s.read_exact(&mut rest)?;
        // Header fields: parse with offsets relative to the message start (16 bytes already read).
        let mut all = fixed.to_vec();
        all.extend_from_slice(&rest[..fields_len]);
        let mut r = R { b: &all, p: 16 };
        let (mut reply_to, mut err, mut sig) = (None, None, String::new());
        while r.p < 16 + fields_len {
            r.align(8);
            let code = r.y()?;
            let vsig = r.g()?;
            match (code, vsig.as_str()) {
                (5, "u") => reply_to = Some(r.u()?),
                (4, "s") => err = Some(r.s()?),
                (8, "g") => sig = r.g()?,
                (_, t) => r.skip_basic(t)?,
            }
        }
        Ok((ty, reply_to, err, sig, rest[hdr_rest..].to_vec()))
    }
}
